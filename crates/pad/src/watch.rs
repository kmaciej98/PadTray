// SPDX-License-Identifier: Apache-2.0
//! Finding pads and keeping them read.
//!
//! Threads:
//! - one monitor that looks for new and removed pads every 2 seconds and notices quiet pads every second;
//! - one reader per pad that does nothing but wait for input reports and pass them on, so that nothing slow ever
//!   delays the controls;
//! - one writer per pad for everything else that talks to the pad: rumble and lights, and the feature reports that
//!   switch a Bluetooth pad to full reports and tell its address and firmware (each can take up to a second);
//! - one dispatcher that calls the user's callback, so that the callback runs on one thread at a time.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use crate::hid::{self, Device, Event, Probe, Read, FEATURE_CALIBRATION, FEATURE_PAIRING};
use crate::output::{self, Output, Rumble, RumbleMode};
use crate::queue::Queue;
use crate::report::{self, Input};
use crate::tracker::Tracker;
use crate::{Error, PadId, PadInfo, PadState, Result, Transport};

/// What happens to the pads.
///
/// `Added`, `Removed` and `State` of one pad arrive in order. `Input` is the newest state of the controls: when the
/// callback is slower than the pad, older inputs are skipped rather than queued, so an input may arrive after a
/// `State` that was sent later.
#[derive(Clone, Debug, PartialEq)]
pub enum PadEvent {
    /// A pad appeared. Sent again with the same id when what is known about it changes: its address became known
    /// or it switched between shared and exclusive access.
    Added(PadInfo),
    Removed(PadId),
    /// Battery, charging, online or the time of the last activity changed. Activity is sent at most once a second.
    State(PadId, PadState),
    /// The controls changed. Up to the pad's report rate (about 250 a second); see above for a slow callback.
    Input(PadId, Input),
}

/// How often the device list is read. Windows needs a moment to set a new pad up anyway.
const SCAN_EVERY: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_secs(1);
/// A Bluetooth pad that sends short reports is asked for full reports again after this long, because a pad that was
/// switched off and on starts with short ones.
const ENHANCE_EVERY: Duration = Duration::from_secs(5);
/// A report that stops the rumble is sent once more after this long if the pad did not take it, so that a pad is not
/// left rumbling.
const RETRY_STOP_AFTER: Duration = Duration::from_millis(50);

type ExclusiveFn = dyn Fn(&PadInfo) -> bool + Send + Sync;

/// Keeps the pads read while it lives. Dropping it stops everything, closes the pads and waits until the callback
/// has returned for the last time (unless it is dropped inside the callback).
pub struct Watcher {
    inner: Arc<Inner>,
    monitor: Option<JoinHandle<()>>,
    dispatcher: Option<JoinHandle<()>>,
    dispatcher_id: ThreadId,
}

struct Inner {
    pads: Mutex<HashMap<PadId, Arc<Pad>>>,
    events: Queue,
    exclusive: Box<ExclusiveFn>,
    stop: Event,
    stopping: AtomicBool,
    next_id: AtomicU64,
}

struct Pad {
    path: String,
    probe: Probe,
    info: Mutex<PadInfo>,
    tracker: Mutex<Tracker>,
    /// The open device and its reader. None only while switching between shared and exclusive.
    conn: Mutex<Option<Conn>>,
    out: Mutex<Pending>,
    out_ready: Condvar,
    /// Set by the reader when the device stopped working, so that the monitor removes the pad.
    gone: AtomicBool,
    /// Input reports read, for diagnostics.
    reports: AtomicU64,
    writer: Mutex<Option<JoinHandle<()>>>,
}

struct Conn {
    device: Arc<Device>,
    stop: Arc<Event>,
    reader: JoinHandle<()>,
}

/// Work for the writer, and what it knows about the pad's firmware.
#[derive(Default)]
struct Pending {
    output: Output,
    /// Ask for full reports (feature report 0x05).
    enhance: bool,
    /// Read the address and the firmware (feature reports 0x09 and 0x20).
    ask: bool,
    closed: bool,
    seq: u8,
    firmware: Option<u16>,
    rumble_mode: RumbleMode,
}

impl Pending {
    fn has_work(&self) -> bool {
        self.output != Output::default() || self.enhance || self.ask || self.closed
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic in another thread must not stop the pads from working; the data stays consistent field by field.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn no_thread(_: std::io::Error) -> Error {
    Error::Os {
        what: "CreateThread",
        code: 0,
    }
}

/// Starts watching for pads.
///
/// `events` receives everything that happens, on a thread of its own. It must return quickly and never wait for
/// anything slow: the controls of every pad pass through it. Work that takes a while (opening a pad exclusively,
/// attaching an Xbox controller, running a program) belongs on another thread; every method of [`Watcher`] may be
/// called from any thread.
///
/// `exclusive` is asked for every pad that appears whether to open it without sharing (for the Xbox mode); the
/// answer can be changed later with [`Watcher::set_exclusive`].
pub fn watch(
    events: impl FnMut(PadEvent) + Send + 'static,
    exclusive: impl Fn(&PadInfo) -> bool + Send + Sync + 'static,
) -> Result<Watcher> {
    let inner = Arc::new(Inner {
        pads: Mutex::new(HashMap::new()),
        events: Queue::default(),
        exclusive: Box::new(exclusive),
        stop: Event::new()?,
        stopping: AtomicBool::new(false),
        next_id: AtomicU64::new(1),
    });
    let dispatcher = {
        let inner = inner.clone();
        let mut events = events;
        thread::Builder::new()
            .name("pad events".into())
            .spawn(move || {
                hid::raise_priority();
                while let Some(event) = inner.events.pop() {
                    events(event);
                }
            })
            .map_err(no_thread)?
    };
    let dispatcher_id = dispatcher.thread().id();
    let monitor = {
        let inner = inner.clone();
        thread::Builder::new()
            .name("pad monitor".into())
            .spawn(move || monitor(&inner))
    };
    let monitor = match monitor {
        Ok(m) => m,
        Err(e) => {
            inner.events.close();
            let _ = dispatcher.join();
            return Err(no_thread(e));
        }
    };
    Ok(Watcher {
        inner,
        monitor: Some(monitor),
        dispatcher: Some(dispatcher),
        dispatcher_id,
    })
}

impl Watcher {
    /// All pads with their current state.
    pub fn pads(&self) -> Vec<(PadInfo, PadState)> {
        let pads = lock(&self.inner.pads);
        let mut list: Vec<_> = pads
            .values()
            .map(|p| (lock(&p.info).clone(), lock(&p.tracker).state()))
            .collect();
        list.sort_by_key(|(info, _)| info.id);
        list
    }

    /// Something that stays the same for the same physical pad across reconnections and restarts: its Bluetooth
    /// address once known ("mac-a05a5c01020f"), otherwise its device path, which Windows keeps per pad and port.
    /// For example to give its Xbox controller the same serial number every time.
    pub fn identity(&self, id: PadId) -> Result<String> {
        let pad = self.pad(id)?;
        let mac = lock(&pad.info).mac;
        Ok(match mac {
            Some(mac) => format!(
                "mac-{}",
                mac.iter().map(|b| format!("{b:02x}")).collect::<String>()
            ),
            None => format!("path-{}", pad.path.to_ascii_lowercase()),
        })
    }

    /// Opens the pad again with or without sharing. For exclusive access the pad is taken away from programs that have it
    /// open, which needs administrator rights. If that does not work it fails with [`Error::InUse`], and the pad stays open
    /// shared. Either way an [`PadEvent::Added`] tells the outcome.
    /// Takes up to a few seconds; do not call it from the event callback.
    pub fn set_exclusive(&self, id: PadId, on: bool) -> Result<()> {
        let pad = self.pad(id)?;
        let mut conn = lock(&pad.conn);
        // The monitor may have removed the pad since it was looked up; it takes this lock to close it, so under the
        // lock the answer holds.
        if !lock(&self.inner.pads).contains_key(&id) || pad.gone.load(Ordering::Relaxed) {
            return Err(Error::UnknownPad);
        }
        if lock(&pad.info).exclusive == on && conn.is_some() {
            return Ok(());
        }
        if let Some(old) = conn.take() {
            old.stop();
        }
        let (path, caps) = (&pad.path, pad.probe.caps);
        let opened = if on {
            Device::open(path, caps, true).or_else(|_| Device::open_first(path, caps))
        } else {
            Device::open_and_announce(path, caps)
        };
        let (device, result) = match opened {
            Ok(d) => (Ok(d), Ok(())),
            Err(e) if on => (Device::open(path, caps, false), Err(e)),
            Err(e) => (Err(e), Ok(())),
        };
        let started = device.and_then(|d| start_reader(&self.inner, &pad, d));
        match started {
            Ok(c) => *conn = Some(c),
            Err(e) => {
                // The pad cannot be opened at all any more: it is going away.
                pad.gone.store(true, Ordering::Relaxed);
                return Err(e);
            }
        }
        drop(conn);
        let info = {
            let mut info = lock(&pad.info);
            info.exclusive = on && result.is_ok();
            info.clone()
        };
        self.inner.events.push(PadEvent::Added(info));
        result
    }

    /// Sets the pad's rumble motors, 0 to 255 each; 0 and 0 stops. Returns at once; the pad gets the newest value.
    pub fn rumble(&self, id: PadId, big: u8, small: u8) -> Result<()> {
        self.queue(id, |p| p.output.rumble = Some(Rumble { big, small }))
    }

    /// Lights the player lights the way a PlayStation 5 does for player `n` (1 to 4; 0 turns them off).
    pub fn player_leds(&self, id: PadId, n: u8) -> Result<()> {
        self.queue(id, |p| {
            p.output.player_lights = Some(output::player_lights(n))
        })
    }

    /// Chooses the rumble emulation; see [`RumbleMode`]. For trying both on a pad; the default decides by itself.
    pub fn set_rumble_mode(&self, id: PadId, mode: RumbleMode) -> Result<()> {
        self.queue(id, |p| p.rumble_mode = mode)
    }

    /// The firmware's update version (feature report 0x20, bytes 44-45), once the pad has told it.
    pub fn firmware(&self, id: PadId) -> Result<Option<u16>> {
        Ok(lock(&self.pad(id)?.out).firmware)
    }

    /// How many input reports were read from the pad so far, to measure its report rate.
    pub fn reports(&self, id: PadId) -> Result<u64> {
        Ok(self.pad(id)?.reports.load(Ordering::Relaxed))
    }

    /// Switches a Bluetooth pad off. See [`crate::turn_off`].
    pub fn turn_off(&self, id: PadId) -> Result<()> {
        let info = lock(&self.pad(id)?.info).clone();
        match (info.transport, info.mac) {
            (Transport::Bluetooth, Some(mac)) => crate::turn_off(mac),
            _ => Err(Error::NotBluetooth),
        }
    }

    fn pad(&self, id: PadId) -> Result<Arc<Pad>> {
        lock(&self.inner.pads)
            .get(&id)
            .cloned()
            .ok_or(Error::UnknownPad)
    }

    fn queue(&self, id: PadId, change: impl FnOnce(&mut Pending)) -> Result<()> {
        let pad = self.pad(id)?;
        change(&mut lock(&pad.out));
        pad.out_ready.notify_one();
        Ok(())
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.inner.stopping.store(true, Ordering::Relaxed);
        self.inner.stop.set();
        if let Some(monitor) = self.monitor.take() {
            let _ = monitor.join();
        }
        // The monitor has removed every pad and queued their Removed events; they are still delivered.
        self.inner.events.close();
        if let Some(dispatcher) = self.dispatcher.take() {
            // Dropped inside the callback: the dispatcher ends by itself once the callback returns.
            if thread::current().id() != self.dispatcher_id {
                let _ = dispatcher.join();
            }
        }
    }
}

impl Conn {
    /// Stops the reader and closes the device. Returns once the handle is closed, so that the pad can be opened
    /// again without sharing right after.
    fn stop(self) {
        self.stop.set();
        let _ = self.reader.join();
        // The writer may still be using the device for one report; it gives it back within a second.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&self.device) > 1 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn monitor(inner: &Arc<Inner>) {
    let mut next_scan = Instant::now();
    while !inner.stopping.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now >= next_scan {
            scan(inner);
            next_scan = now + SCAN_EVERY;
        }
        let pads: Vec<_> = lock(&inner.pads).values().cloned().collect();
        for pad in pads {
            if pad.gone.load(Ordering::Relaxed) {
                remove(inner, &pad);
            } else if lock(&pad.tracker).on_tick(now) {
                let id = lock(&pad.info).id;
                inner
                    .events
                    .push(PadEvent::State(id, lock(&pad.tracker).state()));
            }
        }
        inner.stop.wait(TICK);
    }
    let pads: Vec<_> = lock(&inner.pads).values().cloned().collect();
    for pad in pads {
        remove(inner, &pad);
    }
}

fn contains(paths: &[String], path: &str) -> bool {
    paths.iter().any(|p| p.eq_ignore_ascii_case(path))
}

fn scan(inner: &Arc<Inner>) {
    // A failing device list is not worth stopping for: the next scan tries again.
    let Ok(paths) = hid::paths() else { return };
    let known: Vec<_> = lock(&inner.pads).values().cloned().collect();
    for pad in &known {
        if !contains(&paths, &pad.path) {
            // Taking the pad from other programs makes it disappear for a moment. That holds this lock, so afterwards the
            // pad is back, unless it has really gone.
            drop(lock(&pad.conn));
            if hid::paths().is_ok_and(|paths| !contains(&paths, &pad.path)) {
                remove(inner, pad);
            }
        }
    }
    for path in paths {
        if known.iter().any(|p| p.path.eq_ignore_ascii_case(&path)) {
            continue;
        }
        if let Some(probe) = hid::probe(&path) {
            add(inner, path, probe);
        }
    }
}

fn add(inner: &Arc<Inner>, path: String, probe: Probe) {
    let id = PadId(inner.next_id.fetch_add(1, Ordering::Relaxed));
    let mut info = PadInfo {
        id,
        model: probe.model,
        transport: probe.transport,
        mac: probe.mac,
        exclusive: false,
    };
    let want_exclusive = (inner.exclusive)(&info);
    let device = match Device::open(&path, probe.caps, want_exclusive) {
        Ok(d) => {
            info.exclusive = want_exclusive;
            d
        }
        Err(Error::InUse) if want_exclusive => match Device::open(&path, probe.caps, false) {
            Ok(d) => d,
            Err(_) => return,
        },
        // Not openable now (being set up or removed); the next scan tries again.
        Err(_) => return,
    };
    let pad = Arc::new(Pad {
        path,
        probe,
        info: Mutex::new(info.clone()),
        tracker: Mutex::new(Tracker::new(Instant::now())),
        conn: Mutex::new(None),
        out: Mutex::new(Pending::default()),
        out_ready: Condvar::new(),
        gone: AtomicBool::new(false),
        reports: AtomicU64::new(0),
        writer: Mutex::new(None),
    });
    let Ok(conn) = start_reader(inner, &pad, device) else {
        return;
    };
    *lock(&pad.conn) = Some(conn);
    let writer = {
        let (inner, pad) = (inner.clone(), pad.clone());
        thread::Builder::new()
            .name("pad writer".into())
            .spawn(move || writer(&inner, &pad))
    };
    match writer {
        Ok(w) => *lock(&pad.writer) = Some(w),
        Err(_) => {
            if let Some(conn) = lock(&pad.conn).take() {
                conn.stop();
            }
            return;
        }
    }
    lock(&inner.pads).insert(id, pad);
    inner.events.push(PadEvent::Added(info));
}

fn remove(inner: &Arc<Inner>, pad: &Arc<Pad>) {
    let id = lock(&pad.info).id;
    if lock(&inner.pads).remove(&id).is_none() {
        return;
    }
    if let Some(conn) = lock(&pad.conn).take() {
        conn.stop();
    }
    lock(&pad.out).closed = true;
    pad.out_ready.notify_one();
    if let Some(writer) = lock(&pad.writer).take() {
        let _ = writer.join();
    }
    inner.events.push(PadEvent::Removed(id));
}

fn start_reader(inner: &Arc<Inner>, pad: &Arc<Pad>, device: Device) -> Result<Conn> {
    let device = Arc::new(device);
    let stop = Arc::new(Event::new()?);
    let reader = {
        let (inner, pad, device, stop) = (inner.clone(), pad.clone(), device.clone(), stop.clone());
        thread::Builder::new()
            .name("pad reader".into())
            .spawn(move || reader(&inner, &pad, &device, &stop))
            .map_err(no_thread)?
    };
    Ok(Conn {
        device,
        stop,
        reader,
    })
}

fn reader(inner: &Inner, pad: &Pad, device: &Device, stop: &Event) {
    hid::raise_priority();
    let transport = pad.probe.transport;
    let id = lock(&pad.info).id;
    let mut buf = vec![0u8; device.caps.input.max(64)];
    let mut asked = false;
    let mut last_enhance: Option<Instant> = None;
    loop {
        let n = match device.read(&mut buf, stop) {
            Read::Data(n) => n,
            Read::Stopped => return,
            Read::Failed => {
                // The monitor removes the pad within a second.
                pad.gone.store(true, Ordering::Relaxed);
                return;
            }
        };
        let Some(report) = report::parse(&buf[..n], transport) else {
            continue;
        };
        let now = Instant::now();
        pad.reports.fetch_add(1, Ordering::Relaxed);
        let change = lock(&pad.tracker).on_report(now, &report);
        if change.input {
            inner.events.push(PadEvent::Input(id, report.input));
        }
        if change.state {
            inner
                .events
                .push(PadEvent::State(id, lock(&pad.tracker).state()));
        }
        // Feature reports go through the writer, so that the next input report is read without waiting for them.
        let enhance = transport == Transport::Bluetooth
            && !report.full
            && last_enhance.is_none_or(|t| now.saturating_duration_since(t) >= ENHANCE_EVERY);
        if enhance || !asked {
            let mut pending = lock(&pad.out);
            if enhance {
                last_enhance = Some(now);
                pending.enhance = true;
            }
            if !asked {
                // Only once the pad has sent something: a pad that is switched off does not answer feature reports.
                asked = true;
                pending.ask = true;
            }
            drop(pending);
            pad.out_ready.notify_one();
        }
    }
}

/// Reads what the pad says about itself: its address if Windows did not know it, and its firmware version.
fn ask_pad(inner: &Inner, pad: &Pad, device: &Device) {
    if lock(&pad.info).mac.is_none() {
        if let Some(mac) = device
            .feature(FEATURE_PAIRING)
            .ok()
            .as_deref()
            .and_then(hid::mac_from_pairing_report)
        {
            let info = {
                let mut info = lock(&pad.info);
                info.mac = Some(mac);
                info.clone()
            };
            inner.events.push(PadEvent::Added(info));
        }
    }
    if let Ok(report) = device.feature(output::FEATURE_FIRMWARE) {
        lock(&pad.out).firmware = output::firmware_update_version(&report);
    }
}

fn writer(inner: &Inner, pad: &Pad) {
    loop {
        let (out, enhance, ask, improved, seq) = {
            let mut pending = lock(&pad.out);
            while !pending.has_work() {
                pending = pad
                    .out_ready
                    .wait(pending)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if pending.closed {
                return;
            }
            let improved =
                output::improved_rumble(pending.rumble_mode, pad.probe.model, pending.firmware);
            pending.seq = pending.seq.wrapping_add(1);
            let (enhance, ask) = (pending.enhance, pending.ask);
            pending.enhance = false;
            pending.ask = false;
            (
                std::mem::take(&mut pending.output),
                enhance,
                ask,
                improved,
                pending.seq,
            )
        };
        let device = lock(&pad.conn).as_ref().map(|c| c.device.clone());
        let Some(device) = device else {
            // Switching between shared and exclusive: the new reader asks again by itself; the output is retried
            // with the new device.
            let mut pending = lock(&pad.out);
            if pending.output == Output::default() {
                pending.output = out;
            }
            drop(pending);
            thread::sleep(Duration::from_millis(20));
            continue;
        };
        if enhance {
            let _ = device.feature(FEATURE_CALIBRATION);
        }
        if ask {
            ask_pad(inner, pad, &device);
        }
        if out == Output::default() {
            continue;
        }
        let report: &[u8] = match pad.probe.transport {
            Transport::Usb => &output::usb_report(&out, improved),
            Transport::Bluetooth => &output::bluetooth_report(&out, improved, seq),
        };
        // A pad that does not take the report is switched off or going away; the reader notices that. Only a stop is
        // worth a second try: a lost one would leave the pad rumbling.
        if device.write(report).is_err() && out.rumble == Some(Rumble::default()) {
            thread::sleep(RETRY_STOP_AFTER);
            let _ = device.write(report);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watcher_can_be_shared_between_threads() {
        fn shareable<T: Send + Sync>() {}
        shareable::<Watcher>();
        shareable::<PadEvent>();
    }

    #[test]
    fn writer_work() {
        let mut p = Pending::default();
        assert!(!p.has_work());
        p.rumble_mode = RumbleMode::Improved;
        p.firmware = Some(0x0300);
        assert!(!p.has_work(), "settings alone are no work");
        p.enhance = true;
        assert!(p.has_work());
        let mut p = Pending::default();
        p.output.rumble = Some(Rumble::default());
        assert!(p.has_work(), "stopping the rumble is work");
    }
}

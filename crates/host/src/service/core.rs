// SPDX-License-Identifier: Apache-2.0

//! What the service decides, without Windows: which notices to show, when a pad is turned off, and which pads appear as
//! Xbox controllers. The service calls [`Core::tick`] every second. When the battery is worth a notice is decided by
//! [`padtray_pad::notices`].

use std::time::{Duration, Instant};

use padtray_pad::{
    notices::{Dedupe, Notice as PadNotice, Notices},
    Charge as PadCharge, Model as PadModel, PadId, PadInfo, PadState, Transport,
};

use crate::{
    config::Settings,
    log,
    protocol::{self, Charge, Connection, Driver, Model, Notice, NoticeKind, Xbox},
};

/// Between two attempts to turn off a pad that is still there.
const TURN_OFF_RETRY: Duration = Duration::from_secs(30);
/// After failed attempts to add an Xbox controller, the next one waits longer each time, up to the last value.
const XBOX_RETRIES: [Duration; 4] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];
/// A controller that was lost, for example when the driver was updated, comes back soon.
const XBOX_LOST_RETRY: Duration = Duration::from_secs(5);
/// The driver may be installed or removed while the service runs.
const DRIVER_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// The setup says when it is done with the driver. If it cannot, because it was ended, this is long enough.
const DRIVER_LEFT_FOR: Duration = Duration::from_secs(15 * 60);
/// A tick this late means that the PC slept. The idle times of the pads are not trusted right after that.
const LATE_TICK: Duration = Duration::from_secs(5);
/// No pad is turned off for this long after the PC woke up.
const AFTER_SLEEP: Duration = Duration::from_secs(60);
/// While the PC sleeps, Windows may let the service run for a moment every 30 seconds or so. Gaps shorter than this are
/// part of one sleep.
const LONG_SLEEP: Duration = Duration::from_secs(5 * 60);

/// What the core asks of the PC.
pub trait Hardware {
    /// Disconnects a Bluetooth pad, which turns it off.
    fn turn_off(&mut self, mac: [u8; 6]) -> Result<(), String>;
    /// Starts to hide the pad from games and to attach an Xbox controller for it, which takes seconds. The result comes
    /// back through [`Core::xbox_started`]: whether hiding worked, or why it failed.
    fn start_xbox(&mut self, pad: PadId);
    /// Starts to detach the controller of [`Self::start_xbox`] and to share the pad again. When that is done,
    /// [`Core::xbox_stopped`] is called. Until then the pad gets no new controller.
    fn stop_xbox(&mut self, pad: PadId);
    /// Whether the controller of the pad is still connected to the driver.
    fn xbox_alive(&mut self, pad: PadId) -> bool;
    fn driver(&mut self) -> Driver;
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum XboxSlot {
    Off,
    /// Waiting for [`Core::xbox_started`]. If it is not wanted any more by then, it goes again at once.
    Starting,
    On {
        hidden: bool,
    },
    /// Waiting for [`Core::xbox_stopped`]. `lost`: the driver dropped it, and it is tried again soon.
    Stopping {
        lost: bool,
    },
    Failed {
        retry: Instant,
        error: String,
    },
}

struct Pad {
    info: PadInfo,
    /// Shown to the user, from 1.
    number: u32,
    state: Option<PadState>,
    /// As of the last tick, to tell when it changes.
    online: bool,
    notices: Notices,
    next_turn_off: Option<Instant>,
    xbox: XboxSlot,
    /// Failed attempts to add an Xbox controller since the last one that worked, for the waiting time.
    xbox_failures: usize,
}

impl Pad {
    fn is_online(&self) -> bool {
        self.state.is_some_and(|s| s.online)
    }

    fn can_turn_off(&self) -> bool {
        self.is_online() && self.info.transport == Transport::Bluetooth && self.info.mac.is_some()
    }

    /// Notes a failure and says when to try again.
    fn xbox_failed(&mut self, error: String, now: Instant, soon: bool) {
        let wait = if soon && self.xbox_failures == 0 {
            XBOX_LOST_RETRY
        } else {
            XBOX_RETRIES[self.xbox_failures.min(XBOX_RETRIES.len() - 1)]
        };
        self.xbox_failures += 1;
        self.xbox = XboxSlot::Failed {
            retry: now + wait,
            error,
        };
    }
}

pub struct Core<H: Hardware> {
    hardware: H,
    settings: Settings,
    driver: Driver,
    driver_checked: Option<Instant>,
    /// The setup is changing the driver, until then at the latest. Nothing touches it meanwhile.
    driver_left: Option<Instant>,
    pads: Vec<Pad>,
    next_number: u32,
    dedupe: Dedupe,
    last_tick: Option<Instant>,
    /// Set by each late tick. A short gap that begins before this belongs to the same sleep.
    sleep_ends: Option<Instant>,
}

impl<H: Hardware> Core<H> {
    pub fn new(hardware: H, settings: Settings) -> Self {
        Self {
            hardware,
            settings,
            driver: Driver::Missing,
            driver_checked: None,
            driver_left: None,
            pads: Vec::new(),
            next_number: 1,
            dedupe: Dedupe::default(),
            last_tick: None,
            sleep_ends: None,
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    #[cfg(test)]
    pub fn hardware(&mut self) -> &mut H {
        &mut self.hardware
    }

    pub fn add(&mut self, info: PadInfo, now: Instant) {
        if let Some(pad) = self.pads.iter_mut().find(|pad| pad.info.id == info.id) {
            // Opened again, for example exclusively: the same pad with news about it.
            pad.info = info;
            return;
        }
        log::info!(
            "Pad {} connected: {} over {:?}",
            self.next_number,
            info.model.name(),
            info.transport
        );
        self.pads.push(Pad {
            info,
            number: self.next_number,
            state: None,
            online: false,
            notices: Notices::new(),
            next_turn_off: None,
            xbox: XboxSlot::Off,
            xbox_failures: 0,
        });
        self.next_number += 1;
        self.update_xbox(now);
    }

    pub fn remove(&mut self, id: PadId) {
        let Some(position) = self.pads.iter().position(|pad| pad.info.id == id) else {
            return;
        };
        let pad = self.pads.remove(position);
        // One that is starting is stopped when its result comes, see `xbox_started`.
        if matches!(pad.xbox, XboxSlot::On { .. }) {
            self.hardware.stop_xbox(id);
        }
        log::info!("Pad {} disconnected", pad.number);
    }

    /// The result of [`Hardware::start_xbox`].
    pub fn xbox_started(&mut self, id: PadId, result: Result<bool, String>, now: Instant) {
        let pad = self.pads.iter_mut().find(|pad| pad.info.id == id);
        let Some(pad) = pad.filter(|pad| pad.xbox == XboxSlot::Starting) else {
            // The pad has gone meanwhile.
            if result.is_ok() {
                self.hardware.stop_xbox(id);
            }
            return;
        };
        match result {
            Ok(hidden) => {
                log::info!(
                    "Pad {} is an Xbox controller now, hidden from games: {hidden}",
                    pad.number
                );
                pad.xbox = XboxSlot::On { hidden };
                pad.xbox_failures = 0;
            }
            Err(e) => {
                log::warning!("Pad {} cannot become an Xbox controller: {e}", pad.number);
                pad.xbox_failed(e, now, false);
            }
        }
        // It may not be wanted any more.
        self.update_xbox(now);
    }

    /// The end of [`Hardware::stop_xbox`].
    pub fn xbox_stopped(&mut self, id: PadId, now: Instant) {
        let Some(pad) = self.pads.iter_mut().find(|pad| pad.info.id == id) else {
            return;
        };
        match pad.xbox {
            XboxSlot::Stopping { lost: true } => {
                pad.xbox_failed("the Xbox controller was lost".into(), now, true)
            }
            XboxSlot::Stopping { lost: false } => pad.xbox = XboxSlot::Off,
            _ => return,
        }
        self.update_xbox(now);
    }

    pub fn read(&mut self, id: PadId, state: PadState, now: Instant) {
        let Some(pad) = self.pads.iter_mut().find(|pad| pad.info.id == id) else {
            return;
        };
        let was_online = pad.is_online();
        pad.state = Some(state);
        if was_online != state.online {
            self.update_xbox(now);
        }
    }

    pub fn set_settings(&mut self, settings: Settings, now: Instant) {
        if settings.xbox_mode && !self.settings.xbox_mode {
            self.check_driver(now);
            // Turned on again by the user: the next attempt is now.
            for pad in &mut self.pads {
                pad.xbox_failures = 0;
            }
        }
        self.settings = settings;
        self.update_xbox(now);
    }

    /// Asks for the state of the driver if the last answer is older than `age`.
    pub fn refresh_driver(&mut self, age: Duration, now: Instant) {
        if self
            .driver_checked
            .is_none_or(|checked| now.duration_since(checked) >= age)
        {
            self.check_driver(now);
        }
    }

    /// Unplugs the Xbox controllers and leaves the driver alone until [`Self::driver_changed`].
    pub fn leave_driver(&mut self, now: Instant) {
        log::info!("The setup changes the driver ViGEmBus");
        self.driver_left = Some(now + DRIVER_LEFT_FOR);
        self.update_xbox(now);
    }

    pub fn driver_changed(&mut self, now: Instant) {
        self.driver_left = None;
        for pad in &mut self.pads {
            pad.xbox_failures = 0;
        }
        self.check_driver(now);
        self.update_xbox(now);
    }

    fn check_driver(&mut self, now: Instant) {
        if self.driver_left.is_some_and(|until| now < until) {
            return;
        }
        self.driver_left = None;
        let driver = self.hardware.driver();
        if driver != self.driver {
            log::info!("The driver ViGEmBus: {driver:?}");
            self.driver = driver;
            self.update_xbox(now);
        }
        self.driver_checked = Some(now);
    }

    /// Whether this tick is the first one after a sleep. Later ones of the same sleep do not count: otherwise a pad that
    /// is left on would never be turned off while the PC sleeps.
    fn woke_up(&mut self, now: Instant) -> bool {
        let Some(last) = self.last_tick.replace(now) else {
            return false;
        };
        let gap = now.saturating_duration_since(last);
        if gap <= LATE_TICK {
            return false;
        }
        let same_sleep = gap < LONG_SLEEP && self.sleep_ends.is_some_and(|end| last < end);
        self.sleep_ends = Some(now + AFTER_SLEEP);
        !same_sleep
    }

    /// Called every second. Returns the notices to show.
    pub fn tick(&mut self, now: Instant) -> Vec<Notice> {
        let woke_up = self.woke_up(now);
        if woke_up {
            log::info!("The PC was asleep. No pad is turned off for a minute");
        }
        let mut notices = Vec::new();
        let mut online_changed = false;
        for pad in &mut self.pads {
            if woke_up {
                pad.next_turn_off = Some(now + AFTER_SLEEP);
            }
            if let XboxSlot::On { .. } = pad.xbox {
                if !self.hardware.xbox_alive(pad.info.id) {
                    log::warning!("The Xbox controller of pad {} was lost", pad.number);
                    self.hardware.stop_xbox(pad.info.id);
                    pad.xbox = XboxSlot::Stopping { lost: true };
                }
            }
            let Some(state) = pad.state else { continue };
            if state.online != pad.online {
                pad.online = state.online;
                online_changed = true;
                if state.online {
                    log::info!("Pad {} is on", pad.number);
                } else {
                    log::info!(
                        "Pad {} is off: PS button, empty battery or out of reach",
                        pad.number
                    );
                }
            }
            if let Some(notice) = pad.notices.tick(&state) {
                if self.dedupe.allow(&notice, now) {
                    log::info!("Pad {}: {notice:?}", pad.number);
                    notices.push(convert(notice));
                }
            }
            if !state.online {
                continue;
            }
            if let (Some(minutes), Some(mac)) = (self.settings.idle_minutes, pad.info.mac) {
                let idle = now.saturating_duration_since(state.last_activity);
                let due = pad.next_turn_off.is_none_or(|next| now >= next);
                if pad.info.transport == Transport::Bluetooth
                    && due
                    && idle >= Duration::from_secs(u64::from(minutes) * 60)
                {
                    pad.next_turn_off = Some(now + TURN_OFF_RETRY);
                    match self.hardware.turn_off(mac) {
                        Ok(()) => log::info!(
                            "Turned pad {} off after {minutes} minutes without use, battery {:?} %",
                            pad.number,
                            state.battery
                        ),
                        Err(e) => log::warning!("Pad {} cannot be turned off: {e}", pad.number),
                    }
                }
            }
        }
        if self.settings.xbox_mode {
            self.refresh_driver(DRIVER_CHECK_INTERVAL, now);
        }
        if online_changed || self.settings.xbox_mode {
            self.update_xbox(now);
        }
        notices
    }

    /// Turns off the pad with this number, or all that can be turned off.
    pub fn turn_off(&mut self, number: Option<u32>) -> Result<(), String> {
        let mut found = false;
        let mut failed = None;
        for pad in &self.pads {
            let Some(mac) = pad.info.mac.filter(|_| pad.can_turn_off()) else {
                continue;
            };
            if number.is_some_and(|n| n != pad.number) {
                continue;
            }
            found = true;
            match self.hardware.turn_off(mac) {
                Ok(()) => log::info!("Turned pad {} off on request", pad.number),
                Err(e) => {
                    log::warning!("Pad {} cannot be turned off: {e}", pad.number);
                    failed.get_or_insert(e);
                }
            }
        }
        match (found, failed) {
            (false, _) => Err("no pad can be turned off".into()),
            (true, Some(e)) => Err(e),
            (true, None) => Ok(()),
        }
    }

    /// Starts and stops the Xbox controllers to match the settings and the pads. A pad whose controller is starting or
    /// stopping waits for that to end, so that two never overlap.
    fn update_xbox(&mut self, now: Instant) {
        let installed =
            matches!(self.driver, Driver::Installed { .. }) && self.driver_left.is_none();
        for pad in &mut self.pads {
            let wanted = self.settings.xbox_mode && installed && pad.is_online();
            match &pad.xbox {
                XboxSlot::Off if wanted => {
                    pad.xbox = XboxSlot::Starting;
                    self.hardware.start_xbox(pad.info.id);
                }
                XboxSlot::Failed { retry, .. } if wanted && now >= *retry => {
                    pad.xbox = XboxSlot::Starting;
                    self.hardware.start_xbox(pad.info.id);
                }
                XboxSlot::Failed { .. } if !wanted => {
                    pad.xbox = XboxSlot::Off;
                    pad.xbox_failures = 0;
                }
                XboxSlot::On { .. } if !wanted => {
                    self.hardware.stop_xbox(pad.info.id);
                    log::info!("Pad {} is no Xbox controller any more", pad.number);
                    pad.xbox = XboxSlot::Stopping { lost: false };
                }
                _ => {}
            }
        }
    }

    /// Detaches every Xbox controller, before the service ends.
    pub fn stop(&mut self) {
        for pad in &mut self.pads {
            if matches!(pad.xbox, XboxSlot::On { .. }) {
                self.hardware.stop_xbox(pad.info.id);
            }
            pad.xbox = XboxSlot::Off;
        }
    }

    pub fn state(&self, start_with_windows: bool, now: Instant) -> protocol::State {
        let pads = self.pads.iter().map(|pad| {
            let online = pad.state.filter(|s| s.online);
            protocol::Pad {
                number: pad.number,
                model: match pad.info.model {
                    PadModel::DualSense => Model::DualSense,
                    PadModel::DualSenseEdge => Model::DualSenseEdge,
                },
                connection: match pad.info.transport {
                    Transport::Usb => Connection::Usb,
                    Transport::Bluetooth => Connection::Bluetooth,
                },
                online: online.is_some(),
                battery: online.and_then(|s| s.battery),
                charge: match online.map(|s| s.charge) {
                    // A charging state counts once it has held, as for the notices.
                    Some(PadCharge::Charging) if pad.notices.charging_confirmed() => {
                        Charge::Charging
                    }
                    Some(PadCharge::Full) if pad.notices.charging_confirmed() => Charge::Full,
                    _ => Charge::Discharging,
                },
                idle_seconds: online.map_or(0, |s| {
                    now.saturating_duration_since(s.last_activity).as_secs()
                }),
                can_turn_off: pad.can_turn_off(),
                xbox: match &pad.xbox {
                    XboxSlot::Off | XboxSlot::Stopping { lost: false } => Xbox::Off,
                    XboxSlot::Starting => Xbox::Starting,
                    XboxSlot::On { hidden } => Xbox::On { hidden: *hidden },
                    XboxSlot::Stopping { lost: true } => Xbox::Failed {
                        reason: "the Xbox controller was lost".into(),
                    },
                    XboxSlot::Failed { error, .. } => Xbox::Failed {
                        reason: error.clone(),
                    },
                },
            }
        });
        protocol::State {
            pads: pads.collect(),
            settings: self.settings,
            start_with_windows,
            xbox_driver: self.driver.clone(),
        }
    }
}

fn convert(notice: PadNotice) -> Notice {
    let (kind, percent) = match notice {
        PadNotice::Low { percent } => (NoticeKind::Low, Some(percent)),
        PadNotice::Critical { percent } => (NoticeKind::Critical, Some(percent)),
        PadNotice::Charging { percent } => (NoticeKind::Charging, percent),
        PadNotice::Charged => (NoticeKind::Charged, None),
    };
    Notice { kind, percent }
}

#[cfg(test)]
pub(crate) mod tests {
    use padtray_pad::Input;

    use super::*;

    #[derive(Default)]
    pub struct FakePc {
        pub turned_off: Vec<[u8; 6]>,
        pub turning_off_fails: bool,
        /// Started, without an answer yet.
        pub starting: Vec<PadId>,
        pub xbox: Vec<PadId>,
        /// Being detached, without an answer yet.
        pub stopping: Vec<PadId>,
        /// Controllers that the driver has dropped.
        pub lost: Vec<PadId>,
        pub xbox_fails: bool,
        pub driver: bool,
    }

    impl Hardware for FakePc {
        fn turn_off(&mut self, mac: [u8; 6]) -> Result<(), String> {
            if self.turning_off_fails {
                return Err("no radio".into());
            }
            self.turned_off.push(mac);
            Ok(())
        }

        fn start_xbox(&mut self, pad: PadId) {
            assert!(!self.starting.contains(&pad), "started twice");
            self.starting.push(pad);
        }

        fn stop_xbox(&mut self, pad: PadId) {
            assert!(self.xbox.contains(&pad), "stopped without being started");
            self.xbox.retain(|p| *p != pad);
            self.stopping.push(pad);
        }

        fn xbox_alive(&mut self, pad: PadId) -> bool {
            !self.lost.contains(&pad)
        }

        fn driver(&mut self) -> Driver {
            if self.driver {
                Driver::Installed {
                    version: None,
                    outdated: false,
                }
            } else {
                Driver::Missing
            }
        }
    }

    const MAC: [u8; 6] = [1, 2, 3, 4, 5, 6];

    pub fn pad(id: u64, transport: Transport) -> PadInfo {
        PadInfo {
            id: PadId(id),
            model: PadModel::DualSense,
            transport,
            mac: (transport == Transport::Bluetooth).then_some(MAC),
            exclusive: false,
        }
    }

    pub fn state(battery: u8, charge: PadCharge, last_activity: Instant) -> PadState {
        PadState {
            battery: Some(battery),
            charge,
            last_activity,
            online: true,
            input: Input::default(),
        }
    }

    /// A core with one pad, and a clock that moves a second per tick.
    struct Test {
        core: Core<FakePc>,
        now: Instant,
        start: Instant,
    }

    const FIRST: PadId = PadId(1);

    impl Test {
        fn new(settings: Settings) -> Self {
            let now = Instant::now();
            let mut core = Core::new(FakePc::default(), settings);
            core.add(pad(1, Transport::Bluetooth), now);
            Self {
                core,
                now,
                start: now,
            }
        }

        fn read(&mut self, battery: u8, charge: PadCharge) {
            let state = state(battery, charge, self.start);
            self.core.read(FIRST, state, self.now);
        }

        /// Answers the starts of Xbox controllers, as the hardware would after a while.
        fn finish_starts(&mut self) {
            let starting = std::mem::take(&mut self.core.hardware().starting);
            for pad in starting {
                let result = if self.core.hardware().xbox_fails {
                    Err("busy".to_owned())
                } else {
                    self.core.hardware().xbox.push(pad);
                    Ok(true)
                };
                self.core.xbox_started(pad, result, self.now);
            }
        }

        /// Answers the stops, as the hardware would after a while.
        fn finish_stops(&mut self) {
            for pad in std::mem::take(&mut self.core.hardware().stopping) {
                self.core.xbox_stopped(pad, self.now);
            }
        }

        fn xbox(&mut self) -> Xbox {
            self.core.state(false, self.now).pads[0].xbox.clone()
        }

        fn ticks(&mut self, count: u32) -> Vec<NoticeKind> {
            let mut kinds = Vec::new();
            for _ in 0..count {
                self.now += Duration::from_secs(1);
                kinds.extend(self.core.tick(self.now).iter().map(|n| n.kind));
            }
            kinds
        }
    }

    #[test]
    fn notices_come_from_the_pads() {
        let mut test = Test::new(Settings::default());
        test.read(55, PadCharge::Discharging);
        assert!(test.ticks(3).is_empty());
        test.read(25, PadCharge::Discharging);
        assert_eq!(test.ticks(1), [NoticeKind::Low]);
        test.read(25, PadCharge::Charging);
        assert_eq!(test.ticks(2), [NoticeKind::Charging]);
        let state = test.core.state(false, test.now);
        assert_eq!(state.pads[0].charge, Charge::Charging);
    }

    #[test]
    fn charging_of_a_pad_seen_twice_is_announced_once() {
        let mut test = Test::new(Settings::default());
        test.core.add(pad(2, Transport::Usb), test.now);
        for id in [FIRST, PadId(2)] {
            let state = state(60, PadCharge::Charging, test.start);
            test.core.read(id, state, test.now);
        }
        assert_eq!(test.ticks(5), [NoticeKind::Charging]);
    }

    #[test]
    fn idle_pads_are_turned_off() {
        let settings = Settings {
            idle_minutes: Some(5),
            ..Settings::default()
        };
        let mut test = Test::new(settings);
        test.read(85, PadCharge::Discharging);
        test.ticks(5 * 60 - 1);
        assert!(test.core.hardware().turned_off.is_empty());
        test.ticks(1);
        assert_eq!(test.core.hardware().turned_off, [MAC]);
        // It stays a little longer: the next attempt waits.
        test.ticks(29);
        assert_eq!(test.core.hardware().turned_off.len(), 1);
        test.ticks(1);
        assert_eq!(test.core.hardware().turned_off.len(), 2);
        // Used again.
        let used = state(85, PadCharge::Discharging, test.now);
        test.core.read(FIRST, used, test.now);
        test.ticks(60);
        assert_eq!(test.core.hardware().turned_off.len(), 2);
    }

    #[test]
    fn pads_that_cannot_be_turned_off() {
        let mut test = Test::new(Settings::default());
        test.core.add(pad(2, Transport::Usb), test.now);
        let charging = state(85, PadCharge::Charging, test.start);
        test.core.read(PadId(2), charging, test.now);
        test.ticks(60 * 60);
        assert!(test.core.hardware().turned_off.is_empty());
        assert!(test.core.turn_off(Some(2)).is_err());
        assert!(test.core.turn_off(None).is_err(), "the first is not on");
        test.read(85, PadCharge::Discharging);
        test.core.turn_off(None).unwrap();
        test.core.hardware().turning_off_fails = true;
        assert_eq!(test.core.turn_off(Some(1)), Err("no radio".into()));
    }

    #[test]
    fn never_means_never() {
        let settings = Settings {
            idle_minutes: None,
            ..Settings::default()
        };
        let mut test = Test::new(settings);
        test.read(85, PadCharge::Discharging);
        test.ticks(3 * 60 * 60);
        assert!(test.core.hardware().turned_off.is_empty());
    }

    fn xbox_on() -> Settings {
        Settings {
            xbox_mode: true,
            ..Settings::default()
        }
    }

    #[test]
    fn xbox_follows_settings_driver_and_pads() {
        let mut test = Test::new(Settings::default());
        test.read(85, PadCharge::Discharging);
        test.ticks(1);
        // Without the driver nothing happens.
        test.core.set_settings(xbox_on(), test.now);
        test.ticks(1);
        assert!(test.core.hardware().starting.is_empty());
        test.core.hardware().driver = true;
        test.ticks(DRIVER_CHECK_INTERVAL.as_secs() as u32);
        assert_eq!(test.core.hardware().starting, [FIRST]);
        assert_eq!(test.xbox(), Xbox::Starting);
        test.finish_starts();
        assert_eq!(test.core.hardware().xbox, [FIRST]);
        assert_eq!(test.xbox(), Xbox::On { hidden: true });
        // Turned off with the PS button, and on again before the controller has gone: it waits for that.
        let off = PadState {
            online: false,
            ..state(85, PadCharge::Discharging, test.start)
        };
        test.core.read(FIRST, off, test.now);
        assert_eq!(test.core.hardware().stopping, [FIRST]);
        test.read(85, PadCharge::Discharging);
        test.ticks(3);
        assert!(
            test.core.hardware().starting.is_empty(),
            "not while stopping"
        );
        test.finish_stops();
        test.finish_starts();
        assert_eq!(test.core.hardware().xbox, [FIRST]);
        test.core.set_settings(Settings::default(), test.now);
        assert!(test.core.hardware().xbox.is_empty());
        test.finish_stops();
        assert_eq!(test.xbox(), Xbox::Off);
        test.core.set_settings(xbox_on(), test.now);
        test.finish_starts();
        test.core.remove(FIRST);
        assert!(test.core.hardware().xbox.is_empty());
        test.finish_stops();
    }

    #[test]
    fn xbox_controllers_that_are_not_wanted_any_more_go_when_they_come() {
        let mut test = Test::new(Settings::default());
        test.core.hardware().driver = true;
        test.read(85, PadCharge::Discharging);
        test.core.set_settings(xbox_on(), test.now);
        test.core.set_settings(Settings::default(), test.now);
        test.finish_starts();
        assert!(test.core.hardware().xbox.is_empty());
        test.finish_stops();
        assert_eq!(test.xbox(), Xbox::Off);
        // And for a pad that has gone meanwhile.
        test.core.set_settings(xbox_on(), test.now);
        let starting = std::mem::take(&mut test.core.hardware().starting);
        test.core.remove(FIRST);
        test.core.hardware().xbox.extend(&starting);
        test.core.xbox_started(FIRST, Ok(false), test.now);
        assert!(test.core.hardware().xbox.is_empty());
    }

    #[test]
    fn failed_xbox_controllers_are_tried_again_less_and_less_often() {
        let mut test = Test::new(Settings::default());
        test.core.hardware().driver = true;
        test.core.hardware().xbox_fails = true;
        test.read(85, PadCharge::Discharging);
        test.core.set_settings(xbox_on(), test.now);
        for wait in XBOX_RETRIES.iter().chain(&XBOX_RETRIES[3..]) {
            test.finish_starts();
            assert!(matches!(test.xbox(), Xbox::Failed { reason } if reason == "busy"));
            test.ticks(wait.as_secs() as u32 - 1);
            assert!(test.core.hardware().starting.is_empty());
            test.ticks(1);
            assert_eq!(test.core.hardware().starting, [FIRST]);
        }
        test.core.hardware().xbox_fails = false;
        test.finish_starts();
        assert_eq!(test.core.hardware().xbox, [FIRST]);
        test.core.stop();
        assert!(test.core.hardware().xbox.is_empty());
    }

    #[test]
    fn lost_xbox_controllers_come_back() {
        let mut test = Test::new(xbox_on());
        test.core.hardware().driver = true;
        test.read(85, PadCharge::Discharging);
        test.core.refresh_driver(Duration::ZERO, test.now);
        test.finish_starts();
        // The driver was updated, or the PC slept.
        test.core.hardware().lost.push(FIRST);
        test.ticks(1);
        assert_eq!(test.core.hardware().stopping, [FIRST]);
        assert!(matches!(test.xbox(), Xbox::Failed { .. }));
        test.core.hardware().lost.clear();
        test.finish_stops();
        test.ticks(XBOX_LOST_RETRY.as_secs() as u32);
        assert_eq!(test.core.hardware().starting, [FIRST]);
        test.finish_starts();
        assert_eq!(test.xbox(), Xbox::On { hidden: true });
    }

    #[test]
    fn the_driver_is_left_alone_while_the_setup_changes_it() {
        let mut test = Test::new(xbox_on());
        test.core.hardware().driver = true;
        test.read(85, PadCharge::Discharging);
        test.core.refresh_driver(Duration::ZERO, test.now);
        test.finish_starts();
        test.core.leave_driver(test.now);
        assert_eq!(test.core.hardware().stopping, [FIRST]);
        test.finish_stops();
        assert_eq!(test.xbox(), Xbox::Off);
        // It disappears and comes back meanwhile, and nobody asks for it.
        test.core.hardware().driver = false;
        test.ticks(120);
        let seen = test.core.state(false, test.now).xbox_driver;
        assert!(matches!(seen, Driver::Installed { .. }), "not looked at");
        assert!(test.core.hardware().starting.is_empty());
        test.core.hardware().driver = true;
        test.core.driver_changed(test.now);
        assert_eq!(test.core.hardware().starting, [FIRST]);
        test.finish_starts();

        // A setup that never comes back does not keep the Xbox mode off for ever.
        test.core.leave_driver(test.now);
        test.finish_stops();
        test.ticks((DRIVER_LEFT_FOR + DRIVER_CHECK_INTERVAL).as_secs() as u32);
        assert_eq!(test.core.hardware().starting, [FIRST]);
    }

    #[test]
    fn no_pad_is_turned_off_right_after_sleep() {
        let settings = Settings {
            idle_minutes: Some(5),
            ..Settings::default()
        };
        let mut test = Test::new(settings);
        test.read(85, PadCharge::Discharging);
        test.ticks(1);
        // The PC slept for an hour; the pad's last activity looks old.
        test.now += Duration::from_secs(3600);
        // The first tick is the late one.
        test.ticks(AFTER_SLEEP.as_secs() as u32);
        assert!(test.core.hardware().turned_off.is_empty());
        test.ticks(1);
        assert_eq!(test.core.hardware().turned_off, [MAC]);
    }

    #[test]
    fn idle_pads_are_turned_off_while_the_pc_dozes() {
        let settings = Settings {
            idle_minutes: Some(5),
            ..Settings::default()
        };
        let mut test = Test::new(settings);
        test.read(85, PadCharge::Discharging);
        test.ticks(1);
        // Windows lets the service run for a moment every 30 to 70 seconds.
        for gap in [31, 39, 67, 31, 67, 30] {
            test.now += Duration::from_secs(gap - 1);
            test.ticks(1);
        }
        assert!(test.core.hardware().turned_off.is_empty(), "too early");
        test.now += Duration::from_secs(66);
        test.ticks(1);
        assert_eq!(test.core.hardware().turned_off, [MAC]);
    }

    #[test]
    fn one_sleep_counts_once() {
        let mut test = Test::new(Settings::default());
        let mut after = |seconds| {
            test.now += Duration::from_secs(seconds);
            test.core.woke_up(test.now)
        };
        assert!(!after(1), "the first tick");
        assert!(!after(1));
        assert!(after(31));
        for gap in [39, 1, 67, 1, 1, 30] {
            assert!(!after(gap), "the same sleep");
        }
        assert!(after(3600), "a long one always counts");
        for _ in 0..AFTER_SLEEP.as_secs() {
            assert!(!after(1));
        }
        assert!(after(31), "awake for a minute, then asleep again");
    }

    #[test]
    fn the_state_for_the_windows() {
        let mut test = Test::new(Settings::default());
        let state = test.core.state(true, test.now);
        assert_eq!(state.pads.len(), 1);
        assert!(!state.pads[0].online && state.pads[0].battery.is_none());
        test.read(65, PadCharge::Discharging);
        test.ticks(90);
        let state = test.core.state(true, test.now);
        let first = &state.pads[0];
        assert!(first.online && first.can_turn_off && state.start_with_windows);
        assert_eq!(
            (first.number, first.battery, first.idle_seconds),
            (1, Some(65), 90)
        );
        test.core.add(pad_info_again(), test.now);
        assert_eq!(
            test.core.state(true, test.now).pads.len(),
            1,
            "the same pad"
        );
        test.core.add(pad(7, Transport::Usb), test.now);
        test.core.remove(FIRST);
        test.core.add(pad(8, Transport::Usb), test.now);
        let numbers: Vec<_> = test
            .core
            .state(true, test.now)
            .pads
            .iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, [2, 3]);
    }

    fn pad_info_again() -> PadInfo {
        PadInfo {
            exclusive: true,
            ..pad(1, Transport::Bluetooth)
        }
    }
}

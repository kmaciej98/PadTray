// SPDX-License-Identifier: Apache-2.0

//! The thread that owns the [`Core`]: it passes on what the pads say and what the clients ask, ticks every second and
//! sends the state and the notices to whoever watches.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError},
    time::{Duration, Instant},
};

use padtray_pad::{PadId, PadInfo, PadState};

use super::core::{Core, Hardware};
use crate::{
    config::Settings,
    log,
    protocol::{Reply, Request, State},
    Result,
};

const TICK: Duration = Duration::from_secs(1);
/// Watchers get the state at least this often, so that both sides notice when the other has gone.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// The state of the driver shown in a window that has just opened is not older than this.
const FRESH_DRIVER: Duration = Duration::from_secs(5);
/// Whether the service starts with Windows can also be changed elsewhere, in the Services console for example.
const START_CHECK_INTERVAL: Duration = Duration::from_secs(30);

pub enum Event {
    PadAdded(PadInfo),
    PadRemoved(PadId),
    PadState(PadId, PadState),
    /// The result of [`Hardware::start_xbox`].
    XboxStarted(PadId, Result<bool, String>),
    /// The end of [`Hardware::stop_xbox`].
    XboxStopped(PadId),
    Client(ClientEvent),
    /// The setup asks for the tray in the session of the user.
    StartTray,
    /// The setup changes the driver for the Xbox mode, until [`Event::DriverChanged`].
    LeaveDriver,
    DriverChanged,
    Stop,
}

/// What comes from a connection to the pipe.
pub enum ClientEvent {
    /// The answer goes to the sender, which waits for one. The number is the Windows session of the client, for the log.
    Request(Request, u32, SyncSender<Reply>),
    /// Everything for the watcher goes to the sender until it is gone.
    Watch(SyncSender<Reply>),
}

/// What the hub needs of Windows apart from the pads.
pub trait Host {
    fn save(&mut self, settings: &Settings) -> Result<()>;
    fn start_with_windows(&mut self) -> bool;
    fn set_start_with_windows(&mut self, on: bool) -> Result<()>;
    fn start_tray(&mut self);
}

struct Watchers {
    senders: Vec<SyncSender<Reply>>,
    last: Option<State>,
    sent: Instant,
}

impl Watchers {
    /// Gives up on watchers that are gone or do not keep up.
    fn send(&mut self, reply: &Reply) {
        self.senders
            .retain(|sender| match sender.try_send(reply.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    log::warning!("A watcher does not keep up and is dropped");
                    false
                }
                Err(TrySendError::Disconnected(_)) => false,
            });
    }

    fn publish(&mut self, state: State, now: Instant) {
        if self.last.as_ref() == Some(&state) && now.duration_since(self.sent) < HEARTBEAT {
            return;
        }
        self.send(&Reply::State {
            state: state.clone(),
        });
        self.last = Some(state);
        self.sent = now;
    }
}

/// Runs until [`Event::Stop`] arrives or every sender is gone. Returns the core, whose controllers are stopping.
pub fn run<H: Hardware>(
    mut core: Core<H>,
    events: &Receiver<Event>,
    host: &mut dyn Host,
) -> Core<H> {
    let start = Instant::now();
    let mut watchers = Watchers {
        senders: Vec::new(),
        last: None,
        sent: start,
    };
    let mut start_with_windows = host.start_with_windows();
    let mut start_checked = start;
    let mut next_tick = start + TICK;
    core.refresh_driver(Duration::ZERO, start);
    loop {
        let timeout = next_tick.saturating_duration_since(Instant::now());
        let event = match events.recv_timeout(timeout) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let now = Instant::now();
        match event {
            Some(Event::Stop) => break,
            Some(Event::PadAdded(info)) => core.add(info, now),
            Some(Event::PadRemoved(id)) => core.remove(id),
            Some(Event::PadState(id, state)) => core.read(id, state, now),
            Some(Event::XboxStarted(id, result)) => core.xbox_started(id, result, now),
            Some(Event::XboxStopped(id)) => core.xbox_stopped(id, now),
            Some(Event::StartTray) => host.start_tray(),
            Some(Event::LeaveDriver) => core.leave_driver(now),
            Some(Event::DriverChanged) => core.driver_changed(now),
            Some(Event::Client(ClientEvent::Watch(sender))) => {
                core.refresh_driver(FRESH_DRIVER, now);
                start_with_windows = host.start_with_windows();
                start_checked = now;
                watchers.senders.push(sender);
                // The new watcher needs the state at once. The others get it once more, which does no harm.
                watchers.last = None;
            }
            Some(Event::Client(ClientEvent::Request(request, session, answer))) => {
                let reply = handle(
                    &mut core,
                    request,
                    session,
                    host,
                    &mut start_with_windows,
                    now,
                );
                // The client may have given up waiting.
                let _ = answer.try_send(reply);
            }
            None => {}
        }
        // Also while events keep coming, so that many requests cannot hold up the notices and turning pads off.
        if now >= next_tick {
            next_tick += TICK;
            // After the PC slept, there is no point in catching up.
            if next_tick < now {
                next_tick = now + TICK;
            }
            if now.duration_since(start_checked) >= START_CHECK_INTERVAL {
                start_with_windows = host.start_with_windows();
                start_checked = now;
            }
            let notices = core.tick(now);
            if core.settings().notices {
                for notice in notices {
                    watchers.send(&Reply::Notice { notice });
                }
            }
        }
        watchers.publish(core.state(start_with_windows, now), now);
    }
    core.stop();
    core
}

fn handle<H: Hardware>(
    core: &mut Core<H>,
    request: Request,
    session: u32,
    host: &mut dyn Host,
    start_with_windows: &mut bool,
    now: Instant,
) -> Reply {
    let result = match request {
        Request::Get {} => {
            core.refresh_driver(FRESH_DRIVER, now);
            *start_with_windows = host.start_with_windows();
            Ok(())
        }
        // Nothing to write and nothing to log.
        Request::SetSettings { settings } if settings == core.settings() => Ok(()),
        Request::SetSettings { settings } => {
            let saved = host.save(&settings).map_err(|e| e.to_string());
            if saved.is_ok() {
                log::info!("Settings changed in session {session}: {settings:?}");
                core.set_settings(settings, now);
            }
            saved
        }
        Request::SetStartWithWindows { on } => {
            let result = if on == *start_with_windows {
                Ok(())
            } else {
                log::info!("Start with Windows set to {on} in session {session}");
                host.set_start_with_windows(on).map_err(|e| e.to_string())
            };
            *start_with_windows = host.start_with_windows();
            result
        }
        Request::TurnOff { pad } => {
            log::info!("Session {session} asks to turn off pad {pad:?}");
            core.turn_off(pad)
        }
        // Handled by the server, which keeps the connection for it.
        Request::Watch {} => Err("not a question".into()),
    };
    match result {
        Ok(()) => Reply::State {
            state: core.state(*start_with_windows, now),
        },
        Err(reason) => Reply::Failed { reason },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        sync::mpsc::{self, Sender},
        thread,
    };

    use padtray_pad::{Charge, Transport};

    use super::*;
    use crate::{
        protocol::NoticeKind,
        service::core::tests::{pad, state, FakePc},
        Error,
    };

    #[derive(Default)]
    pub struct FakeHost {
        pub start: bool,
        pub saved: Vec<Settings>,
    }

    impl Host for FakeHost {
        fn save(&mut self, settings: &Settings) -> Result<()> {
            if settings.idle_minutes == Some(13) {
                return Err(Error::Other("disk full".into()));
            }
            self.saved.push(*settings);
            Ok(())
        }

        fn start_with_windows(&mut self) -> bool {
            self.start
        }

        fn set_start_with_windows(&mut self, on: bool) -> Result<()> {
            self.start = on;
            Ok(())
        }

        fn start_tray(&mut self) {}
    }

    /// Runs a hub in a thread until the returned sender is dropped.
    pub fn start(settings: Settings) -> (Sender<Event>, thread::JoinHandle<FakeHost>) {
        let (sender, receiver) = mpsc::channel();
        let hub = thread::spawn(move || {
            let mut host = FakeHost::default();
            drop(run(
                Core::new(FakePc::default(), settings),
                &receiver,
                &mut host,
            ));
            host
        });
        (sender, hub)
    }

    fn ask(hub: &Sender<Event>, request: Request) -> Reply {
        let (answer, answered) = mpsc::sync_channel(1);
        hub.send(Event::Client(ClientEvent::Request(request, 1, answer)))
            .unwrap();
        answered.recv().unwrap()
    }

    #[test]
    fn requests_are_answered() {
        let (hub, thread) = start(Settings::default());
        let changed = Settings {
            notices: false,
            ..Settings::default()
        };
        let Reply::State { state } = ask(&hub, Request::SetSettings { settings: changed }) else {
            panic!()
        };
        assert_eq!(state.settings, changed);
        // The same again is not written again.
        assert!(matches!(
            ask(&hub, Request::SetSettings { settings: changed }),
            Reply::State { .. }
        ));
        let failing = Settings {
            idle_minutes: Some(13),
            ..Settings::default()
        };
        assert!(matches!(
            ask(&hub, Request::SetSettings { settings: failing }),
            Reply::Failed { .. }
        ));
        let Reply::State { state } = ask(&hub, Request::SetStartWithWindows { on: true }) else {
            panic!()
        };
        assert!(state.start_with_windows && state.settings == changed);
        assert!(matches!(
            ask(&hub, Request::TurnOff { pad: None }),
            Reply::Failed { .. }
        ));
        hub.send(Event::Stop).unwrap();
        assert_eq!(thread.join().unwrap().saved, [changed]);
    }

    #[test]
    fn watchers_get_the_state_and_the_notices() {
        let (hub, thread) = start(Settings::default());
        let (sender, watched) = mpsc::sync_channel(64);
        hub.send(Event::Client(ClientEvent::Watch(sender))).unwrap();
        let Ok(Reply::State { state: first }) = watched.recv() else {
            panic!()
        };
        assert!(first.pads.is_empty());
        hub.send(Event::PadAdded(pad(4, Transport::Bluetooth)))
            .unwrap();
        let reading = state(5, Charge::Discharging, Instant::now());
        hub.send(Event::PadState(PadId(4), reading)).unwrap();
        let mut notice = None;
        while notice.is_none() {
            match watched.recv().unwrap() {
                Reply::Notice { notice: got } => notice = Some(got),
                Reply::State { state: now } => assert_eq!(now.pads.len(), 1),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(notice.unwrap().kind, NoticeKind::Critical);
        drop(hub);
        thread.join().unwrap();
        // The hub has ended, and with it the watch.
        while watched.recv().is_ok() {}
    }

    #[test]
    fn many_requests_do_not_hold_up_the_ticks() {
        let (hub, thread) = start(Settings::default());
        let (sender, watched) = mpsc::sync_channel(1024);
        hub.send(Event::Client(ClientEvent::Watch(sender))).unwrap();
        hub.send(Event::PadAdded(pad(4, Transport::Bluetooth)))
            .unwrap();
        let reading = state(5, Charge::Discharging, Instant::now());
        hub.send(Event::PadState(PadId(4), reading)).unwrap();
        // Requests without a pause for longer than a tick.
        let flood = Instant::now();
        while flood.elapsed() < Duration::from_millis(2500) {
            ask(&hub, Request::Get {});
        }
        let notice = watched
            .try_iter()
            .any(|reply| matches!(reply, Reply::Notice { .. }));
        assert!(notice, "the tick ran during the requests");
        drop(hub);
        thread.join().unwrap();
    }
}

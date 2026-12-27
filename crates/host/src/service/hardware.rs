// SPDX-License-Identifier: Apache-2.0

//! The pads and the Xbox controllers of this PC, for the [`Core`](super::core::Core).
//!
//! The controls of a pad go straight from the thread that reads it to its Xbox controller, without passing the hub, so
//! that they are not delayed by anything else the service does. Nothing in the callback of `watch` waits: the hub's
//! channel has no limit, and attaching and detaching, which wait for Windows, happen on threads of their own.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread::{self, JoinHandle},
};

use padtray_pad::{watch, PadEvent, PadId, Watcher};
use padtray_xbox::{driver_status, map, DriverStatus, Output, VirtualPad};

use super::{core::Hardware, hub::Event};
use crate::{error::Context, log, protocol::Driver, Error, Result};

/// The Xbox controller of each pad that has one, with the identity of the pad.
type Controllers = Arc<Mutex<HashMap<PadId, (VirtualPad, String)>>>;
/// One lock for each physical pad, by its identity. Attaching and detaching hold it, so that they never overlap for the
/// same pad, also when it comes back under a new id: a detach that ends after a new attach would share the pad again.
type Turns = Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>;

pub struct Pads {
    watcher: Arc<Watcher>,
    controllers: Controllers,
    turns: Turns,
    /// Attaching and detaching take a moment. The service waits for them before it ends.
    threads: Vec<JoinHandle<()>>,
    /// Set when the service ends: attaching that has not begun yet does not begin.
    ending: Arc<AtomicBool>,
    events: Sender<Event>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere leaves the maps as they were: each entry is added or removed whole.
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The lock of a physical pad, see [`Turns`].
fn turn_of(turns: &Turns, identity: &str) -> Arc<Mutex<()>> {
    lock(turns).entry(identity.to_owned()).or_default().clone()
}

impl Pads {
    /// Starts to watch the pads. What happens to them goes to `events`.
    pub fn start(events: Sender<Event>) -> Result<Self> {
        let controllers = Controllers::default();
        let (to_hub, routed) = (Mutex::new(events.clone()), controllers.clone());
        let watcher = watch(
            move |event| {
                let event = match event {
                    PadEvent::Added(info) => Event::PadAdded(info),
                    PadEvent::Removed(id) => Event::PadRemoved(id),
                    PadEvent::State(id, state) => Event::PadState(id, state),
                    PadEvent::Input(id, input) => {
                        if let Some((controller, _)) = lock(&routed).get(&id) {
                            controller.update(&map(&input));
                        }
                        return;
                    }
                };
                // Nobody listens any more when the service is stopping.
                let _ = lock(&to_hub).send(event);
            },
            // Pads are opened shared. The Xbox mode opens them again without sharing, see `start_xbox`.
            |_| false,
        )
        .map_err(|e| Error::Other(format!("the pads cannot be watched: {e}")))?;
        Ok(Self {
            watcher: Arc::new(watcher),
            controllers,
            turns: Turns::default(),
            threads: Vec::new(),
            ending: Arc::new(AtomicBool::new(false)),
            events,
        })
    }

    fn spawn(&mut self, work: impl FnOnce() + Send + 'static) -> Result<()> {
        self.threads.retain(|thread| !thread.is_finished());
        let thread = thread::Builder::new()
            .name("xbox".into())
            .spawn(work)
            .context("starting a thread")?;
        self.threads.push(thread);
        Ok(())
    }
}

impl Hardware for Pads {
    fn turn_off(&mut self, mac: [u8; 6]) -> Result<(), String> {
        padtray_pad::turn_off(mac).map_err(|e| e.to_string())
    }

    fn start_xbox(&mut self, pad: PadId) {
        let (watcher, controllers, turns, ending, events) = (
            self.watcher.clone(),
            self.controllers.clone(),
            self.turns.clone(),
            self.ending.clone(),
            self.events.clone(),
        );
        let started = self.spawn(move || {
            let result = attach(pad, &watcher, &controllers, &turns, &ending);
            let _ = events.send(Event::XboxStarted(pad, result));
        });
        if let Err(e) = started {
            let _ = self
                .events
                .send(Event::XboxStarted(pad, Err(e.to_string())));
        }
    }

    fn stop_xbox(&mut self, pad: PadId) {
        let Some((controller, identity)) = lock(&self.controllers).remove(&pad) else {
            let _ = self.events.send(Event::XboxStopped(pad));
            return;
        };
        let (watcher, turns, events) = (
            self.watcher.clone(),
            self.turns.clone(),
            self.events.clone(),
        );
        // Detaching waits for Windows, which takes a moment.
        let stopping = self.spawn(move || {
            let turn = turn_of(&turns, &identity);
            let _turn = lock(&turn);
            detach(pad, controller, &watcher);
            let _ = events.send(Event::XboxStopped(pad));
        });
        if let Err(e) = stopping {
            // The driver removes it when the service ends.
            log::warning!("An Xbox controller cannot be detached now: {e}");
            let _ = self.events.send(Event::XboxStopped(pad));
        }
    }

    fn xbox_alive(&mut self, pad: PadId) -> bool {
        lock(&self.controllers)
            .get(&pad)
            .is_some_and(|(controller, _)| controller.is_connected())
    }

    fn driver(&mut self) -> Driver {
        match driver_status() {
            DriverStatus::Missing => Driver::Missing,
            DriverStatus::Installed { version, outdated } => Driver::Installed {
                version: version.map(|version| version.to_string()),
                outdated,
            },
            DriverStatus::Broken { reason } => Driver::Broken { reason },
        }
    }
}

impl Drop for Pads {
    /// Waits for what is being attached or detached, then detaches what is left, so that no Xbox controller stays
    /// without its pad.
    fn drop(&mut self) {
        self.ending.store(true, Ordering::SeqCst);
        for thread in self.threads.drain(..) {
            // A panic there is in the log.
            let _ = thread.join();
        }
        let left: Vec<_> = lock(&self.controllers).drain().collect();
        for (pad, (controller, _)) in left {
            detach(pad, controller, &self.watcher);
        }
    }
}

/// Hides the pad from games and attaches its Xbox controller. Returns whether hiding worked.
fn attach(
    pad: PadId,
    watcher: &Arc<Watcher>,
    controllers: &Controllers,
    turns: &Turns,
    ending: &AtomicBool,
) -> Result<bool, String> {
    let identity = watcher
        .identity(pad)
        .map_err(|e| format!("the pad cannot be identified: {e}"))?;
    let turn = turn_of(turns, &identity);
    let _turn = lock(&turn);
    if ending.load(Ordering::SeqCst) {
        return Err("the service is stopping".into());
    }
    let hidden = match watcher.set_exclusive(pad, true) {
        Ok(()) => true,
        // Another program, maybe a game, has it open already. It stays open shared, and works anyway.
        Err(padtray_pad::Error::InUse) => false,
        Err(e) => return Err(format!("the pad cannot be opened: {e}")),
    };
    let output = watcher.clone();
    // Rumble and lights only queue the newest value for the pad.
    let attached = VirtualPad::attach(move |message| {
        // A pad that has gone meanwhile refuses, which does not matter.
        let _ = match message {
            Output::Rumble { big, small } => output.rumble(pad, big, small),
            Output::Player(player) => output.player_leds(pad, player),
        };
    });
    match attached {
        Ok(controller) => {
            lock(controllers).insert(pad, (controller, identity));
            Ok(hidden)
        }
        Err(e) => {
            let _ = watcher.set_exclusive(pad, false);
            Err(e.to_string())
        }
    }
}

fn detach(pad: PadId, controller: VirtualPad, watcher: &Watcher) {
    if let Err(e) = controller.detach() {
        log::warning!("An Xbox controller was not detached cleanly: {e}");
    }
    // A game may have left it rumbling.
    let _ = watcher.rumble(pad, 0, 0);
    let _ = watcher.player_leds(pad, 0);
    // The pad may have gone, which is fine.
    let _ = watcher.set_exclusive(pad, false);
}

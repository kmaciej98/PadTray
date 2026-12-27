// SPDX-License-Identifier: Apache-2.0
//! One virtual Xbox 360 controller, from plugging in to unplugging.

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    bus::{Bus, Code, Event, Feedback},
    Output, Result, XboxInput,
};

/// ERROR_NO_MORE_ITEMS: Windows has not asked for a new state yet. It asks again within a millisecond or so.
const NOT_ASKED: Code = Code(259);
const ASK_AGAIN: Duration = Duration::from_millis(1);
/// While the PC falls asleep Windows does not ask at all. After a while there is no need to try that often.
const ASK_AGAIN_LATER: Duration = Duration::from_millis(20);
const EAGER_TRIES: u32 = 200;
/// Windows asks all the time while the controller works. After the driver has aborted its requests, for example when the PC
/// slept, that may never begin again, and only a new controller helps.
const NOT_ASKED_FOR: Duration = Duration::from_secs(10);
/// Other errors may pass. If they last this long, the controller has gone.
const LOST_AFTER: Duration = Duration::from_secs(2);

/// The driver's side of one controller. Replaced in the tests.
trait Controller: Send + Sync + 'static {
    fn submit(&self, input: &XboxInput) -> Result<(), Code>;
    /// Waits for the next change. Ends with an error after [`Controller::stop`].
    fn next_feedback(&self) -> Result<Feedback, Code>;
    fn stop(&self);
    fn unplug(&self) -> Result<(), Code>;
}

struct Plugged {
    bus: Bus,
    number: u32,
    stop: Event,
}

impl Controller for Plugged {
    fn submit(&self, input: &XboxInput) -> Result<(), Code> {
        self.bus.submit(self.number, input)
    }

    fn next_feedback(&self) -> Result<Feedback, Code> {
        self.bus.next_feedback(self.number, &self.stop)
    }

    fn stop(&self) {
        self.stop.set();
    }

    fn unplug(&self) -> Result<(), Code> {
        self.bus.unplug(self.number)
    }
}

/// What the threads share.
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    newest: XboxInput,
    /// The last one Windows took. Nothing yet at the start, so that the first one is always sent.
    taken: Option<XboxInput>,
    stopping: bool,
    lost: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Every change is a single assignment, so the state is whole even after a panic.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lose(&self) {
        self.lock().lost = true;
        self.changed.notify_all();
    }
}

/// A virtual wired Xbox 360 controller. Unplugged when dropped, and by the driver if the process crashes.
pub struct VirtualPad {
    controller: Arc<dyn Controller>,
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
    plugged: Option<Arc<Plugged>>,
}

impl VirtualPad {
    /// Plugs in a new controller. `on_output` receives rumble and the player number, on a thread of its own, one at a
    /// time. Takes a few seconds the first time; do not call it from a thread that carries input.
    pub fn attach(on_output: impl FnMut(Output) + Send + 'static) -> Result<Self> {
        let bus = Bus::open()?;
        let stop = Event::new()?;
        let number = bus.plug_in()?;
        let plugged = Arc::new(Plugged { bus, number, stop });
        let mut pad = Self::start(plugged.clone(), on_output)?;
        pad.plugged = Some(plugged);
        Ok(pad)
    }

    fn start(
        controller: Arc<dyn Controller>,
        on_output: impl FnMut(Output) + Send + 'static,
    ) -> Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        // Dropping this, when the second thread does not start, ends the first.
        let mut pad = Self {
            controller: controller.clone(),
            shared: shared.clone(),
            threads: Vec::new(),
            plugged: None,
        };
        let (sender, state) = (controller.clone(), shared.clone());
        pad.threads.push(
            thread::Builder::new()
                .name("xbox input".into())
                .spawn(move || send_states(&*sender, &state))?,
        );
        pad.threads.push(
            thread::Builder::new()
                .name("xbox output".into())
                .spawn(move || receive_output(&*controller, &shared, on_output))?,
        );
        Ok(pad)
    }

    /// Notes the controller's newest state, which another thread hands to Windows at once. Never waits. States that come
    /// faster than Windows takes them are skipped, but never the last one.
    pub fn update(&self, input: &XboxInput) {
        let mut state = self.shared.lock();
        if state.newest != *input {
            state.newest = *input;
            self.shared.changed.notify_all();
        }
    }

    /// False once the controller has gone, for example because the driver was updated or removed. Attach a new one then.
    pub fn is_connected(&self) -> bool {
        !self.shared.lock().lost
    }

    /// The place in XInput, 0 to 3. For the test tool.
    pub fn user_index(&self) -> Option<u32> {
        let plugged = self.plugged.as_ref()?;
        plugged.bus.user_index(plugged.number).ok()
    }

    /// Unplugs the controller. Takes a few seconds at most.
    pub fn detach(mut self) -> Result<()> {
        self.end()
    }

    fn end(&mut self) -> Result<()> {
        if self.threads.is_empty() {
            return Ok(());
        }
        self.shared.lock().stopping = true;
        self.shared.changed.notify_all();
        self.controller.stop();
        for thread in self.threads.drain(..) {
            // A panic there has been reported by the panic hook.
            let _ = thread.join();
        }
        if self.shared.lock().lost {
            return Ok(());
        }
        Ok(self.controller.unplug().map_err(std::io::Error::from)?)
    }
}

impl Drop for VirtualPad {
    fn drop(&mut self) {
        // If it fails, closing the connection to the driver, which comes next, unplugs the controller too.
        let _ = self.end();
    }
}

/// Hands every new state to Windows until the controller is stopped or lost.
///
/// The driver keeps no state that Windows has not asked for yet. Without another try, a button released at the wrong
/// moment would stay pressed until something else changes.
fn send_states(controller: &dyn Controller, shared: &Shared) {
    padtray_pad::raise_priority();
    let mut refused = 0;
    let mut refused_since: Option<Instant> = None;
    let mut failing_since: Option<Instant> = None;
    loop {
        let input = {
            let mut state = shared.lock();
            while !state.stopping && !state.lost && state.taken == Some(state.newest) {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if state.stopping || state.lost {
                return;
            }
            state.newest
        };
        let wait = match controller.submit(&input) {
            Ok(()) => {
                shared.lock().taken = Some(input);
                (refused, refused_since, failing_since) = (0, None, None);
                continue;
            }
            Err(NOT_ASKED) => {
                refused += 1;
                failing_since = None;
                if refused_since.get_or_insert_with(Instant::now).elapsed() >= NOT_ASKED_FOR {
                    return shared.lose();
                }
                if refused < EAGER_TRIES {
                    ASK_AGAIN
                } else {
                    ASK_AGAIN_LATER
                }
            }
            Err(_) if failing_since.is_none_or(|since| since.elapsed() < LOST_AFTER) => {
                failing_since.get_or_insert_with(Instant::now);
                ASK_AGAIN_LATER
            }
            Err(_) => return shared.lose(),
        };
        // Not a wait for a change: with a pad that changes all the time that would end at once.
        thread::sleep(wait);
    }
}

/// Passes on what games do with the controller, each value when it changes.
fn receive_output(controller: &dyn Controller, shared: &Shared, mut on_output: impl FnMut(Output)) {
    let (mut rumble, mut place) = ((0, 0), None);
    let mut failing_since: Option<Instant> = None;
    loop {
        let result = controller.next_feedback();
        if shared.lock().stopping {
            return;
        }
        match result {
            Ok(Feedback {
                big,
                small,
                place: new_place,
            }) => {
                failing_since = None;
                if rumble != (big, small) {
                    rumble = (big, small);
                    on_output(Output::Rumble { big, small });
                }
                if new_place < 4 && place != Some(new_place) {
                    place = Some(new_place);
                    on_output(Output::Player(new_place + 1));
                }
            }
            // Not ended by us: the device is going away, or the PC falls asleep.
            Err(_) => {
                let since = *failing_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= LOST_AFTER {
                    return shared.lose();
                }
                thread::sleep(ASK_AGAIN_LATER);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{
            atomic::{AtomicBool, AtomicU32, Ordering},
            mpsc,
        },
    };

    use super::*;

    #[derive(Default)]
    struct Fake {
        /// Answers to `submit`, then always success.
        answers: Mutex<VecDeque<Code>>,
        gone: AtomicBool,
        taken: Mutex<Vec<XboxInput>>,
        tries: AtomicU32,
        feedback: Mutex<VecDeque<Feedback>>,
        stopped: AtomicBool,
        unplugged: AtomicU32,
    }

    /// ERROR_DEV_NOT_EXIST.
    const GONE: Code = Code(55);

    impl Controller for Fake {
        fn submit(&self, input: &XboxInput) -> Result<(), Code> {
            self.tries.fetch_add(1, Ordering::SeqCst);
            if self.gone.load(Ordering::SeqCst) {
                return Err(GONE);
            }
            if let Some(code) = self.answers.lock().unwrap().pop_front() {
                return Err(code);
            }
            self.taken.lock().unwrap().push(*input);
            Ok(())
        }

        fn next_feedback(&self) -> Result<Feedback, Code> {
            loop {
                if self.stopped.load(Ordering::SeqCst) {
                    // ERROR_OPERATION_ABORTED
                    return Err(Code(995));
                }
                if self.gone.load(Ordering::SeqCst) {
                    return Err(GONE);
                }
                if let Some(feedback) = self.feedback.lock().unwrap().pop_front() {
                    return Ok(feedback);
                }
                thread::sleep(Duration::from_millis(1));
            }
        }

        fn stop(&self) {
            self.stopped.store(true, Ordering::SeqCst);
        }

        fn unplug(&self) -> Result<(), Code> {
            self.unplugged.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn pressed(buttons: u16) -> XboxInput {
        XboxInput {
            buttons,
            ..XboxInput::default()
        }
    }

    fn until(what: &str, condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn the_virtual_pad_can_be_shared_between_threads() {
        fn shareable<T: Send + Sync>() {}
        shareable::<VirtualPad>();
    }

    #[test]
    fn a_refused_state_is_sent_again() {
        let fake = Arc::new(Fake::default());
        let pad = VirtualPad::start(fake.clone(), |_| {}).unwrap();
        until("the first state is always sent", || {
            fake.taken.lock().unwrap().len() == 1
        });
        pad.update(&pressed(1));
        until("pressed", || {
            fake.taken.lock().unwrap().last() == Some(&pressed(1))
        });
        // Windows is not ready for the release, which is the last change.
        *fake.answers.lock().unwrap() = [NOT_ASKED; 5].into();
        pad.update(&pressed(0));
        until("released", || {
            fake.taken.lock().unwrap().last() == Some(&pressed(0))
        });
        let tries = fake.tries.load(Ordering::SeqCst);
        pad.update(&pressed(0));
        thread::sleep(Duration::from_millis(30));
        assert_eq!(
            fake.tries.load(Ordering::SeqCst),
            tries,
            "nothing new, nothing to send"
        );
        assert!(pad.is_connected());
        pad.detach().unwrap();
        assert_eq!(fake.unplugged.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn only_the_newest_state_matters() {
        let fake = Arc::new(Fake::default());
        *fake.answers.lock().unwrap() = [NOT_ASKED; 50].into();
        let pad = VirtualPad::start(fake.clone(), |_| {}).unwrap();
        for buttons in 1..=1000 {
            pad.update(&pressed(buttons));
        }
        until("the newest", || {
            fake.taken.lock().unwrap().last() == Some(&pressed(1000))
        });
        assert!(
            fake.taken.lock().unwrap().len() < 1000,
            "older ones are skipped"
        );
    }

    #[test]
    fn a_lost_controller_is_noticed_and_not_unplugged() {
        let fake = Arc::new(Fake::default());
        let pad = VirtualPad::start(fake.clone(), |_| {}).unwrap();
        *fake.answers.lock().unwrap() = [GONE; 3].into();
        pad.update(&pressed(1));
        until("a short failure passes", || {
            fake.taken.lock().unwrap().last() == Some(&pressed(1))
        });
        assert!(pad.is_connected());
        fake.gone.store(true, Ordering::SeqCst);
        until("lost", || !pad.is_connected());
        pad.detach().unwrap();
        assert_eq!(fake.unplugged.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn output_is_passed_on_when_it_changes() {
        let fake = Arc::new(Fake::default());
        let feedback = |big, small, place| Feedback { big, small, place };
        *fake.feedback.lock().unwrap() = [
            feedback(0, 0, 0xFF),
            feedback(0, 0, 1),
            feedback(200, 10, 1),
            feedback(200, 10, 1),
            feedback(0, 0, 1),
        ]
        .into();
        let (send, received) = mpsc::channel();
        let pad = VirtualPad::start(fake, move |output| send.send(output).unwrap()).unwrap();
        let next = || received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(next(), Output::Player(2));
        assert_eq!(
            next(),
            Output::Rumble {
                big: 200,
                small: 10
            }
        );
        assert_eq!(next(), Output::Rumble { big: 0, small: 0 });
        drop(pad);
        assert!(
            received.recv().is_err(),
            "nothing else, and the thread has ended"
        );
    }

    #[test]
    fn dropping_unplugs() {
        let fake = Arc::new(Fake::default());
        drop(VirtualPad::start(fake.clone(), |_| {}).unwrap());
        assert_eq!(fake.unplugged.load(Ordering::SeqCst), 1);
    }
}

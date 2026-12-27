// SPDX-License-Identifier: Apache-2.0
//! The queue between the threads that read the pads and the thread that calls the user's callback.
//!
//! Controls change up to 250 times a second per pad, and only the newest state matters: a callback that falls behind
//! must get the current controls, not a backlog of old ones. So input is kept as one value per pad that newer input
//! replaces, and only the other events (added, removed, state, which come a few times a minute) queue up.

use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use crate::report::Input;
use crate::watch::PadEvent;
use crate::PadId;

#[derive(Default)]
pub struct Queue {
    state: Mutex<State>,
    ready: Condvar,
}

#[derive(Default)]
struct State {
    items: VecDeque<Item>,
    /// The newest unsent input of each pad that has an `Item::Input` in `items`.
    inputs: HashMap<PadId, Input>,
    closed: bool,
}

enum Item {
    Event(PadEvent),
    Input(PadId),
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, event: PadEvent) {
        let mut state = self.lock();
        if state.closed {
            return;
        }
        match event {
            PadEvent::Input(id, input) => {
                // Already waiting: the newer value takes its place, in the same position.
                if state.inputs.insert(id, input).is_none() {
                    state.items.push_back(Item::Input(id));
                }
            }
            other => state.items.push_back(Item::Event(other)),
        }
        drop(state);
        self.ready.notify_one();
    }

    /// The next event; waits for one. None once the queue is closed and empty.
    pub fn pop(&self) -> Option<PadEvent> {
        let mut state = self.lock();
        loop {
            match state.items.pop_front() {
                Some(Item::Event(e)) => return Some(e),
                Some(Item::Input(id)) => {
                    if let Some(input) = state.inputs.remove(&id) {
                        return Some(PadEvent::Input(id, input));
                    }
                }
                None if state.closed => return None,
                None => {
                    state = self
                        .ready
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner)
                }
            }
        }
    }

    /// Ends the queue: what is in it is still delivered, nothing new is taken.
    pub fn close(&self) {
        self.lock().closed = true;
        self.ready.notify_all();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().items.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(lx: u8) -> Input {
        Input {
            lx,
            ..Input::default()
        }
    }

    #[test]
    fn newest_input_wins_and_keeps_its_place() {
        let q = Queue::default();
        let (a, b) = (PadId(1), PadId(2));
        for i in 0..100 {
            q.push(PadEvent::Input(a, input(i)));
        }
        q.push(PadEvent::Removed(b));
        q.push(PadEvent::Input(a, input(200)));
        assert_eq!(
            q.len(),
            2,
            "one input and one other event, however many inputs came"
        );
        assert_eq!(q.pop(), Some(PadEvent::Input(a, input(200))));
        assert_eq!(q.pop(), Some(PadEvent::Removed(b)));
    }

    #[test]
    fn pads_do_not_replace_each_other() {
        let q = Queue::default();
        q.push(PadEvent::Input(PadId(1), input(1)));
        q.push(PadEvent::Input(PadId(2), input(2)));
        q.push(PadEvent::Input(PadId(1), input(3)));
        assert_eq!(q.pop(), Some(PadEvent::Input(PadId(1), input(3))));
        assert_eq!(q.pop(), Some(PadEvent::Input(PadId(2), input(2))));
        // Taken: a new input queues again.
        q.push(PadEvent::Input(PadId(1), input(4)));
        assert_eq!(q.pop(), Some(PadEvent::Input(PadId(1), input(4))));
    }

    #[test]
    fn other_events_keep_their_order() {
        let q = Queue::default();
        q.push(PadEvent::Removed(PadId(1)));
        q.push(PadEvent::Removed(PadId(2)));
        q.push(PadEvent::Removed(PadId(1)));
        assert_eq!(q.pop(), Some(PadEvent::Removed(PadId(1))));
        assert_eq!(q.pop(), Some(PadEvent::Removed(PadId(2))));
        assert_eq!(q.pop(), Some(PadEvent::Removed(PadId(1))));
    }

    #[test]
    fn closing_delivers_what_is_left_and_wakes_the_reader() {
        let q = std::sync::Arc::new(Queue::default());
        q.push(PadEvent::Removed(PadId(1)));
        q.close();
        q.push(PadEvent::Removed(PadId(2)));
        assert_eq!(q.pop(), Some(PadEvent::Removed(PadId(1))));
        assert_eq!(q.pop(), None);

        let q = std::sync::Arc::new(Queue::default());
        let waiter = {
            let q = q.clone();
            std::thread::spawn(move || q.pop())
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        q.close();
        assert_eq!(waiter.join().unwrap(), None);
    }
}

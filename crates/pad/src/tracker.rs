// SPDX-License-Identifier: Apache-2.0
//! The state of one pad, built from its reports and the passing of time. Pure, so that the rules can be tested.

use std::time::{Duration, Instant};

use crate::report::{Charge, Input, Report};
use crate::PadState;

/// A pad switched off with the PS button stays in the device list but sends nothing. After this long without a
/// report it counts as off; the next report starts a new session.
pub const OFFLINE_AFTER: Duration = Duration::from_secs(3);

/// Movement is reported at most this often, because during play it changes with nearly every report.
const ACTIVITY_EVERY: Duration = Duration::from_secs(1);

pub struct Tracker {
    state: PadState,
    last_report: Option<Instant>,
    /// The controls as of the last activity; small drifts are measured against it, not against the last report,
    /// so that a slowly wandering stick does not count as activity.
    snapshot: Option<Input>,
    /// An activity happened that has not been reported yet.
    activity_pending: bool,
    last_sent: Option<Instant>,
}

/// What a report changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// The state should be sent now.
    pub state: bool,
    /// The controls differ from the previous report.
    pub input: bool,
    /// The first report after the pad was off or new.
    pub session_start: bool,
}

impl Tracker {
    pub fn new(now: Instant) -> Tracker {
        Tracker {
            state: PadState {
                battery: None,
                charge: Charge::Discharging,
                last_activity: now,
                online: false,
                input: Input::default(),
            },
            last_report: None,
            snapshot: None,
            activity_pending: false,
            last_sent: None,
        }
    }

    pub fn state(&self) -> PadState {
        self.state
    }

    pub fn on_report(&mut self, now: Instant, report: &Report) -> Change {
        let mut change = Change::default();
        let stale = self
            .last_report
            .is_none_or(|t| now.saturating_duration_since(t) >= OFFLINE_AFTER);
        self.last_report = Some(now);
        if stale {
            // Switched on again: a new session, idle time from zero, battery unknown until a report says it.
            self.state.battery = None;
            self.state.charge = Charge::Discharging;
            self.state.last_activity = now;
            self.state.online = true;
            self.snapshot = None;
            change.state = true;
            change.session_start = true;
        }
        if let Some(status) = report.status {
            let battery = Some(status.percent());
            if battery != self.state.battery || status.charge != self.state.charge {
                self.state.battery = battery;
                self.state.charge = status.charge;
                change.state = true;
            }
        }
        if report.input != self.state.input {
            self.state.input = report.input;
            change.input = true;
        }
        match self.snapshot {
            None => self.snapshot = Some(report.input),
            Some(snapshot) if report.input.is_activity_since(&snapshot) => {
                self.snapshot = Some(report.input);
                self.state.last_activity = now;
                self.activity_pending = true;
            }
            Some(_) => {}
        }
        if self.activity_pending
            && self
                .last_sent
                .is_none_or(|t| now.saturating_duration_since(t) >= ACTIVITY_EVERY)
        {
            change.state = true;
        }
        if change.state {
            self.sent(now);
        }
        change
    }

    /// Called about once a second. Returns true when the state should be sent: the pad went quiet, or an activity
    /// held back by the rate limit is due.
    pub fn on_tick(&mut self, now: Instant) -> bool {
        let online = self
            .last_report
            .is_some_and(|t| now.saturating_duration_since(t) < OFFLINE_AFTER);
        let due = online != self.state.online
            || (self.activity_pending
                && self
                    .last_sent
                    .is_none_or(|t| now.saturating_duration_since(t) >= ACTIVITY_EVERY));
        self.state.online = online;
        if due {
            self.sent(now);
        }
        due
    }

    fn sent(&mut self, now: Instant) {
        self.activity_pending = false;
        self.last_sent = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{Buttons, Status};

    fn report(level: Option<u8>, input: Input) -> Report {
        Report {
            input,
            status: level.map(|l| Status {
                level: l,
                charge: Charge::Discharging,
            }),
            full: level.is_some(),
        }
    }

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    #[test]
    fn first_report_starts_a_session() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        assert!(!t.state().online);
        let c = t.on_report(t0 + secs(1.0), &report(Some(7), Input::default()));
        assert!(c.state && c.session_start);
        let s = t.state();
        assert!(s.online);
        assert_eq!(s.battery, Some(75));
        assert_eq!(s.last_activity, t0 + secs(1.0));
    }

    #[test]
    fn battery_change_is_sent_at_once() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.on_report(t0, &report(Some(7), Input::default()));
        assert!(
            !t.on_report(t0 + secs(0.004), &report(Some(7), Input::default()))
                .state
        );
        assert!(
            t.on_report(t0 + secs(0.008), &report(Some(6), Input::default()))
                .state
        );
        assert_eq!(t.state().battery, Some(65));
    }

    #[test]
    fn short_bluetooth_reports_keep_the_battery() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.on_report(t0, &report(Some(3), Input::default()));
        t.on_report(t0 + secs(0.1), &report(None, Input::default()));
        assert_eq!(t.state().battery, Some(35));
    }

    #[test]
    fn goes_offline_after_three_quiet_seconds_and_back_with_a_new_session() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.on_report(t0, &report(Some(3), Input::default()));
        assert!(!t.on_tick(t0 + secs(2.9)));
        assert!(t.state().online);
        assert!(t.on_tick(t0 + secs(3.0)));
        assert!(!t.state().online);
        assert!(!t.on_tick(t0 + secs(4.0)), "sent once");

        let back = t0 + secs(60.0);
        let c = t.on_report(back, &report(None, Input::default()));
        assert!(c.session_start);
        let s = t.state();
        assert!(s.online);
        assert_eq!(s.battery, None, "unknown until a full report");
        assert_eq!(s.last_activity, back, "idle time starts again");
    }

    #[test]
    fn drift_is_not_activity_but_movement_is() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.on_report(t0, &report(Some(5), Input::default()));
        // Drift in small steps never adds up to activity, because it is measured from the snapshot.
        for i in 1..=12u8 {
            let input = Input {
                lx: 128 + i,
                ..Input::default()
            };
            t.on_report(t0 + secs(f64::from(i)), &report(Some(5), input));
        }
        assert_eq!(t.state().last_activity, t0);

        let input = Input {
            buttons: Buttons::CROSS,
            ..Input::default()
        };
        let c = t.on_report(t0 + secs(20.0), &report(Some(5), input));
        assert!(c.input && c.state);
        assert_eq!(t.state().last_activity, t0 + secs(20.0));
    }

    #[test]
    fn activity_is_sent_at_most_once_a_second() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.on_report(t0, &report(Some(5), Input::default()));
        let mut sent = 0;
        // 2 seconds of a stick swinging back and forth at 250 reports a second.
        for i in 1..=500u32 {
            let input = Input {
                lx: if i % 2 == 0 { 0 } else { 255 },
                ..Input::default()
            };
            let now = t0 + Duration::from_millis(u64::from(i) * 4);
            if t.on_report(now, &report(Some(5), input)).state {
                sent += 1;
            }
        }
        assert_eq!(sent, 2, "at 1 s and 2 s");
        assert_eq!(t.state().last_activity, t0 + Duration::from_millis(2000));
    }

    #[test]
    fn held_back_activity_is_sent_by_the_tick() {
        let t0 = Instant::now();
        let mut t = Tracker::new(t0);
        t.on_report(t0, &report(Some(5), Input::default()));
        let input = Input {
            buttons: Buttons::CIRCLE,
            ..Input::default()
        };
        assert!(
            !t.on_report(t0 + secs(0.5), &report(Some(5), input)).state,
            "too soon after the last one"
        );
        assert!(!t.on_tick(t0 + secs(0.9)));
        assert!(t.on_tick(t0 + secs(1.0)));
        assert!(!t.on_tick(t0 + secs(2.0)), "nothing new");
    }
}

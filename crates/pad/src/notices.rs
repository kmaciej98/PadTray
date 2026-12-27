// SPDX-License-Identifier: Apache-2.0
//! When to tell the user about the battery: low battery, charging started, fully charged.
//!
//! The pad's reading moves in steps of 10 % and jumps up and down between neighbouring steps, and the charging state
//! flickers when a cable is plugged in. So there are only two warning levels, each shown once per session (until the
//! pad is switched off or charges for a while), and a charging state must hold for two seconds before it is shown.

use std::time::{Duration, Instant};

use crate::report::Charge;
use crate::PadState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// 25 % or less.
    Low {
        percent: u8,
    },
    /// The pad's lowest step, 5 %.
    Critical {
        percent: u8,
    },
    /// Charging started.
    Charging {
        percent: Option<u8>,
    },
    Charged,
}

impl Notice {
    /// Warnings come with the system's alert sound, the others with its information sound.
    pub fn is_warning(&self) -> bool {
        matches!(self, Notice::Low { .. } | Notice::Critical { .. })
    }
}

const LOW_PERCENT: u8 = 25;
const CRITICAL_PERCENT: u8 = 5;
/// Seconds a charging state must last before it is announced or shown in the icon.
const CHARGE_CONFIRM_TICKS: u32 = 2;
/// Seconds of charging after which low battery may be warned about again.
const CHARGE_RESETS_WARNINGS_TICKS: u32 = 30;
/// Seconds without charging after which charging may be announced again.
const UNPLUGGED_TICKS: u32 = 5;

const NOT_WARNED: u8 = 99;
const STAGE_CRITICAL: u8 = 0;
const STAGE_LOW: u8 = 1;

/// The notice state of one pad. Call [`Notices::tick`] once a second with the pad's state.
#[derive(Clone, Debug)]
pub struct Notices {
    online: bool,
    warned_stage: u8,
    charge_ticks: u32,
    not_charging_ticks: u32,
    /// 0 nothing, 1 "charging" shown, 2 "charged" shown.
    announced: u8,
}

impl Default for Notices {
    fn default() -> Notices {
        Notices {
            online: false,
            warned_stage: NOT_WARNED,
            charge_ticks: 0,
            not_charging_ticks: 0,
            announced: 0,
        }
    }
}

impl Notices {
    pub fn new() -> Notices {
        Notices::default()
    }

    /// Whether the icon and the status should say "charging": the state has held for two seconds.
    pub fn charging_confirmed(&self) -> bool {
        self.charge_ticks >= CHARGE_CONFIRM_TICKS
    }

    pub fn tick(&mut self, state: &PadState) -> Option<Notice> {
        if state.online != self.online {
            self.online = state.online;
            self.charge_ticks = 0;
            self.announced = 0;
            if state.online {
                self.warned_stage = NOT_WARNED;
            }
        }
        if !state.online {
            return None;
        }

        let charging = state.charge != Charge::Discharging;
        if charging {
            self.charge_ticks += 1;
            self.not_charging_ticks = 0;
        } else {
            self.charge_ticks = 0;
            self.not_charging_ticks += 1;
        }
        if self.charge_ticks >= CHARGE_RESETS_WARNINGS_TICKS {
            self.warned_stage = NOT_WARNED;
        }
        if self.not_charging_ticks >= UNPLUGGED_TICKS {
            self.announced = 0;
        }

        if self.charging_confirmed() {
            let shown = if state.charge == Charge::Full { 2 } else { 1 };
            if shown > self.announced {
                self.announced = shown;
                return Some(if shown == 2 {
                    Notice::Charged
                } else {
                    Notice::Charging {
                        percent: state.battery,
                    }
                });
            }
        }

        match state.battery {
            Some(percent) if !charging => {
                let stage = if percent <= CRITICAL_PERCENT {
                    STAGE_CRITICAL
                } else if percent <= LOW_PERCENT {
                    STAGE_LOW
                } else {
                    NOT_WARNED
                };
                if stage < self.warned_stage {
                    self.warned_stage = stage;
                    return Some(if stage == STAGE_CRITICAL {
                        Notice::Critical { percent }
                    } else {
                        Notice::Low { percent }
                    });
                }
                None
            }
            _ => None,
        }
    }
}

/// A pad connected by cable and Bluetooth at the same time appears twice and would announce charging twice.
/// The same kind of charging notice is therefore shown at most once a minute across all pads.
#[derive(Clone, Debug, Default)]
pub struct Dedupe {
    last: Option<(bool, Instant)>,
}

const DEDUPE_FOR: Duration = Duration::from_secs(60);

impl Dedupe {
    /// Whether to show this notice. Warnings are always shown.
    pub fn allow(&mut self, notice: &Notice, now: Instant) -> bool {
        let kind = match notice {
            Notice::Charging { .. } => false,
            Notice::Charged => true,
            Notice::Low { .. } | Notice::Critical { .. } => return true,
        };
        if let Some((last_kind, at)) = self.last {
            if last_kind == kind && now.saturating_duration_since(at) < DEDUPE_FOR {
                return false;
            }
        }
        self.last = Some((kind, now));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;

    fn state(online: bool, battery: Option<u8>, charge: Charge) -> PadState {
        PadState {
            battery,
            charge,
            last_activity: Instant::now(),
            online,
            input: Input::default(),
        }
    }

    fn run(n: &mut Notices, s: &PadState, seconds: u32) -> Vec<Notice> {
        (0..seconds).filter_map(|_| n.tick(s)).collect()
    }

    #[test]
    fn low_then_critical_once_each() {
        let mut n = Notices::new();
        assert_eq!(
            run(&mut n, &state(true, Some(35), Charge::Discharging), 10),
            []
        );
        assert_eq!(
            run(&mut n, &state(true, Some(25), Charge::Discharging), 10),
            [Notice::Low { percent: 25 }]
        );
        // The reading jumps back up and down again: no second warning.
        assert_eq!(
            run(&mut n, &state(true, Some(35), Charge::Discharging), 3),
            []
        );
        assert_eq!(
            run(&mut n, &state(true, Some(15), Charge::Discharging), 3),
            []
        );
        assert_eq!(
            run(&mut n, &state(true, Some(5), Charge::Discharging), 3),
            [Notice::Critical { percent: 5 }]
        );
        assert_eq!(
            run(&mut n, &state(true, Some(5), Charge::Discharging), 3),
            []
        );
    }

    #[test]
    fn a_pad_already_critical_gets_only_the_critical_warning() {
        let mut n = Notices::new();
        assert_eq!(
            run(&mut n, &state(true, Some(5), Charge::Discharging), 5),
            [Notice::Critical { percent: 5 }]
        );
    }

    #[test]
    fn switching_off_and_on_warns_again() {
        let mut n = Notices::new();
        assert_eq!(
            run(&mut n, &state(true, Some(15), Charge::Discharging), 2).len(),
            1
        );
        assert_eq!(
            run(&mut n, &state(false, Some(15), Charge::Discharging), 2),
            []
        );
        assert_eq!(
            run(&mut n, &state(true, Some(15), Charge::Discharging), 2),
            [Notice::Low { percent: 15 }]
        );
    }

    #[test]
    fn unknown_battery_warns_nothing() {
        let mut n = Notices::new();
        assert_eq!(run(&mut n, &state(true, None, Charge::Discharging), 10), []);
    }

    #[test]
    fn charging_must_hold_two_seconds() {
        let mut n = Notices::new();
        let on_battery = state(true, Some(45), Charge::Discharging);
        let charging = state(true, Some(45), Charge::Charging);
        run(&mut n, &on_battery, 3);
        // A one-second flicker is ignored.
        assert_eq!(n.tick(&charging), None);
        assert_eq!(n.tick(&on_battery), None);
        assert_eq!(n.tick(&charging), None);
        assert!(!n.charging_confirmed());
        assert_eq!(
            n.tick(&charging),
            Some(Notice::Charging { percent: Some(45) })
        );
        assert!(n.charging_confirmed());
        assert_eq!(run(&mut n, &charging, 10), []);
        assert_eq!(
            run(&mut n, &state(true, Some(100), Charge::Full), 3),
            [Notice::Charged]
        );
    }

    #[test]
    fn unplugged_for_five_seconds_announces_again() {
        let mut n = Notices::new();
        let charging = state(true, Some(45), Charge::Charging);
        let on_battery = state(true, Some(45), Charge::Discharging);
        assert_eq!(run(&mut n, &charging, 3).len(), 1);
        run(&mut n, &on_battery, 4);
        assert_eq!(run(&mut n, &charging, 3), [], "unplugged only 4 s");
        run(&mut n, &on_battery, 5);
        assert_eq!(run(&mut n, &charging, 3).len(), 1);
    }

    #[test]
    fn charging_for_a_while_allows_warnings_again() {
        let mut n = Notices::new();
        assert_eq!(
            run(&mut n, &state(true, Some(15), Charge::Discharging), 1).len(),
            1
        );
        run(&mut n, &state(true, Some(15), Charge::Charging), 30);
        assert_eq!(
            run(&mut n, &state(true, Some(15), Charge::Discharging), 1),
            [Notice::Low { percent: 15 }]
        );
    }

    #[test]
    fn short_charging_does_not_allow_warnings_again() {
        let mut n = Notices::new();
        assert_eq!(
            run(&mut n, &state(true, Some(15), Charge::Discharging), 1).len(),
            1
        );
        run(&mut n, &state(true, Some(15), Charge::Charging), 29);
        assert_eq!(
            run(&mut n, &state(true, Some(15), Charge::Discharging), 1),
            []
        );
    }

    #[test]
    fn dedupe_charging_notices_for_a_minute() {
        let t0 = Instant::now();
        let mut d = Dedupe::default();
        let charging = Notice::Charging { percent: Some(50) };
        assert!(d.allow(&charging, t0));
        assert!(!d.allow(&charging, t0 + Duration::from_secs(59)));
        assert!(d.allow(&Notice::Charged, t0 + Duration::from_secs(59)));
        assert!(d.allow(&Notice::Low { percent: 25 }, t0));
        assert!(d.allow(&Notice::Low { percent: 25 }, t0));
        assert!(d.allow(&charging, t0 + Duration::from_secs(120)));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Input reports of the DualSense.
//!
//! Over USB the pad sends report 0x01 of 64 bytes. Over Bluetooth it starts with a short report 0x01 that has the
//! sticks, triggers and buttons but no battery, and switches to the full report 0x31 of 78 bytes once the host has
//! read feature report 0x05. The full Bluetooth report carries the same fields as the USB one, one byte later.
//!
//! Layout of the common part (offsets from the first byte after the report id on USB, after id and sequence byte
//! on Bluetooth): 0 left X, 1 left Y, 2 right X, 3 right Y, 4 L2, 5 R2, 6 counter, 7 d-pad hat in the low nibble
//! and the face buttons in the high one, 8 shoulder and stick buttons, 9 PS, touchpad, mute and the Edge's extra
//! buttons, 52 battery level (low nibble, 0 to 10) and charging state (high nibble).

use crate::Transport;

/// The pad's buttons as a set of bits. The d-pad is decoded from the pad's hat value into four directions.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Buttons(pub u32);

impl Buttons {
    pub const UP: Buttons = Buttons(1 << 0);
    pub const DOWN: Buttons = Buttons(1 << 1);
    pub const LEFT: Buttons = Buttons(1 << 2);
    pub const RIGHT: Buttons = Buttons(1 << 3);
    pub const SQUARE: Buttons = Buttons(1 << 4);
    pub const CROSS: Buttons = Buttons(1 << 5);
    pub const CIRCLE: Buttons = Buttons(1 << 6);
    pub const TRIANGLE: Buttons = Buttons(1 << 7);
    pub const L1: Buttons = Buttons(1 << 8);
    pub const R1: Buttons = Buttons(1 << 9);
    /// L2 pressed past the point where the pad reports it as a button.
    pub const L2: Buttons = Buttons(1 << 10);
    pub const R2: Buttons = Buttons(1 << 11);
    pub const CREATE: Buttons = Buttons(1 << 12);
    pub const OPTIONS: Buttons = Buttons(1 << 13);
    pub const L3: Buttons = Buttons(1 << 14);
    pub const R3: Buttons = Buttons(1 << 15);
    pub const PS: Buttons = Buttons(1 << 16);
    pub const TOUCHPAD: Buttons = Buttons(1 << 17);
    pub const MUTE: Buttons = Buttons(1 << 18);
    /// DualSense Edge only: the function button under the left stick.
    pub const LEFT_FN: Buttons = Buttons(1 << 20);
    pub const RIGHT_FN: Buttons = Buttons(1 << 21);
    /// DualSense Edge only: the back button on the left grip.
    pub const LEFT_PADDLE: Buttons = Buttons(1 << 22);
    pub const RIGHT_PADDLE: Buttons = Buttons(1 << 23);

    pub fn contains(self, other: Buttons) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Buttons {
    type Output = Buttons;
    fn bitor(self, other: Buttons) -> Buttons {
        Buttons(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for Buttons {
    fn bitor_assign(&mut self, other: Buttons) {
        self.0 |= other.0;
    }
}

impl std::fmt::Debug for Buttons {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const NAMES: [(&str, Buttons); 23] = [
            ("Up", Buttons::UP),
            ("Down", Buttons::DOWN),
            ("Left", Buttons::LEFT),
            ("Right", Buttons::RIGHT),
            ("Square", Buttons::SQUARE),
            ("Cross", Buttons::CROSS),
            ("Circle", Buttons::CIRCLE),
            ("Triangle", Buttons::TRIANGLE),
            ("L1", Buttons::L1),
            ("R1", Buttons::R1),
            ("L2", Buttons::L2),
            ("R2", Buttons::R2),
            ("Create", Buttons::CREATE),
            ("Options", Buttons::OPTIONS),
            ("L3", Buttons::L3),
            ("R3", Buttons::R3),
            ("PS", Buttons::PS),
            ("Touchpad", Buttons::TOUCHPAD),
            ("Mute", Buttons::MUTE),
            ("LeftFn", Buttons::LEFT_FN),
            ("RightFn", Buttons::RIGHT_FN),
            ("LeftPaddle", Buttons::LEFT_PADDLE),
            ("RightPaddle", Buttons::RIGHT_PADDLE),
        ];
        let names: Vec<&str> = NAMES
            .iter()
            .filter(|(_, b)| self.contains(*b))
            .map(|(n, _)| *n)
            .collect();
        write!(f, "[{}]", names.join(" "))
    }
}

/// The controls of the pad. Sticks go from 0 to 255 with 128 in the middle, up and left are 0. Triggers go from 0
/// (released) to 255.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Input {
    pub lx: u8,
    pub ly: u8,
    pub rx: u8,
    pub ry: u8,
    pub l2: u8,
    pub r2: u8,
    pub buttons: Buttons,
}

impl Default for Input {
    /// Sticks centred, nothing pressed.
    fn default() -> Input {
        Input {
            lx: 128,
            ly: 128,
            rx: 128,
            ry: 128,
            l2: 0,
            r2: 0,
            buttons: Buttons(0),
        }
    }
}

/// How far a stick or trigger must move, in steps of 255, before it counts as the user doing something. Resting
/// sticks wander by a few steps, so anything finer would keep an untouched pad awake forever.
pub const ACTIVITY_THRESHOLD: u8 = 12;

impl Input {
    /// Whether the user has done something since `before`: any button changed, or a stick or trigger moved by more
    /// than [`ACTIVITY_THRESHOLD`].
    pub fn is_activity_since(&self, before: &Input) -> bool {
        let axes = [
            (self.lx, before.lx),
            (self.ly, before.ly),
            (self.rx, before.rx),
            (self.ry, before.ry),
            (self.l2, before.l2),
            (self.r2, before.r2),
        ];
        self.buttons != before.buttons
            || axes
                .iter()
                .any(|&(a, b)| a.abs_diff(b) > ACTIVITY_THRESHOLD)
    }
}

/// Charging state as the pad reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Charge {
    /// On battery. Also what the pad's error states (too hot, too cold, charging fault) count as, because the pad is
    /// not charging then either.
    #[default]
    Discharging,
    Charging,
    Full,
}

/// Battery information of one report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// 0 to 10, as sent by the pad.
    pub level: u8,
    pub charge: Charge,
}

impl Status {
    pub fn from_byte(byte: u8) -> Status {
        let charge = match byte >> 4 {
            1 => Charge::Charging,
            2 => Charge::Full,
            _ => Charge::Discharging,
        };
        Status {
            level: byte & 0x0F,
            charge,
        }
    }

    /// The level in percent. The pad has 11 steps; the middle of each step is shown, so that a pad that says 0 is not
    /// shown as empty while it still runs: 0 is 5 %, 9 is 95 %, 10 is 100 %.
    pub fn percent(&self) -> u8 {
        (self.level.min(10) * 10 + 5).min(100)
    }
}

/// One parsed input report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub input: Input,
    /// Present in USB reports and full Bluetooth reports.
    pub status: Option<Status>,
    /// False for the short Bluetooth report, which tells the reader to ask for full reports again.
    pub full: bool,
}

/// Report ids.
pub const REPORT_USB: u8 = 0x01;
pub const REPORT_BT_SHORT: u8 = 0x01;
pub const REPORT_BT_FULL: u8 = 0x31;

/// Smallest lengths that hold everything that is read. Windows hands over the whole report as long as the device
/// declares it, so real reports are longer: 64 bytes over USB, 78 over Bluetooth.
const USB_MIN_LEN: usize = 54;
const BT_FULL_MIN_LEN: usize = 56;
const BT_SHORT_MIN_LEN: usize = 10;

/// Parses an input report as read from the pad, report id first. Returns None for reports that carry no controls
/// (other report ids) and for reports that are too short.
pub fn parse(data: &[u8], transport: Transport) -> Option<Report> {
    let id = *data.first()?;
    match (transport, id) {
        (Transport::Usb, REPORT_USB) if data.len() >= USB_MIN_LEN => Some(parse_full(&data[1..])),
        (Transport::Bluetooth, REPORT_BT_FULL) if data.len() >= BT_FULL_MIN_LEN => {
            Some(parse_full(&data[2..]))
        }
        (Transport::Bluetooth, REPORT_BT_SHORT) if data.len() >= BT_SHORT_MIN_LEN => {
            Some(parse_short(data))
        }
        _ => None,
    }
}

fn parse_full(d: &[u8]) -> Report {
    let input = Input {
        lx: d[0],
        ly: d[1],
        rx: d[2],
        ry: d[3],
        l2: d[4],
        r2: d[5],
        buttons: buttons(d[7], d[8], d[9]),
    };
    Report {
        input,
        status: Some(Status::from_byte(d[52])),
        full: true,
    }
}

/// The short Bluetooth report: 1-4 sticks, 5-7 buttons, 8-9 triggers. The upper six bits of byte 7 are a counter.
fn parse_short(d: &[u8]) -> Report {
    let input = Input {
        lx: d[1],
        ly: d[2],
        rx: d[3],
        ry: d[4],
        l2: d[8],
        r2: d[9],
        buttons: buttons(d[5], d[6], d[7] & 0x03),
    };
    Report {
        input,
        status: None,
        full: false,
    }
}

fn buttons(b0: u8, b1: u8, b2: u8) -> Buttons {
    let dpad = match b0 & 0x0F {
        0 => Buttons::UP,
        1 => Buttons::UP | Buttons::RIGHT,
        2 => Buttons::RIGHT,
        3 => Buttons::DOWN | Buttons::RIGHT,
        4 => Buttons::DOWN,
        5 => Buttons::DOWN | Buttons::LEFT,
        6 => Buttons::LEFT,
        7 => Buttons::UP | Buttons::LEFT,
        // 8 means released; anything else is not sent by the pad and counts as released too.
        _ => Buttons(0),
    };
    // Face buttons sit in the high nibble of b0 and land on bits 4-7; b1 lands on 8-15; of b2 bit 3 is unused.
    dpad | Buttons(u32::from(b0 & 0xF0))
        | Buttons(u32::from(b1) << 8)
        | Buttons(u32::from(b2 & 0xF7) << 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A USB report as the pad sends it: id 0x01, then the common part, padded to 64 bytes.
    fn usb(common: &[(usize, u8)]) -> Vec<u8> {
        let mut r = vec![0u8; 64];
        r[0] = 0x01;
        r[1..5].copy_from_slice(&[128, 128, 128, 128]);
        r[8] = 0x08; // hat released
        for &(i, v) in common {
            r[1 + i] = v;
        }
        r
    }

    /// A full Bluetooth report: id 0x31, sequence byte, the common part, padded to 78 bytes.
    fn bt_full(common: &[(usize, u8)]) -> Vec<u8> {
        let mut r = vec![0u8; 78];
        r[0] = 0x31;
        r[1] = 0x10;
        r[2..6].copy_from_slice(&[128, 128, 128, 128]);
        r[9] = 0x08;
        for &(i, v) in common {
            r[2 + i] = v;
        }
        r
    }

    #[test]
    fn usb_report_at_rest() {
        let r = parse(&usb(&[(52, 0x05)]), Transport::Usb).unwrap();
        assert_eq!(r.input, Input::default());
        assert_eq!(
            r.status,
            Some(Status {
                level: 5,
                charge: Charge::Discharging
            })
        );
        assert!(r.full);
    }

    #[test]
    fn usb_report_controls() {
        let data = usb(&[
            (0, 0),
            (1, 255),
            (2, 10),
            (3, 200),
            (4, 77),
            (5, 255),
            (7, 0x20 | 0x02), // cross, hat right
            (8, 0x01 | 0x20), // L1, options
            (9, 0x01 | 0x04), // PS, mute
            (52, 0x18),
        ]);
        let r = parse(&data, Transport::Usb).unwrap();
        assert_eq!(
            (r.input.lx, r.input.ly, r.input.rx, r.input.ry),
            (0, 255, 10, 200)
        );
        assert_eq!((r.input.l2, r.input.r2), (77, 255));
        assert_eq!(
            r.input.buttons,
            Buttons::CROSS
                | Buttons::RIGHT
                | Buttons::L1
                | Buttons::OPTIONS
                | Buttons::PS
                | Buttons::MUTE
        );
        assert_eq!(
            r.status,
            Some(Status {
                level: 8,
                charge: Charge::Charging
            })
        );
    }

    #[test]
    fn bluetooth_full_report_is_one_byte_later() {
        let data = bt_full(&[
            (0, 1),
            (5, 2),
            (7, 0x80 | 0x07),
            (8, 0xC0),
            (9, 0x02),
            (52, 0x2A),
        ]);
        let r = parse(&data, Transport::Bluetooth).unwrap();
        assert_eq!((r.input.lx, r.input.r2), (1, 2));
        assert_eq!(
            r.input.buttons,
            Buttons::TRIANGLE
                | Buttons::UP
                | Buttons::LEFT
                | Buttons::L3
                | Buttons::R3
                | Buttons::TOUCHPAD
        );
        assert_eq!(
            r.status,
            Some(Status {
                level: 10,
                charge: Charge::Full
            })
        );
        assert_eq!(r.status.unwrap().percent(), 100);
    }

    #[test]
    fn bluetooth_short_report_has_no_battery_and_masks_the_counter() {
        let mut data = vec![0u8; 78];
        data[..10].copy_from_slice(&[0x01, 1, 2, 3, 4, 0x14, 0x02, 0xFD, 9, 10]);
        let r = parse(&data, Transport::Bluetooth).unwrap();
        assert!(!r.full);
        assert_eq!(r.status, None);
        assert_eq!(
            (r.input.lx, r.input.ly, r.input.rx, r.input.ry, r.input.l2, r.input.r2),
            (1, 2, 3, 4, 9, 10)
        );
        // 0x14: square + hat 4 (down); 0x02: R1; 0xFD & 0x03: PS
        assert_eq!(
            r.input.buttons,
            Buttons::SQUARE | Buttons::DOWN | Buttons::R1 | Buttons::PS
        );
    }

    #[test]
    fn usb_report_id_on_bluetooth_is_the_short_report() {
        let r = parse(&usb(&[(52, 0x05)]), Transport::Bluetooth).unwrap();
        assert!(!r.full);
    }

    #[test]
    fn edge_buttons() {
        let r = parse(&usb(&[(9, 0xF0)]), Transport::Usb).unwrap();
        assert_eq!(
            r.input.buttons,
            Buttons::LEFT_FN | Buttons::RIGHT_FN | Buttons::LEFT_PADDLE | Buttons::RIGHT_PADDLE
        );
    }

    #[test]
    fn every_hat_value() {
        let expected = [
            Buttons::UP,
            Buttons::UP | Buttons::RIGHT,
            Buttons::RIGHT,
            Buttons::DOWN | Buttons::RIGHT,
            Buttons::DOWN,
            Buttons::DOWN | Buttons::LEFT,
            Buttons::LEFT,
            Buttons::UP | Buttons::LEFT,
        ];
        for hat in 0..16u8 {
            let r = parse(&usb(&[(7, hat)]), Transport::Usb).unwrap();
            assert_eq!(
                r.input.buttons,
                expected.get(hat as usize).copied().unwrap_or_default(),
                "hat {hat}"
            );
        }
    }

    #[test]
    fn other_reports_and_short_data_are_ignored() {
        assert_eq!(parse(&[], Transport::Usb), None);
        assert_eq!(parse(&[0x01; 53], Transport::Usb), None);
        assert_eq!(parse(&[0x31; 55], Transport::Bluetooth), None);
        assert_eq!(parse(&[0x01; 9], Transport::Bluetooth), None);
        assert_eq!(parse(&[0x31; 78], Transport::Usb), None);
        assert_eq!(parse(&[0x05; 78], Transport::Bluetooth), None);
        // Whatever the bytes, parsing never panics.
        for len in 0..80 {
            for id in [0x01, 0x31, 0xFF] {
                let mut d = vec![0xFF; len];
                if let Some(first) = d.first_mut() {
                    *first = id;
                }
                parse(&d, Transport::Usb);
                parse(&d, Transport::Bluetooth);
            }
        }
    }

    #[test]
    fn battery_percent_and_charge() {
        assert_eq!(Status::from_byte(0x00).percent(), 5);
        assert_eq!(Status::from_byte(0x02).percent(), 25);
        assert_eq!(Status::from_byte(0x09).percent(), 95);
        assert_eq!(Status::from_byte(0x0A).percent(), 100);
        assert_eq!(Status::from_byte(0x0F).percent(), 100);
        assert_eq!(Status::from_byte(0x15).charge, Charge::Charging);
        assert_eq!(Status::from_byte(0x2A).charge, Charge::Full);
        // 0xA and 0xB are temperature or voltage errors, 0xF a charging error: not charging.
        assert_eq!(Status::from_byte(0xA5).charge, Charge::Discharging);
        assert_eq!(Status::from_byte(0xF5).charge, Charge::Discharging);
    }

    #[test]
    fn activity() {
        let rest = Input::default();
        let mut i = rest;
        i.lx = 128 + 12;
        assert!(!i.is_activity_since(&rest), "a small drift is not activity");
        i.lx = 128 + 13;
        assert!(i.is_activity_since(&rest));
        let mut i = rest;
        i.r2 = 13;
        assert!(i.is_activity_since(&rest));
        let mut i = rest;
        i.buttons = Buttons::CROSS;
        assert!(i.is_activity_since(&rest));
    }
}

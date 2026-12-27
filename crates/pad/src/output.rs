// SPDX-License-Identifier: Apache-2.0
//! Output reports to the DualSense: rumble and the player lights.
//!
//! Both transports carry the same 47-byte block. Over USB it follows report id 0x02 (48 bytes in all). Over
//! Bluetooth it follows report id 0x31, a sequence byte and a tag byte, and the report ends with a CRC-32 (78 bytes in
//! all). The pad only applies the fields whose "valid" bits are set, so a rumble report leaves the light bar alone.
//!
//! Layout of the block: 0 and 1 valid flags, 2 right (small, fast) motor, 3 left (big, slow) motor, 4-7 audio,
//! 8 mute light, 9 power saving, 10-31 trigger effects, 32-37 unused, 38 more valid flags, 39-40 unused,
//! 41 light setup, 42 brightness, 43 player lights, 44-46 light bar colour.

use crate::crc::crc32;

pub const USB_REPORT_ID: u8 = 0x02;
pub const USB_REPORT_LEN: usize = 48;
pub const BT_REPORT_ID: u8 = 0x31;
pub const BT_REPORT_LEN: usize = 78;

/// The CRC of a Bluetooth output report starts with the Bluetooth HID header byte the report travels with
/// (0xA2: a DATA transaction carrying an output report), although that byte is not part of what is written.
const BT_CRC_SEED: u8 = 0xA2;
/// Bluetooth reports have a tag byte after the sequence byte; this value marks an ordinary output report.
const BT_TAG: u8 = 0x10;

const COMMON_LEN: usize = 47;

// Valid flags in byte 0.
/// Use the two rumble motor values (rumble emulated with the haptic actuators).
const FLAG0_COMPATIBLE_VIBRATION: u8 = 0x01;
/// Drive the actuators from the motor values rather than from audio.
const FLAG0_HAPTICS_SELECT: u8 = 0x02;
// Valid flags in byte 1.
const FLAG1_PLAYER_LIGHTS: u8 = 0x10;
// Valid flags in byte 38.
/// The newer rumble emulation of firmware 2.24 and later, which feels closer to the older PlayStation pads. It
/// replaces FLAG0_COMPATIBLE_VIBRATION on firmware that has it.
const FLAG2_COMPATIBLE_VIBRATION_V2: u8 = 0x04;

/// Something to tell the pad. Fields left at None stay as they are on the pad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub rumble: Option<Rumble>,
    /// Bits 0 to 4 are the five lights from left to right; see [`player_lights`].
    pub player_lights: Option<u8>,
}

/// Strength of the two motors of a classic rumble pad, 0 to 255.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rumble {
    /// The big motor, slow and strong, in the left grip.
    pub big: u8,
    /// The small motor, fast and light, in the right grip.
    pub small: u8,
}

/// The lights the PlayStation 5 shows for players 1 to 4: one in the middle, then two, three and four lights spread
/// symmetrically. 0 turns them off, 5 and more light all five.
pub fn player_lights(player: u8) -> u8 {
    match player {
        0 => 0,
        1 => 0b00100,
        2 => 0b01010,
        3 => 0b10101,
        4 => 0b11011,
        _ => 0b11111,
    }
}

fn common(out: &Output, vibration_v2: bool) -> [u8; COMMON_LEN] {
    let mut c = [0u8; COMMON_LEN];
    if let Some(r) = out.rumble {
        c[0] |= FLAG0_HAPTICS_SELECT;
        if vibration_v2 {
            c[38] |= FLAG2_COMPATIBLE_VIBRATION_V2;
        } else {
            c[0] |= FLAG0_COMPATIBLE_VIBRATION;
        }
        c[2] = r.small;
        c[3] = r.big;
    }
    if let Some(lights) = out.player_lights {
        c[1] |= FLAG1_PLAYER_LIGHTS;
        c[43] = lights & 0x1F;
    }
    c
}

/// The USB output report, report id first.
pub fn usb_report(out: &Output, vibration_v2: bool) -> [u8; USB_REPORT_LEN] {
    let mut r = [0u8; USB_REPORT_LEN];
    r[0] = USB_REPORT_ID;
    r[1..].copy_from_slice(&common(out, vibration_v2));
    r
}

/// The Bluetooth output report, report id first, with its CRC. `seq` counts the reports sent (only the low 4 bits
/// are used); the pad does not insist on it, but sends its own reports the same way.
pub fn bluetooth_report(out: &Output, vibration_v2: bool, seq: u8) -> [u8; BT_REPORT_LEN] {
    let mut r = [0u8; BT_REPORT_LEN];
    r[0] = BT_REPORT_ID;
    r[1] = (seq & 0x0F) << 4;
    r[2] = BT_TAG;
    r[3..3 + COMMON_LEN].copy_from_slice(&common(out, vibration_v2));
    let crc = crc32(&[&[BT_CRC_SEED], &r[..BT_REPORT_LEN - 4]]);
    r[BT_REPORT_LEN - 4..].copy_from_slice(&crc.to_le_bytes());
    r
}

/// Feature report 0x20 holds the firmware's versions. Bytes 44 and 45 are the "update version", little-endian.
pub const FEATURE_FIRMWARE: u8 = 0x20;

/// The update version from feature report 0x20 (report id first).
pub fn firmware_update_version(firmware_report: &[u8]) -> Option<u16> {
    match firmware_report.get(44..46) {
        Some(&[lo, hi]) if firmware_report[0] == FEATURE_FIRMWARE => {
            Some(u16::from_le_bytes([lo, hi]))
        }
        _ => None,
    }
}

/// The first DualSense update version with the newer rumble emulation, as far as public sources say. Not confirmed
/// on a pad (another value seen is 0x0215), hence [`RumbleMode`] to override it.
pub const IMPROVED_RUMBLE_FROM: u16 = 0x0224;

/// Which rumble emulation to ask the pad for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RumbleMode {
    /// Decide from the model and the firmware: the DualSense Edge always (it shipped long after the newer emulation),
    /// a DualSense from [`IMPROVED_RUMBLE_FROM`] on.
    #[default]
    Auto,
    /// The original emulation, valid flag 0x01 in byte 0.
    Classic,
    /// The newer emulation, valid flag 0x04 in byte 38.
    Improved,
}

/// Whether to use the newer rumble emulation.
pub fn improved_rumble(mode: RumbleMode, model: crate::Model, firmware: Option<u16>) -> bool {
    match mode {
        RumbleMode::Classic => false,
        RumbleMode::Improved => true,
        RumbleMode::Auto => match model {
            crate::Model::DualSenseEdge => true,
            crate::Model::DualSense => firmware.is_some_and(|v| v >= IMPROVED_RUMBLE_FROM),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUMBLE: Output = Output {
        rumble: Some(Rumble {
            big: 0xC0,
            small: 0x40,
        }),
        player_lights: None,
    };

    #[test]
    fn usb_rumble() {
        let r = usb_report(&RUMBLE, false);
        assert_eq!(r.len(), 48);
        assert_eq!(&r[..5], &[0x02, 0x03, 0x00, 0x40, 0xC0]);
        assert!(r[5..].iter().all(|&b| b == 0), "nothing else is touched");
    }

    #[test]
    fn usb_rumble_v2() {
        let r = usb_report(&RUMBLE, true);
        assert_eq!(&r[..5], &[0x02, 0x02, 0x00, 0x40, 0xC0]);
        assert_eq!(r[1 + 38], 0x04);
    }

    #[test]
    fn usb_player_lights() {
        let r = usb_report(
            &Output {
                rumble: None,
                player_lights: Some(player_lights(2)),
            },
            false,
        );
        assert_eq!(r[1], 0x00);
        assert_eq!(r[2], 0x10);
        assert_eq!(r[1 + 43], 0b01010);
        let all = usb_report(
            &Output {
                rumble: None,
                player_lights: Some(0xFF),
            },
            false,
        );
        assert_eq!(all[1 + 43], 0x1F, "only the five light bits are sent");
    }

    #[test]
    fn player_light_patterns() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 9].map(player_lights),
            [0x00, 0x04, 0x0A, 0x15, 0x1B, 0x1F, 0x1F]
        );
    }

    #[test]
    fn bluetooth_layout_and_crc() {
        let r = bluetooth_report(&RUMBLE, false, 0x13);
        assert_eq!(r.len(), 78);
        assert_eq!(&r[..7], &[0x31, 0x30, 0x10, 0x03, 0x00, 0x40, 0xC0]);
        assert!(r[7..74].iter().all(|&b| b == 0));
        // Test vector: the CRC of this report, computed independently with Python's zlib.crc32 over
        // b"\xa2" + report[:74]. Stored little-endian in the last four bytes.
        assert_eq!(&r[74..], &0x836C_1725u32.to_le_bytes());
    }

    #[test]
    fn bluetooth_crc_covers_the_seed() {
        let r = bluetooth_report(&Output::default(), false, 0);
        let crc = u32::from_le_bytes(r[74..].try_into().unwrap());
        assert_eq!(crc, crc32(&[&[0xA2], &r[..74]]));
        assert_ne!(crc, crc32(&[&r[..74]]));
    }

    #[test]
    fn firmware_version() {
        let mut f = [0u8; 64];
        f[0] = 0x20;
        f[44..46].copy_from_slice(&0x0224u16.to_le_bytes());
        assert_eq!(firmware_update_version(&f), Some(0x0224));
        assert_eq!(firmware_update_version(&f[..45]), None);
        assert_eq!(firmware_update_version(&[]), None);
        f[0] = 0x09;
        assert_eq!(firmware_update_version(&f), None, "another report");
    }

    #[test]
    fn rumble_mode() {
        use crate::Model::{DualSense, DualSenseEdge};
        assert!(improved_rumble(RumbleMode::Auto, DualSense, Some(0x0224)));
        assert!(!improved_rumble(RumbleMode::Auto, DualSense, Some(0x0223)));
        assert!(
            !improved_rumble(RumbleMode::Auto, DualSense, None),
            "unknown firmware: the safe old one"
        );
        assert!(improved_rumble(RumbleMode::Auto, DualSenseEdge, None));
        assert!(improved_rumble(
            RumbleMode::Auto,
            DualSenseEdge,
            Some(0x0100)
        ));
        assert!(!improved_rumble(
            RumbleMode::Classic,
            DualSenseEdge,
            Some(0x0410)
        ));
        assert!(improved_rumble(RumbleMode::Improved, DualSense, None));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! What goes to the controller and what comes back.

/// Button bits, as in XInput's XINPUT_GAMEPAD wButtons. The guide button is not in XInput's public header but is
/// sent in the same field.
pub mod button {
    pub const DPAD_UP: u16 = 0x0001;
    pub const DPAD_DOWN: u16 = 0x0002;
    pub const DPAD_LEFT: u16 = 0x0004;
    pub const DPAD_RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const BACK: u16 = 0x0020;
    pub const LEFT_THUMB: u16 = 0x0040;
    pub const RIGHT_THUMB: u16 = 0x0080;
    pub const LEFT_SHOULDER: u16 = 0x0100;
    pub const RIGHT_SHOULDER: u16 = 0x0200;
    pub const GUIDE: u16 = 0x0400;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;
}

/// The state of an Xbox 360 controller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct XboxInput {
    /// Bits from [`button`].
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    /// Up is positive.
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

/// What a game, or Windows, asked the controller to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// Rumble motors, 0 to 255: big is the slow, strong one in the left grip.
    Rumble { big: u8, small: u8 },
    /// The light for this player, 1 to 4, which is the controller's place in XInput.
    Player(u8),
}

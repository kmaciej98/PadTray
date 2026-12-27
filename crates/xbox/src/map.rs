// SPDX-License-Identifier: Apache-2.0
//! DualSense controls to Xbox 360 controls.

use padtray_pad::{Buttons, Input};

use crate::state::{button, XboxInput};

/// Buttons by position: the face button at the bottom is A on one pad and Cross on the other, and so on. The
/// touchpad, mute and the Edge's extra buttons have no Xbox counterpart and are left out.
const BUTTONS: [(Buttons, u16); 15] = [
    (Buttons::CROSS, button::A),
    (Buttons::CIRCLE, button::B),
    (Buttons::SQUARE, button::X),
    (Buttons::TRIANGLE, button::Y),
    (Buttons::L1, button::LEFT_SHOULDER),
    (Buttons::R1, button::RIGHT_SHOULDER),
    (Buttons::L3, button::LEFT_THUMB),
    (Buttons::R3, button::RIGHT_THUMB),
    (Buttons::OPTIONS, button::START),
    (Buttons::CREATE, button::BACK),
    (Buttons::PS, button::GUIDE),
    (Buttons::UP, button::DPAD_UP),
    (Buttons::DOWN, button::DPAD_DOWN),
    (Buttons::LEFT, button::DPAD_LEFT),
    (Buttons::RIGHT, button::DPAD_RIGHT),
];

/// The Xbox 360 state for a DualSense state.
pub fn map(input: &Input) -> XboxInput {
    let buttons = BUTTONS
        .iter()
        .filter(|(ds, _)| input.buttons.contains(*ds))
        .fold(0, |acc, (_, xb)| acc | xb);
    XboxInput {
        buttons,
        left_trigger: input.l2,
        right_trigger: input.r2,
        thumb_lx: axis(input.lx),
        thumb_ly: !axis(input.ly),
        thumb_rx: axis(input.rx),
        thumb_ry: !axis(input.ry),
    }
}

/// 0..=255 to the whole i16 range: 0 is -32768, 255 is 32767, each step 257 apart, so both ends are reached and
/// the middle (128) lands next to zero (128). The DualSense's Y axis grows downwards and the Xbox's upwards; the bitwise
/// NOT used for Y mirrors the range exactly (-32768 and 32767 swap) without the overflow a minus sign would have.
fn axis(v: u8) -> i16 {
    (i32::from(v) * 257 - 32768) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticks_cover_the_whole_range() {
        assert_eq!(axis(0), i16::MIN);
        assert_eq!(axis(255), i16::MAX);
        assert_eq!(axis(128), 128);
        assert_eq!(axis(127), -129);
        // Strictly increasing.
        assert!((0..255u8).all(|v| axis(v) < axis(v + 1)));
    }

    #[test]
    fn y_is_inverted() {
        let up = Input {
            ly: 0,
            ry: 0,
            ..Input::default()
        };
        let x = map(&up);
        assert_eq!((x.thumb_ly, x.thumb_ry), (i16::MAX, i16::MAX));
        let down = Input {
            ly: 255,
            ry: 255,
            ..Input::default()
        };
        let x = map(&down);
        assert_eq!((x.thumb_ly, x.thumb_ry), (i16::MIN, i16::MIN));
        let right = Input {
            lx: 255,
            rx: 255,
            ..Input::default()
        };
        let x = map(&right);
        assert_eq!((x.thumb_lx, x.thumb_rx), (i16::MAX, i16::MAX));
    }

    #[test]
    fn at_rest_is_near_zero() {
        let x = map(&Input::default());
        assert_eq!(x.buttons, 0);
        assert_eq!((x.left_trigger, x.right_trigger), (0, 0));
        for v in [x.thumb_lx, x.thumb_ly, x.thumb_rx, x.thumb_ry] {
            // Well inside XInput's recommended dead zone of 7849.
            assert!(v.unsigned_abs() <= 129, "{v}");
        }
    }

    #[test]
    fn triggers_pass_through() {
        let x = map(&Input {
            l2: 1,
            r2: 255,
            ..Input::default()
        });
        assert_eq!((x.left_trigger, x.right_trigger), (1, 255));
    }

    #[test]
    fn every_button() {
        for (ds, xb) in BUTTONS {
            assert_eq!(
                map(&Input {
                    buttons: ds,
                    ..Input::default()
                })
                .buttons,
                xb,
                "{ds:?}"
            );
        }
        let all = map(&Input {
            buttons: Buttons(u32::MAX),
            ..Input::default()
        });
        assert_eq!(all.buttons, !0x0800, "everything but the unused bit");
    }

    #[test]
    fn unmapped_buttons() {
        let ignored = Buttons::TOUCHPAD
            | Buttons::MUTE
            | Buttons::L2
            | Buttons::R2
            | Buttons::LEFT_FN
            | Buttons::RIGHT_FN
            | Buttons::LEFT_PADDLE
            | Buttons::RIGHT_PADDLE;
        assert_eq!(
            map(&Input {
                buttons: ignored,
                ..Input::default()
            })
            .buttons,
            0
        );
    }
}

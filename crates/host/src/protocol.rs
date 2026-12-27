// SPDX-License-Identifier: Apache-2.0

//! The messages between the service and the tray or the settings window: one JSON object per pipe message.
//!
//! Every interactive user may connect, so the service trusts nothing it reads: unknown fields, wrong types and values
//! out of range are refused, and the connection ends.

use serde::{Deserialize, Serialize};

use crate::config::Settings;

/// The name of the service's pipe, see `win::pipe`.
pub const PIPE: &str = "service";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Request {
    /// The service answers with the state now, then sends it again whenever it changes and every few seconds, together
    /// with the notices. The connection stays for this.
    ///
    /// The empty braces make serde refuse unknown fields, which it ignores for variants without any.
    Watch {},
    /// The state now.
    Get {},
    SetSettings {
        settings: Settings,
    },
    SetStartWithWindows {
        on: bool,
    },
    /// Turns off the pad with this number, or every pad that can be turned off.
    TurnOff {
        pad: Option<u32>,
    },
}

impl Request {
    /// Reads a request from another process.
    pub fn decode(message: &[u8]) -> Result<Self, String> {
        // serde would also take the fields as an array.
        if !message.trim_ascii_start().starts_with(b"{") {
            return Err("not an object".into());
        }
        let request: Self = serde_json::from_slice(message).map_err(|e| e.to_string())?;
        if let Self::SetSettings { settings } = &request {
            settings.check()?;
        }
        Ok(request)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Reply {
    State {
        state: State,
    },
    Notice {
        notice: Notice,
    },
    Done,
    /// The reason is for the log, in English.
    Failed {
        reason: String,
    },
    /// Only the user at the screen of this PC, or an administrator, may change this. Other sessions may only look.
    Forbidden,
}

impl Reply {
    pub fn encode(&self) -> Vec<u8> {
        // Only strings, numbers and enums: this cannot fail.
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn decode(message: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(message).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub pads: Vec<Pad>,
    pub settings: Settings,
    pub start_with_windows: bool,
    pub xbox_driver: Driver,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pad {
    /// Stays the same while the pad is connected. The first one is 1.
    pub number: u32,
    pub model: Model,
    pub connection: Connection,
    /// False while it is connected to Windows but turned off, as after the PS button was held.
    pub online: bool,
    /// Percent, `None` until the pad has said.
    pub battery: Option<u8>,
    pub charge: Charge,
    /// How long nothing on the pad was used.
    pub idle_seconds: u64,
    /// Only a pad connected by Bluetooth, whose address is known, can be turned off.
    pub can_turn_off: bool,
    pub xbox: Xbox,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Model {
    DualSense,
    DualSenseEdge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Connection {
    Usb,
    Bluetooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Charge {
    Discharging,
    Charging,
    Full,
}

/// The pad's Xbox controller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Xbox {
    Off,
    /// Being attached, which takes a few seconds.
    Starting,
    /// Games see an Xbox controller. `hidden`: and not the pad itself, which another program had open already otherwise.
    On {
        hidden: bool,
    },
    /// It could not be attached, or was lost. The service tries again. The reason is for the log, in English.
    Failed {
        reason: String,
    },
}

/// The driver ViGEmBus, which the Xbox mode needs. The setup installs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Driver {
    Missing,
    /// `outdated`: an older one than PadTray brings, which works, but should be updated.
    Installed {
        version: Option<String>,
        outdated: bool,
    },
    /// It is there, but does not answer or does not fit. The reason is for the log and the details, in English.
    Broken {
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub kind: NoticeKind,
    pub percent: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeKind {
    Charging,
    Charged,
    Low,
    Critical,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_read() {
        assert_eq!(
            Request::decode(br#"{"type":"watch"}"#),
            Ok(Request::Watch {})
        );
        assert_eq!(
            Request::decode(br#"{"type":"turnOff","pad":null}"#),
            Ok(Request::TurnOff { pad: None })
        );
        assert_eq!(
            Request::decode(br#"{"type":"setStartWithWindows","on":true}"#),
            Ok(Request::SetStartWithWindows { on: true })
        );
        let settings = Settings {
            idle_minutes: Some(30),
            notices: false,
            xbox_mode: true,
        };
        let text = serde_json::to_vec(&Request::SetSettings { settings }).unwrap();
        assert_eq!(
            Request::decode(&text),
            Ok(Request::SetSettings { settings })
        );
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            &br#"{"type":"get","more":1}"#[..],
            br#"{"type":"turnOff","pad":-1}"#,
            br#"{"type":"turnOff","pad":4294967296}"#,
            br#"{"type":"format"}"#,
            br#"{"type":"setSettings","settings":{"idleMinutes":0}}"#,
            br#"{"type":"setSettings","settings":{"idleMinutes":70000}}"#,
            br#"{"type":"setStartWithWindows","on":"yes"}"#,
            br#"["watch"]"#,
            b"",
            b"\xff\xfe",
            b"{",
        ] {
            assert!(
                Request::decode(text).is_err(),
                "{}",
                String::from_utf8_lossy(text)
            );
        }
    }

    #[test]
    fn deep_nesting_does_not_crash() {
        let mut text = Vec::new();
        text.extend(std::iter::repeat_n(b'[', 100_000));
        assert!(Request::decode(&text).is_err());
        let mut text = br#"{"type":"get","x":"#.to_vec();
        text.extend(std::iter::repeat_n(b'{', 50_000));
        assert!(Request::decode(&text).is_err());
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // A small generator, so that the test needs no crate and always tries the same inputs.
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let pieces: [&[u8]; 12] = [
            b"{",
            b"}",
            b"\"type\"",
            b":",
            b"\"setSettings\"",
            b"\"settings\"",
            b",",
            b"null",
            b"1e400",
            b"\"idleMinutes\"",
            b"[",
            b"\\u0000",
        ];
        for _ in 0..20_000 {
            let length = next() % 24;
            let mut text = Vec::new();
            for _ in 0..length {
                let value = next();
                if value % 3 == 0 {
                    text.push((value >> 8) as u8);
                } else {
                    text.extend_from_slice(pieces[(value >> 8) as usize % pieces.len()]);
                }
            }
            let _ = Request::decode(&text);
            let _ = Reply::decode(&text);
        }
    }

    #[test]
    fn replies_go_there_and_back() {
        let state = State {
            pads: vec![Pad {
                number: 1,
                model: Model::DualSenseEdge,
                connection: Connection::Bluetooth,
                online: true,
                battery: Some(55),
                charge: Charge::Charging,
                idle_seconds: 12,
                can_turn_off: true,
                xbox: Xbox::On { hidden: false },
            }],
            settings: Settings::default(),
            start_with_windows: true,
            xbox_driver: Driver::Installed {
                version: Some("1.21.442".into()),
                outdated: false,
            },
        };
        for reply in [
            Reply::State { state },
            Reply::Notice {
                notice: Notice {
                    kind: NoticeKind::Low,
                    percent: Some(25),
                },
            },
            Reply::Done,
            Reply::Failed {
                reason: "no".into(),
            },
        ] {
            assert_eq!(Reply::decode(&reply.encode()), Ok(reply));
        }
    }
}

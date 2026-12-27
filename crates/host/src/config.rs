// SPDX-License-Identifier: Apache-2.0

//! The settings. Only the service reads and writes them; the windows get and change them through it.

use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{error::Context, paths, win, Error, Result};

/// Grows when a change needs more than a default for a new field.
const FORMAT_VERSION: u32 = 1;

/// The choices of the menu. Other values from 1 to [`MAX_IDLE_MINUTES`] work as well.
pub const IDLE_CHOICES: [u16; 6] = [5, 10, 15, 20, 30, 60];
pub const MAX_IDLE_MINUTES: u16 = 24 * 60;
const DEFAULT_IDLE_MINUTES: u16 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// A pad connected by Bluetooth is turned off after this many minutes without being used. `None`: never.
    pub idle_minutes: Option<u16>,
    /// Notices on the screen about the battery.
    pub notices: bool,
    /// Every pad also appears as an Xbox 360 controller, and games do not see the pad itself.
    pub xbox_mode: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            idle_minutes: Some(DEFAULT_IDLE_MINUTES),
            notices: true,
            xbox_mode: false,
        }
    }
}

impl Settings {
    /// Settings come from other processes. Returns why these cannot be used.
    pub fn check(&self) -> Result<(), String> {
        match self.idle_minutes {
            Some(minutes) if minutes == 0 || minutes > MAX_IDLE_MINUTES => Err(format!(
                "{minutes} minutes are not between 1 and {MAX_IDLE_MINUTES}"
            )),
            _ => Ok(()),
        }
    }

    /// The settings in the file, or the defaults if there is none.
    pub fn load() -> Result<Self> {
        Self::load_from(&paths::config_file()?)
    }

    /// Only the service may: the folder belongs to the system and the administrators.
    pub fn save(&self) -> Result<()> {
        self.save_to(&paths::config_file()?)
    }

    fn load_from(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context(format_args!("reading {}", path.display())),
        }
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        self.check().map_err(Error::BadConfig)?;
        let file = File {
            version: FORMAT_VERSION,
            settings: *self,
        };
        let text = serde_json::to_vec_pretty(&file).map_err(|e| Error::Other(e.to_string()))?;
        write_atomically(path, &text, Some(win::security::PRIVATE_FILE))
    }

    fn parse(text: &[u8]) -> Result<Self> {
        let file: File = serde_json::from_slice(text)
            .map_err(|e| Error::BadConfig(format!("line {}, column {}", e.line(), e.column())))?;
        // Written by a newer version, which may know more. What this one knows of it still counts.
        file.settings.check().map_err(Error::BadConfig)?;
        Ok(file.settings)
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    #[serde(default)]
    version: u32,
    #[serde(flatten)]
    settings: Settings,
}

/// Replaces a file so that it is never seen half written, also not after a power cut.
pub(crate) fn write_atomically(path: &Path, content: &[u8], rights: Option<&str>) -> Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", win::random_hex(4)));
    let write = || {
        let mut file = match rights {
            Some(rights) => win::security::create_file(&temporary, rights)?,
            None => fs::File::create_new(&temporary)
                .context(format_args!("creating {}", temporary.display()))?,
        };
        file.write_all(content)
            .and_then(|()| file.sync_all())
            .context(format_args!("writing {}", path.display()))?;
        drop(file);
        fs::rename(&temporary, path).context(format_args!("replacing {}", path.display()))
    };
    write().inspect_err(|_| {
        // Nothing more can be done if this fails too.
        let _ = fs::remove_file(&temporary);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::testing::TempFolder;

    #[test]
    fn saved_and_loaded_again() {
        let folder = TempFolder::new();
        let path = folder.path().join("config.json");
        assert_eq!(Settings::load_from(&path).unwrap(), Settings::default());
        let settings = Settings {
            idle_minutes: None,
            notices: false,
            xbox_mode: true,
        };
        // Rights that whoever runs the tests has.
        let text = serde_json::to_vec(&File {
            version: FORMAT_VERSION,
            settings,
        })
        .unwrap();
        write_atomically(&path, &text, None).unwrap();
        assert_eq!(Settings::load_from(&path).unwrap(), settings);
        write_atomically(&path, b"{}", None).unwrap();
        assert_eq!(Settings::load_from(&path).unwrap(), Settings::default());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_fields_get_defaults_and_unknown_ones_are_ignored() {
        let settings = Settings::parse(br#"{"version":7,"xboxMode":true,"future":1}"#).unwrap();
        assert_eq!(
            settings,
            Settings {
                xbox_mode: true,
                ..Settings::default()
            }
        );
        let never = Settings::parse(br#"{"idleMinutes":null}"#).unwrap();
        assert_eq!(never.idle_minutes, None);
    }

    #[test]
    fn bad_settings_are_refused() {
        for text in [
            &br#"{"idleMinutes":0}"#[..],
            br#"{"idleMinutes":100000}"#,
            br#"{"idleMinutes":-1}"#,
            br#"{"notices":"yes"}"#,
            b"not json",
            b"",
        ] {
            assert!(
                matches!(Settings::parse(text), Err(Error::BadConfig(_))),
                "{}",
                String::from_utf8_lossy(text)
            );
        }
        let wrong = Settings {
            idle_minutes: Some(0),
            ..Settings::default()
        };
        assert!(wrong.check().is_err());
        for minutes in IDLE_CHOICES {
            let right = Settings {
                idle_minutes: Some(minutes),
                ..Settings::default()
            };
            assert!(right.check().is_ok());
        }
    }
}

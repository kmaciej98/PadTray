// SPDX-License-Identifier: Apache-2.0

//! The first version of PadTray: one program without a service, which started itself from the user's Run key under the
//! name of this program. Running both would show two icons and two notices for everything. The setup offers to take the
//! old one out of the startup programs and to close it; its files stay where they are.
//!
//! If the first version was put where this one is installed, the installation keeps it under [`FIRST_VERSION`] next
//! to the new one (see `machine`), and the user's Run value is pointed there if they keep it: otherwise it would start
//! the new version without arguments at every logon, which opens the settings.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use windows_registry::CURRENT_USER;

use super::registry::{ignore_missing, RUN, STARTUP_APPROVED};
use crate::{error::Context, log, paths, win, win::process, Result, NAME};

/// The name under which the first version is kept when it was where this version is installed.
pub const FIRST_VERSION: &str = "PadTray (first version).exe";
/// The program file of the first version. Nothing else is touched.
const PROGRAM: &str = "PadTray.exe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldVersion {
    /// Its program file, as the Run key names it.
    pub exe: PathBuf,
    pub running: bool,
}

impl OldVersion {
    /// Whether it was where this version is installed.
    fn at_install_path(&self) -> bool {
        paths::installed_exe().is_ok_and(|installed| process::same_path(&installed, &self.exe))
    }

    /// Where it is now: under [`FIRST_VERSION`] if the installation has moved it there.
    fn file_now(&self) -> PathBuf {
        match paths::install_folder() {
            Ok(folder) if self.at_install_path() => folder.join(FIRST_VERSION),
            _ => self.exe.clone(),
        }
    }
}

/// The old version in the startup programs of the user who runs this, if it is there. Needs no rights. This version
/// never writes to the user's Run key, so a value of its name there is the old one.
pub fn find() -> Option<OldVersion> {
    let command = CURRENT_USER.open(RUN).ok()?.get_string(NAME).ok()?;
    let exe = program_of(&command)?;
    // Whatever else somebody has put there under this name is left alone.
    if !exe.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case(PROGRAM) || name.eq_ignore_ascii_case(FIRST_VERSION)
    }) {
        return None;
    }
    let running = process::is_running(&exe);
    Some(OldVersion { exe, running })
}

/// The account of this process, to check that the setup with administrator rights acts for the user who agreed.
pub fn current_user() -> Option<String> {
    process::own_user()
}

/// Takes the old version out of the startup programs of this user and closes it. Its files stay.
pub fn remove(old: &OldVersion) -> Result<()> {
    let run = CURRENT_USER
        .options()
        .read()
        .write()
        .open(RUN)
        .context("opening the startup programs")?;
    ignore_missing(run.remove_value(NAME))
        .context("removing the old version from the startup programs")?;
    // A choice in the list of startup apps belonged to the old entry, and must not switch off the new one.
    if let Ok(approved) = CURRENT_USER.options().read().write().open(STARTUP_APPROVED) {
        ignore_missing(approved.remove_value(NAME))
            .context("removing the old version from the startup apps")?;
    }
    log::info!(
        "Removed the old version {} from the startup programs",
        old.exe.display()
    );
    close(&old.file_now());
    Ok(())
}

/// For a user who keeps the old version: if the installation has moved it, its Run value follows it. Otherwise nothing
/// changes.
pub fn keep(old: &OldVersion) -> Result<()> {
    let moved = old.file_now();
    if moved == old.exe || !moved.exists() {
        return Ok(());
    }
    CURRENT_USER
        .create(RUN)
        .and_then(|run| run.set_string(NAME, win::command_line(&moved, &[])))
        .context("pointing the startup programs to the old version")?;
    log::info!("The old version starts from {} now", moved.display());
    Ok(())
}

/// What became of the old version after an installation, see [`settle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// There was none for this account.
    Nothing,
    Removed,
    /// The user kept it.
    Kept,
    /// The user agreed to remove it, but the administrator rights came from another account, which cannot reach it.
    OtherAccount,
}

/// After an installation: removes the old version if `agreed_by` (the account that agreed, see [`current_user`]) is
/// the account of this process, otherwise keeps it working.
pub fn settle(agreed_by: Option<&str>) -> Result<Settled> {
    if agreed_by.is_some_and(|user| current_user().as_deref() != Some(user)) {
        log::warning!("The old version was not removed: the setup runs as another account");
        return Ok(Settled::OtherAccount);
    }
    let Some(found) = find() else {
        return Ok(Settled::Nothing);
    };
    if agreed_by.is_some() {
        remove(&found).map(|()| Settled::Removed)
    } else {
        keep(&found).map(|()| Settled::Kept)
    }
}

/// Whether a text from the command line is an account as [`current_user`] writes it.
pub fn is_account(text: &str) -> bool {
    text.strip_prefix("S-1-").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    })
}

/// The old version has no way to be asked, so it is ended: only its processes in this session, of this user. Its icon
/// disappears when the mouse passes over it.
fn close(exe: &Path) {
    let Ok(running) = process::others_running(exe) else {
        return;
    };
    for found in running {
        match found.process.filter(process::Process::is_ours) {
            Some(process) => {
                process.terminate();
                process.wait(Duration::from_secs(5));
                log::info!("Closed the old version, process {}", found.id);
            }
            None => log::info!(
                "The old version, process {}, belongs to another session",
                found.id
            ),
        }
    }
}

/// The program in a command line of the Run key: in quotes, or up to the first space.
fn program_of(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => command.split(' ').next()?,
    };
    (!program.is_empty()).then(|| PathBuf::from(program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts() {
        assert!(is_account(&current_user().unwrap()));
        for wrong in ["", "S-1-", "S-1-5-21-1 --x", "s-1-5", "S-1-5-\\x"] {
            assert!(!is_account(wrong), "{wrong}");
        }
        assert_eq!(
            settle(Some("S-1-5-21-0-0-0-1")).unwrap(),
            Settled::OtherAccount
        );
    }

    #[test]
    fn programs_in_command_lines() {
        assert_eq!(
            program_of(r#""C:\PadTray\PadTray.exe""#),
            Some(PathBuf::from(r"C:\PadTray\PadTray.exe"))
        );
        assert_eq!(
            program_of(r#""C:\Program Files\Old\PadTray.exe" --x"#),
            Some(PathBuf::from(r"C:\Program Files\Old\PadTray.exe"))
        );
        assert_eq!(
            program_of(r"C:\PadTray\PadTray.exe --tray"),
            Some(PathBuf::from(r"C:\PadTray\PadTray.exe"))
        );
        assert_eq!(program_of(""), None);
        assert_eq!(
            win::command_line(Path::new(r"C:\A B\x.exe"), &[]),
            r#""C:\A B\x.exe""#
        );
        assert_eq!(program_of(r#""""#), None);
    }
}

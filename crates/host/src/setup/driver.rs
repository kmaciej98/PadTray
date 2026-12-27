// SPDX-License-Identifier: Apache-2.0

//! The driver for the Xbox mode, ViGEmBus. The setup contains its installer and runs it when the driver is missing.
//!
//! Other programs use the same driver, so what is there is treated with care:
//!
//! - A driver that answers and fits stays, whatever its version. An older one is only replaced when the user asks.
//! - A package that is newer than ours is never replaced or removed.
//! - An older package is removed before ours is installed. Its installer could update it, too, but restarts the PC in
//!   the middle of that.
//!
//! The installers report success also when Windows did not take the driver, or did not let the old one go because a
//! program uses it. So the driver itself is asked after each step.

use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use padtray_xbox::{driver_status, DriverStatus, Version};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
        Storage::FileSystem::FILE_SHARE_READ,
        System::{
            ApplicationInstallationAndServicing::{
                MsiEnumRelatedProductsW, MsiGetProductInfoW, INSTALLPROPERTY_VERSIONSTRING,
            },
            Threading::CREATE_NO_WINDOW,
        },
    },
};

use super::registry;
use crate::{
    error::Context,
    log, paths,
    win::{self, security},
    Error, Result,
};

/// Unchanged from its author, see `third_party/vigembus/README.md`.
const INSTALLER: &[u8] =
    include_bytes!("../../../../third_party/vigembus/ViGEmBus_1.22.0_x64_x86_arm64.exe");
const INSTALLER_NAME: &str = "ViGEmBus_1.22.0_x64_x86_arm64.exe";
const OURS: Version = Version([1, 22, 0, 0]);
/// Nothing on the screen, and no restart without asking.
const SILENT: [&str; 3] = ["/exenoui", "/qn", "/norestart"];

/// The families of packages of the driver: since 1.18, and before.
const FAMILIES: [PCWSTR; 2] = [
    w!("{67175F6C-AA18-43A7-AE60-2FC3FD10BF79}"),
    w!("{0A4A02DE-0BE3-4BF4-91F0-1EA47AD26881}"),
];

/// Folders for the installer in the program folder, which only administrators can change.
const FOLDER: &str = "driver-";
/// Where the installer unpacks itself, below the folder for data of all users. It cannot be told another place.
const UNPACKS_TO: [&str; 2] = ["Nefarius Software Solutions", "ViGEm Bus Driver 1.22.0"];

/// Usually it takes seconds. A virus scanner or another installation can hold it up.
const TIME_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Windows starts the driver a moment after the installer has ended.
const ANSWERS_WITHIN: Duration = Duration::from_secs(15);
const GONE_WITHIN: Duration = Duration::from_secs(5);

/// How it went. The Xbox mode is an extra, so a failure is no reason not to install PadTray.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DriverSetup {
    Ready,
    /// Windows needs a restart before the driver works.
    NeedsRestart,
    /// The old driver was removed, but another program still uses it. It goes with a restart, and then ours can come.
    OldInUse,
    /// In English, for the details.
    Failed(String),
}

/// An installed package of the driver.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Package {
    /// The product code, with which Windows Installer removes it.
    code: String,
    version: Option<Version>,
}

/// How an installer ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    Done,
    NeedsRestart,
}

/// The PC, as far as it matters here.
trait Machine {
    fn driver(&self) -> DriverStatus;
    fn packages(&self) -> Vec<Package>;
    fn remove(&mut self, package: &Package) -> Result<Ended>;
    fn install(&mut self) -> Result<Ended>;
    /// Waits a moment for the driver to answer, or to be gone. Returns whether that happened.
    fn answers(&mut self) -> bool;
    fn gone(&mut self) -> bool;
    /// Notes that the driver came with PadTray, for the uninstallation.
    fn remember(&mut self) -> Result<()>;
}

/// Installs the driver if it is missing or does not work. With `update` also if it is older than ours. Needs
/// administrator rights.
pub fn ensure(update: bool) -> DriverSetup {
    let result = ensure_on(&mut ThisPc, update);
    match &result {
        DriverSetup::Ready => log::info!("The driver ViGEmBus is ready"),
        DriverSetup::NeedsRestart => log::warning!("The driver ViGEmBus needs a restart"),
        DriverSetup::OldInUse => log::warning!("Another program uses the old driver ViGEmBus"),
        DriverSetup::Failed(reason) => {
            log::warning!("The driver ViGEmBus was not installed: {reason}")
        }
    }
    result
}

fn ensure_on(machine: &mut dyn Machine, update: bool) -> DriverSetup {
    match machine.driver() {
        DriverStatus::Installed { outdated, .. } if !(outdated && update) => {
            return DriverSetup::Ready
        }
        status => log::info!("The driver ViGEmBus before: {status:?}"),
    }
    let packages = machine.packages();
    if let Some(newer) = packages
        .iter()
        .find(|p| p.version.is_some_and(|v| v > OURS))
    {
        let version = newer.version.unwrap_or_default();
        return DriverSetup::Failed(format!(
            "ViGEmBus {version} is installed, which is newer than {OURS} and was left as it is, but PadTray cannot use it. \
             Restart the PC, or remove it in Windows' list of apps and try again"
        ));
    }
    let mut restart = false;
    for package in &packages {
        log::info!("Removing {package:?}");
        match machine.remove(package) {
            Ok(ended) => restart |= ended == Ended::NeedsRestart,
            // Installing over it would do nothing, or restart the PC.
            Err(e) => return DriverSetup::Failed(format!("the old driver was not removed: {e}")),
        }
    }
    // A second driver next to one that is still there would not work, either.
    if !packages.is_empty() && !machine.gone() {
        return DriverSetup::OldInUse;
    }
    match machine.install() {
        Ok(ended) => restart |= ended == Ended::NeedsRestart,
        Err(e) => return DriverSetup::Failed(e.to_string()),
    }
    if packages.is_empty() {
        if let Err(e) = machine.remember() {
            log::warning!("The driver will stay when PadTray is uninstalled: {e}");
        }
    }
    if machine.answers() && !(restart && !packages.is_empty()) {
        DriverSetup::Ready
    } else if restart {
        DriverSetup::NeedsRestart
    } else {
        DriverSetup::Failed(match machine.driver() {
            DriverStatus::Broken { reason } => reason,
            _ => "Windows did not start the driver".into(),
        })
    }
}

/// The package that PadTray brought, if it is still there. Needs no rights.
fn ours() -> Option<Package> {
    let code = registry::brought_driver()?;
    packages().into_iter().find(|package| package.code == code)
}

/// Whether PadTray brought the driver, and it is still that one.
pub fn came_with_us() -> bool {
    ours().is_some()
}

/// Removes the driver that PadTray brought. Must come before the entry in the list of apps is removed, which says so.
pub fn remove_ours() -> Result<()> {
    let Some(package) = ours() else {
        return Ok(());
    };
    log::info!("Removing {package:?}");
    ThisPc.remove(&package)?;
    if !ThisPc.gone() {
        log::warning!("Another program uses the driver. It goes when Windows restarts");
    }
    Ok(())
}

struct ThisPc;

impl Machine for ThisPc {
    fn driver(&self) -> DriverStatus {
        driver_status()
    }

    fn packages(&self) -> Vec<Package> {
        packages()
    }

    fn remove(&mut self, package: &Package) -> Result<Ended> {
        let msiexec = paths::system_folder().join("msiexec.exe");
        let mut command = Command::new(msiexec);
        command.args(["/x", &package.code, "/qn", "/norestart"]);
        run(command)
    }

    fn install(&mut self) -> Result<Ended> {
        security::prepare_install_folder()?;
        delete_leftovers();
        let folder = paths::install_folder()?.join(format!("{FOLDER}{}", win::random_hex(8)));
        // Has the rights of the folder it is in.
        fs::create_dir(&folder).context("making a folder for the driver")?;
        let [vendor, name] = UNPACKS_TO;
        security::prepare_foreign_folder(&paths::program_data()?, vendor, name)?;
        let result = put_down(&folder).and_then(|(exe, _held)| {
            let mut command = Command::new(exe);
            // Not the folder of the user, whose other programs could change files there.
            command
                .args(SILENT)
                .env("TEMP", &folder)
                .env("TMP", &folder);
            run(command)
        });
        if fs::remove_dir_all(&folder).is_err() {
            log::info!("{} is removed later", folder.display());
        }
        result
    }

    fn answers(&mut self) -> bool {
        until(ANSWERS_WITHIN, || {
            matches!(driver_status(), DriverStatus::Installed { .. })
        })
    }

    fn gone(&mut self) -> bool {
        until(GONE_WITHIN, || {
            !matches!(driver_status(), DriverStatus::Installed { .. })
        })
    }

    fn remember(&mut self) -> Result<()> {
        match packages().iter().find(|p| p.version == Some(OURS)) {
            Some(package) => registry::note_brought_driver(&package.code),
            None => Err(Error::Other("Windows does not list its package".into())),
        }
    }
}

/// Looks four times a second whether something has happened.
fn until(limit: Duration, happened: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    while !happened() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(250));
    }
    true
}

/// Writes the installer into the folder and keeps it open, so that nobody can change it before it has run.
fn put_down(folder: &Path) -> Result<(PathBuf, File)> {
    let exe = folder.join(INSTALLER_NAME);
    let what = "putting the driver's installer on the disk";
    File::create_new(&exe)
        .and_then(|mut file| file.write_all(INSTALLER).and_then(|()| file.sync_all()))
        .context(what)?;
    let mut held = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&exe)
        .context(what)?;
    let mut content = Vec::with_capacity(INSTALLER.len());
    held.read_to_end(&mut content).context(what)?;
    if content != INSTALLER {
        return Err(Error::Other(
            "the driver's installer was changed on the disk, maybe by a virus scanner".into(),
        ));
    }
    Ok((exe, held))
}

/// Folders of an installation that did not end well.
pub fn delete_leftovers() {
    let Ok(entries) = paths::install_folder().and_then(|f| fs::read_dir(f).context("reading"))
    else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(FOLDER) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Runs an installer without a window and waits for it.
fn run(mut command: Command) -> Result<Ended> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .current_dir(paths::system_folder())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .context(format_args!("starting {name}"))?;
    let deadline = Instant::now() + TIME_LIMIT;
    loop {
        match child
            .try_wait()
            .context(format_args!("waiting for {name}"))?
        {
            Some(status) => {
                let code = status.code().unwrap_or(-1);
                log::info!("{name} ended with {code}");
                return ended(code);
            }
            // It is left running: stopping an installation half way does more harm.
            None if Instant::now() >= deadline => {
                return Err(Error::Other(format!("{name} did not end in time")))
            }
            None => thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// The exit codes of Windows Installer, which the driver's installer passes on.
fn ended(code: i32) -> Result<Ended> {
    match code {
        0 => Ok(Ended::Done),
        // ERROR_SUCCESS_REBOOT_INITIATED, ERROR_SUCCESS_REBOOT_REQUIRED
        1641 | 3010 => Ok(Ended::NeedsRestart),
        // ERROR_UNKNOWN_PRODUCT: removed already.
        1605 => Ok(Ended::Done),
        // ERROR_INSTALL_ALREADY_RUNNING
        1618 => Err(Error::Other(
            "another installation is running. Try again when it has ended".into(),
        )),
        code => Err(Error::Other(format!(
            "the installer ended with error {code}"
        ))),
    }
}

/// The installed packages of the driver, as Windows Installer knows them.
fn packages() -> Vec<Package> {
    let mut packages = Vec::new();
    for family in FAMILIES {
        for index in 0.. {
            // A GUID in braces and the zero at the end.
            let mut code = [0u16; 39];
            // SAFETY: The family is a constant string, and the buffer has the size that Windows writes.
            let result =
                unsafe { MsiEnumRelatedProductsW(family, None, index, PWSTR(code.as_mut_ptr())) };
            if result != ERROR_SUCCESS.0 {
                if result != ERROR_NO_MORE_ITEMS.0 {
                    log::warning!("Windows Installer does not list the driver: error {result}");
                }
                break;
            }
            packages.push(Package {
                code: String::from_utf16_lossy(&code[..38]),
                version: version_of(&code),
            });
        }
    }
    packages
}

/// `code` ends with a zero.
fn version_of(code: &[u16; 39]) -> Option<Version> {
    let mut buffer = [0u16; 64];
    let mut length = buffer.len() as u32;
    // SAFETY: Both strings end with a zero, and `length` says how large the buffer is.
    let result = unsafe {
        MsiGetProductInfoW(
            PCWSTR(code.as_ptr()),
            INSTALLPROPERTY_VERSIONSTRING,
            Some(PWSTR(buffer.as_mut_ptr())),
            Some(&mut length),
        )
    };
    let text = buffer.get(..length as usize)?;
    (result == ERROR_SUCCESS.0)
        .then(|| Version::parse(&String::from_utf16_lossy(text)))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::testing::TempFolder;

    /// A PC in memory. Its driver works when a package is there and nothing is broken.
    struct FakePc {
        packages: Vec<Package>,
        works: bool,
        /// What each step ends with.
        removing: fn() -> Result<Ended>,
        installing: fn() -> Result<Ended>,
        /// Whether the driver answers after our package is installed.
        answers: bool,
        /// Another program keeps the old driver.
        in_use: bool,
        remembered: bool,
        steps: Vec<String>,
    }

    fn package(version: &str) -> Package {
        Package {
            code: format!("{{{version}}}"),
            version: Version::parse(version),
        }
    }

    impl FakePc {
        fn with(versions: &[&str], works: bool) -> Self {
            Self {
                packages: versions.iter().map(|v| package(v)).collect(),
                works,
                removing: || Ok(Ended::Done),
                installing: || Ok(Ended::Done),
                answers: true,
                in_use: false,
                remembered: false,
                steps: Vec::new(),
            }
        }
    }

    impl Machine for FakePc {
        fn driver(&self) -> DriverStatus {
            match self.packages.first() {
                None => DriverStatus::Missing,
                Some(package) if self.works => DriverStatus::Installed {
                    version: package.version,
                    outdated: package.version < Version::parse("1.21.442"),
                },
                Some(_) => DriverStatus::Broken {
                    reason: "broken".into(),
                },
            }
        }

        fn packages(&self) -> Vec<Package> {
            self.packages.clone()
        }

        fn remove(&mut self, package: &Package) -> Result<Ended> {
            self.steps.push(format!("remove {}", package.code));
            let result = (self.removing)();
            if result.is_ok() {
                self.packages.retain(|p| p != package);
            }
            result
        }

        fn install(&mut self) -> Result<Ended> {
            self.steps.push("install".into());
            let result = (self.installing)();
            if result.is_ok() {
                self.packages.insert(0, package("1.22.0"));
                self.works = self.answers;
            }
            result
        }

        fn answers(&mut self) -> bool {
            self.works
        }

        fn gone(&mut self) -> bool {
            !self.in_use
        }

        fn remember(&mut self) -> Result<()> {
            self.remembered = true;
            Ok(())
        }
    }

    #[test]
    fn a_missing_driver_is_installed_and_remembered() {
        let mut pc = FakePc::with(&[], false);
        assert_eq!(ensure_on(&mut pc, false), DriverSetup::Ready);
        assert_eq!(pc.steps, ["install"]);
        assert!(pc.remembered);
    }

    #[test]
    fn a_driver_that_works_stays() {
        for version in ["1.17.333", "1.21.442", "1.22.0", "1.30.0", "2.0.0"] {
            let mut pc = FakePc::with(&[version], true);
            assert_eq!(ensure_on(&mut pc, false), DriverSetup::Ready, "{version}");
            assert!(pc.steps.is_empty() && !pc.remembered, "{version}");
        }
    }

    #[test]
    fn only_an_older_one_is_updated_and_only_on_request() {
        let mut pc = FakePc::with(&["1.17.333"], true);
        assert_eq!(ensure_on(&mut pc, true), DriverSetup::Ready);
        assert_eq!(pc.steps, ["remove {1.17.333}", "install"]);
        assert!(!pc.remembered, "it did not come with PadTray");
        for version in ["1.21.442", "1.22.0", "1.30.0"] {
            let mut pc = FakePc::with(&[version], true);
            assert_eq!(ensure_on(&mut pc, true), DriverSetup::Ready);
            assert!(pc.steps.is_empty(), "{version}");
        }
    }

    #[test]
    fn a_newer_one_is_never_touched() {
        for update in [false, true] {
            let mut pc = FakePc::with(&["1.22.1"], false);
            let result = ensure_on(&mut pc, update);
            assert!(matches!(&result, DriverSetup::Failed(reason) if reason.contains("1.22.1")));
            assert!(pc.steps.is_empty());
        }
    }

    #[test]
    fn a_broken_one_is_replaced() {
        let mut pc = FakePc::with(&["1.22.0", "1.17.333"], false);
        assert_eq!(ensure_on(&mut pc, false), DriverSetup::Ready);
        assert_eq!(
            pc.steps,
            ["remove {1.22.0}", "remove {1.17.333}", "install"]
        );
        // Not if the old one cannot be removed, or is still there because a program uses it.
        let mut pc = FakePc::with(&["1.22.0"], false);
        pc.removing = || ended(1603);
        assert!(matches!(ensure_on(&mut pc, false), DriverSetup::Failed(r) if r.contains("1603")));
        assert_eq!(pc.steps, ["remove {1.22.0}"]);
        let mut pc = FakePc::with(&["1.17.333"], true);
        pc.in_use = true;
        assert_eq!(ensure_on(&mut pc, true), DriverSetup::OldInUse);
        assert_eq!(pc.steps, ["remove {1.17.333}"]);
    }

    #[test]
    fn what_goes_wrong_is_reported() {
        let mut pc = FakePc::with(&[], false);
        pc.installing = || ended(1618);
        assert!(
            matches!(ensure_on(&mut pc, false), DriverSetup::Failed(r) if r.contains("another"))
        );
        assert!(!pc.remembered);

        // The installer is content, but the driver does not start.
        let mut pc = FakePc::with(&[], false);
        pc.answers = false;
        assert_eq!(
            ensure_on(&mut pc, false),
            DriverSetup::Failed("broken".into())
        );
        assert!(pc.remembered, "the package is there and can be removed");

        let mut pc = FakePc::with(&[], false);
        (pc.answers, pc.installing) = (false, || ended(3010));
        assert_eq!(ensure_on(&mut pc, false), DriverSetup::NeedsRestart);
        // After an update, what answers may still be the old one. A first driver works or not.
        let mut pc = FakePc::with(&["1.17.333"], true);
        pc.removing = || ended(3010);
        assert_eq!(ensure_on(&mut pc, true), DriverSetup::NeedsRestart);
        let mut pc = FakePc::with(&[], false);
        pc.installing = || ended(3010);
        assert_eq!(ensure_on(&mut pc, false), DriverSetup::Ready);
    }

    #[test]
    fn the_installer_is_put_down_whole_and_protected() {
        let folder = TempFolder::new();
        let (exe, held) = put_down(folder.path()).unwrap();
        assert_eq!(&INSTALLER[..2], b"MZ");
        assert!(fs::write(&exe, "x").is_err() && fs::remove_file(&exe).is_err());
        drop(held);
        assert!(
            put_down(folder.path()).is_err(),
            "never over an existing file"
        );
    }

    #[test]
    fn listing_packages_works_on_every_pc() {
        for package in packages() {
            assert!(package.code.starts_with('{') && package.code.ends_with('}'));
        }
    }
}

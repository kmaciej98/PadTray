// SPDX-License-Identifier: Apache-2.0

//! Installing, updating and removing the program on this PC.
//!
//! What happens in which order is in `plan`, and tested there with a PC that exists only in memory. How each thing is done
//! is in `machine`.

mod driver;
mod machine;
pub mod old;
mod plan;
mod registry;
mod shortcut;

use std::{fs::File, io, os::windows::fs::OpenOptionsExt, path::PathBuf, sync::OnceLock};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::ERROR_CANCELLED,
        Storage::FileSystem::FILE_SHARE_READ,
        UI::{
            Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
};

pub use driver::DriverSetup;

use crate::{
    error::Context,
    log, paths, service,
    win::{self, process, scm::Service},
    Error, Result, VERSION,
};

/// What the installation is doing, for the progress display.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Preparing,
    /// Stops the service and closes the tray and the settings.
    ClosingOldVersion,
    CopyingFiles,
    /// Service, start menu, list of installed apps.
    Registering,
    StartingService,
    /// The driver for the Xbox mode, if it is missing.
    InstallingDriver,
    StartingTray,
    /// Something failed. What was there before is being restored.
    RollingBack,
    /// Only when uninstalling.
    Removing,
}

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("administrator rights are needed")]
    NotElevated,
    #[error("failed while {step:?}: {cause}")]
    Failed {
        step: Step,
        #[source]
        cause: Error,
        /// After an installation: whether everything is as it was before. Always false after uninstalling.
        undone: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    /// The program file.
    pub path: PathBuf,
}

impl Installed {
    /// Whether this process is the installed program, and not a setup that was downloaded.
    pub fn is_this_program(&self) -> bool {
        std::env::current_exe().is_ok_and(|exe| process::same_path(&exe, &self.path))
    }
}

/// What is installed now. Needs no rights.
pub fn installed() -> Option<Installed> {
    let path = paths::installed_exe().ok()?;
    let version = registry::installed_version()?;
    path.is_file().then_some(Installed { version, path })
}

/// Installs this program, or replaces the installed version with it. The settings are kept. If something fails, everything
/// is put back as it was. Only the driver for the Xbox mode does not count: how that went is the result.
pub fn install(progress: &mut dyn FnMut(Step)) -> Result<DriverSetup, SetupError> {
    if !is_elevated() {
        return Err(SetupError::NotElevated);
    }
    let mut machine = machine::ThisPc::new().map_err(|cause| SetupError::Failed {
        step: Step::Preparing,
        cause,
        undone: true,
    })?;
    plan::install(&mut machine, VERSION, progress)
}

/// Installs the driver for the Xbox mode, or repairs or updates it, when the user asks for it.
pub fn install_driver() -> Result<DriverSetup, SetupError> {
    if !is_elevated() {
        return Err(SetupError::NotElevated);
    }
    if let Err(e) = win::security::prepare_data_folder().and_then(|()| log::to_file("setup")) {
        log::warn(&format!("Installing the driver without a log: {e}"));
    }
    // Otherwise the service would keep the old driver from going.
    let _left = match service::leave_driver() {
        Ok(left) => Some(left),
        Err(e) => {
            log::warning!("The service goes on using the driver: {e}");
            None
        }
    };
    Ok(driver::ensure(true))
}

/// Whether the driver for the Xbox mode came with PadTray and is still there. Then the user is asked about it when the
/// program is removed.
pub fn brought_driver() -> bool {
    driver::came_with_us()
}

/// What to remove besides the program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extras {
    /// Also the logs.
    pub settings: bool,
    /// The driver for the Xbox mode, which other programs may use.
    pub driver: bool,
}

/// Removes the program and the chosen extras. Does as much as it can and returns the first error.
///
/// The process that calls this may be the installed program. Its file disappears from the folder at once, and for good as
/// soon as the process has ended, so end it soon.
pub fn uninstall(extras: Extras, progress: &mut dyn FnMut(Step)) -> Result<(), SetupError> {
    if !is_elevated() {
        return Err(SetupError::NotElevated);
    }
    let mut machine = machine::ThisPc::new().map_err(|cause| SetupError::Failed {
        step: Step::Preparing,
        cause,
        undone: false,
    })?;
    // Into setup.log, like the installation. Without it, what fails is only in the event log.
    match log::to_file("setup") {
        Ok(()) => log::info!("Uninstalling version {VERSION}"),
        Err(e) => log::warn(&format!("Uninstalling without a log: {e}")),
    }
    plan::uninstall(&mut machine, extras, progress)
}

/// The file this process was started from, if it is a setup with administrator rights.
static OWN_FILE: OnceLock<Option<File>> = OnceLock::new();

/// Called first by every process. A setup that runs with administrator rights keeps its own file open, so that nobody can
/// replace it with something else before it is copied. Without that, a program of the user could slip in through the
/// question for administrator rights. The installed program is not kept: an update has to move it.
pub(crate) fn hold_own_file() {
    let _ = OWN_FILE.get_or_init(|| {
        let path = process::own_image()?;
        let installed = paths::installed_exe().ok();
        if !is_elevated() || installed.is_some_and(|i| process::same_path(&i, &path)) {
            return None;
        }
        // Others may read it, but not change, move or delete it.
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .ok()?;
        // If it was moved before it was opened, the file that is open now is somebody else's.
        process::own_image()
            .filter(|now| *now == path)
            .map(|_| file)
    });
}

/// The content of this program, from the file that was kept open if there is one.
pub(crate) fn own_file() -> Result<File> {
    match OWN_FILE.get() {
        Some(Some(file)) => file.try_clone().context("reading this program"),
        Some(None) if is_elevated() && process::own_image() != paths::installed_exe().ok() => {
            Err(Error::SetupFileChanged)
        }
        _ => {
            let path = process::own_image()
                .ok_or_else(|| Error::Other("this program cannot be found".into()))?;
            File::open(path).context("reading this program")
        }
    }
}

/// Whether the service and the tray start together with Windows.
pub fn start_with_windows() -> bool {
    let service = Service::for_query().ok().flatten();
    service.is_some_and(|s| s.is_automatic().unwrap_or(false)) && registry::tray_starts()
}

/// Needs administrator rights, which the service has. The tray of each user starts the service when it does not run.
pub fn set_start_with_windows(on: bool) -> Result<()> {
    win::scm::required(Service::for_everything()?)?.set_automatic(on)?;
    registry::forget_switched_off()?;
    registry::set_tray_starts(on, &paths::installed_exe()?)
}

pub fn is_elevated() -> bool {
    process::is_elevated()
}

/// Starts this program again with administrator rights and other arguments. Windows asks the user. Returns false if the
/// user said no. Does not wait for the new process to end.
pub fn relaunch_elevated(args: &[&str]) -> Result<bool> {
    let exe = std::env::current_exe().context("finding this program")?;
    let (file, parameters) = (win::wide(&exe), win::wide(win::arguments(args)));
    let folder = win::wide(paths::system_folder());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // The thread may end before an asynchronous start is done.
        fMask: SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        lpDirectory: PCWSTR(folder.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: The structure has its size set and its strings live until after the call.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => Ok(true),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(false),
        Err(e) => Err(io::Error::from(e)).context("starting with administrator rights"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn reads_its_own_file() {
        let mut content = Vec::new();
        own_file().unwrap().read_to_end(&mut content).unwrap();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(content.len() as u64, exe.metadata().unwrap().len());
    }
}

// SPDX-License-Identifier: Apache-2.0

use padtray_host::setup::{self, old, DriverSetup, Extras, SetupError};

use std::{fs, thread, time::Duration};

use crate::{
    dialogs,
    shell::{self, Instance},
    texts::texts,
};

/// Asks, removes the program and says how it went. `quiet` does only the second, and keeps the settings and the driver.
pub fn run(quiet: bool) -> i32 {
    if quiet {
        let result = setup::uninstall(Extras::default(), &mut |_| {});
        remove_own_data();
        return exit_code(&result);
    }
    let t = texts();
    let Some(settings) = dialogs::ask(
        t.uninstall_title,
        t.uninstall_text,
        t.uninstall_confirm,
        Some(t.uninstall_remove_settings),
    ) else {
        return 0;
    };
    // Other programs may have come to use it, so it only goes if the user says so.
    let driver = setup::brought_driver()
        && dialogs::choose(
            t.uninstall_driver_title,
            t.uninstall_driver_text,
            t.uninstall_driver_remove,
            t.uninstall_driver_keep,
        );
    let extras = Extras { settings, driver };
    let result = dialogs::while_busy(t.uninstall_running, || {
        let result = setup::uninstall(extras, &mut |_| {});
        remove_own_data();
        result
    });
    match &result {
        Ok(()) => dialogs::inform(t.uninstall_done),
        Err(error) => dialogs::fail(t.uninstall_failed, &error.to_string()),
    }
    exit_code(&result)
}

/// Installs with Windows' own progress window, when the setup window cannot be shown. Then the settings open.
/// `remove_old`: see `setup::old::settle`.
pub fn install_without_window(remove_old: Option<&str>) -> i32 {
    let t = texts();
    let result: Result<DriverSetup, SetupError> = dialogs::while_busy(t.install_running, || {
        let driver = setup::install(&mut |_| {})?;
        match old::settle(remove_old) {
            Ok(old::Settled::OtherAccount) => dialogs::inform(t.old_kept),
            Ok(_) => {}
            Err(e) => {
                padtray_host::log::warn(&format!("The first version could not be removed: {e}"))
            }
        }
        Ok(driver)
    });
    if let Ok(driver) = &result {
        tell_driver(driver);
    }
    match (&result, setup::installed()) {
        (Ok(_), Some(installed)) => {
            // Through Explorer, so that the settings have the ordinary rights of the user, like the tray.
            if let Err(error) = shell::open(&installed.path.to_string_lossy()) {
                dialogs::fail(t.error_title, &error.to_string());
            }
        }
        (Ok(_), None) => {}
        (Err(error), _) => dialogs::fail(t.install_failed, &error.to_string()),
    }
    exit_code(&result)
}

/// Installs, repairs or updates the driver for the Xbox mode, with administrator rights. The settings show the rest.
pub fn install_driver() -> i32 {
    // The button in the settings can be pressed again while this runs.
    let Some(_instance) = Instance::claim("driver") else {
        return 0;
    };
    let result = dialogs::while_busy(texts().driver_running, setup::install_driver);
    match &result {
        Ok(driver) => tell_driver(driver),
        Err(error) => dialogs::fail(texts().driver_failed, &error.to_string()),
    }
    i32::from(!matches!(result, Ok(DriverSetup::Ready)))
}

fn tell_driver(driver: &DriverSetup) {
    let t = texts();
    match driver {
        DriverSetup::Ready => {}
        DriverSetup::NeedsRestart => dialogs::inform(t.driver_restart),
        DriverSetup::OldInUse => dialogs::fail(t.driver_in_use_title, t.driver_in_use_text),
        DriverSetup::Failed(reason) => dialogs::fail(t.driver_failed, reason),
    }
}

/// The files of the windows, see `window::profile`. Only those of this account: others cannot be reached from here.
fn remove_own_data() {
    let Ok(folder) = shell::data_folder() else {
        return;
    };
    // The settings window that started the uninstallation may still be closing.
    for _ in 0..30 {
        if fs::remove_dir_all(&folder).is_ok() || !folder.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn exit_code<T>(result: &Result<T, SetupError>) -> i32 {
    i32::from(result.is_err())
}

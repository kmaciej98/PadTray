// SPDX-License-Identifier: Apache-2.0

//! The only executable of PadTray. The first argument decides what it is, see [`Command`].

#![windows_subsystem = "windows"]

mod commands;
mod dialogs;
mod failure;
mod icon;
mod overlay;
mod shell;
mod texts;
mod tray;
mod uninstall;
mod view;
mod webview;
mod window;

use std::{env, fmt::Display, process::ExitCode};

use padtray_host::{
    service,
    setup::{self, old},
    status::{self, ServiceState},
    NO_VERSION, VERSION,
};

use crate::{
    shell::Instance,
    texts::texts,
    view::{Mode, Start},
    window::Unavailable,
};

/// See [`Command::Install`].
pub const REMOVE_OLD: &str = "--remove-old";

#[derive(Debug, PartialEq)]
enum Command {
    /// Opened by the user: sets the program up, or shows the settings.
    Open,
    Tray,
    Settings,
    /// `remove_old`: the account of the user who agreed to take the first version of PadTray out of their startup
    /// programs, see `setup::old::settle`.
    Install {
        quiet: bool,
        remove_old: Option<String>,
    },
    Uninstall {
        quiet: bool,
    },
    /// Installs, repairs or updates the driver for the Xbox mode, from the settings.
    InstallDriver,
    /// Started by the service manager.
    Service,
}

impl Command {
    fn parse(arguments: &[String]) -> Option<Self> {
        let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
        Some(match arguments[..] {
            [] => Self::Open,
            ["--tray"] => Self::Tray,
            ["--settings"] => Self::Settings,
            ["--install"] => Self::Install {
                quiet: false,
                remove_old: None,
            },
            ["--install", REMOVE_OLD, account] if old::is_account(account) => Self::Install {
                quiet: false,
                remove_old: Some(account.into()),
            },
            ["--install", "--quiet"] => Self::Install {
                quiet: true,
                remove_old: None,
            },
            ["--uninstall"] => Self::Uninstall { quiet: false },
            ["--uninstall", "--quiet"] => Self::Uninstall { quiet: true },
            ["--install-driver"] => Self::InstallDriver,
            ["--service"] => Self::Service,
            _ => return None,
        })
    }
}

fn main() -> ExitCode {
    padtray_host::harden_process();
    // The folder the program was started in may be a removable drive, or one that the uninstallation deletes.
    shell::leave_start_folder();
    let mut arguments: Vec<_> = env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let relaunched = arguments.last().is_some_and(|last| last == shell::ELEVATED);
    if relaunched {
        arguments.pop();
    }
    if relaunched && !setup::is_elevated() {
        // Windows started it without the rights, for example for a standard user with UAC turned off. Asking again
        // would only repeat that.
        let t = texts();
        dialogs::fail(t.not_elevated_title, t.not_elevated_text);
        return ExitCode::FAILURE;
    }
    let code = match Command::parse(&arguments) {
        // Without a user interface. What goes wrong is in its log.
        Some(Command::Service) => i32::from(service::run().is_err()),
        Some(Command::Install { quiet: true, .. }) => {
            uninstall::exit_code(&setup::install(&mut |_| {}))
        }
        Some(Command::Install { remove_old, .. }) => setup_window(setup::is_elevated(), remove_old),
        Some(Command::Uninstall { quiet }) => {
            let arguments: &[&str] = if quiet {
                &["--uninstall", "--quiet"]
            } else {
                &["--uninstall"]
            };
            elevated(arguments, || uninstall::run(quiet))
        }
        Some(Command::InstallDriver) => {
            elevated(&[shell::INSTALL_DRIVER], uninstall::install_driver)
        }
        Some(Command::Open) => open(),
        Some(Command::Tray) => loudly(tray::run()),
        Some(Command::Settings) => settings(),
        None => 2,
    };
    // Windows programs report success as 0 and everything else as they like.
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn loudly(result: Result<(), impl Display>) -> i32 {
    if let Err(error) = &result {
        dialogs::fail(texts().error_title, &error.to_string());
    }
    i32::from(result.is_err())
}

/// Runs `action` if there are administrator rights, otherwise starts the program again with them.
fn elevated(arguments: &[&str], action: impl FnOnce() -> i32) -> i32 {
    if setup::is_elevated() {
        return action();
    }
    // If the user refuses, there is nothing more to say.
    loudly(shell::relaunch_elevated(arguments).map(drop))
}

/// Whether the installed program is this one. All builds without a number look the same, so a setup file of one
/// always offers to install itself.
fn is_current(installed: &setup::Installed) -> bool {
    installed.version == VERSION && (VERSION != NO_VERSION || installed.is_this_program())
}

fn open() -> i32 {
    // Without the service the installation is broken, and the setup window repairs it.
    let service = status::service().0 != ServiceState::NotInstalled;
    match setup::installed() {
        Some(installed) if is_current(&installed) && service => {
            // It does nothing if it already runs.
            let tray = shell::start(&installed.path, &["--tray"]);
            if installed.is_this_program() {
                return loudly(tray).max(settings());
            }
            // A setup file of the version that is already installed: the installed one takes over.
            loudly(tray.and(shell::start(&installed.path, &["--settings"])))
        }
        _ => setup_window(false, None),
    }
}

/// The settings need no administrator. An open window only comes to the front.
fn settings() -> i32 {
    if shell::ask_to_show(window::SETTINGS_SHOW) {
        return 0;
    }
    single_window(
        "settings",
        &window::SETTINGS,
        start(Mode::Settings, false, None),
    )
}

/// `install_now` means that the user already agreed, in the window of the process that started this one.
fn setup_window(install_now: bool, remove_old: Option<String>) -> i32 {
    // That process may still be closing, so it must not count as the same window.
    let name = if install_now { "install" } else { "setup" };
    let start = start(Mode::Setup, install_now, remove_old);
    single_window(name, &window::SETUP, start)
}

fn single_window(name: &str, window: &'static window::Window, start: Start) -> i32 {
    let (install_now, remove_old) = (start.install_now, start.remove_old.clone());
    match Instance::claim(name) {
        Some(_instance) => match run_window(window, start) {
            Ok(code) => code,
            // The user has agreed to install already, and that must not depend on WebView2.
            Err(_) if install_now => uninstall::install_without_window(remove_old.as_deref()),
            Err(unavailable) => {
                unavailable.tell();
                1
            }
        },
        None => {
            // If it cannot come to the front, its button in the taskbar flashes.
            shell::show_window(window.class);
            0
        }
    }
}

/// Without WebView2 the user is asked to install it, and then the window opens after all. A setup that has begun goes on
/// without a window instead.
fn run_window(window: &'static window::Window, start: Start) -> Result<i32, Unavailable> {
    match window::run(window, start.clone()) {
        Err(Unavailable::NoWebView) if !start.install_now && webview::offer() => {
            window::run(window, start)
        }
        result => result,
    }
}

fn start(mode: Mode, install_now: bool, remove_old: Option<String>) -> Start {
    Start {
        mode,
        language: texts().language,
        version: VERSION,
        installed: setup::installed().map(|i| i.version),
        install_now,
        remove_old,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Option<Command> {
        Command::parse(
            &line
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn command_lines() {
        assert_eq!(parse(""), Some(Command::Open));
        assert_eq!(parse("--tray"), Some(Command::Tray));
        assert_eq!(parse("--settings"), Some(Command::Settings));
        assert_eq!(
            parse("--install --quiet"),
            Some(Command::Install {
                quiet: true,
                remove_old: None
            })
        );
        assert_eq!(
            parse("--install --remove-old S-1-5-21-1-2-3-1001"),
            Some(Command::Install {
                quiet: false,
                remove_old: Some("S-1-5-21-1-2-3-1001".into())
            })
        );
        assert_eq!(parse(shell::INSTALL_DRIVER), Some(Command::InstallDriver));
        assert_eq!(
            parse("--uninstall"),
            Some(Command::Uninstall { quiet: false })
        );
        for wrong in [
            "--agent x",
            "--install --remove-old",
            "--install --remove-old C:\\x",
            "--service now",
            "--quiet",
            "--Tray",
            "file.txt",
        ] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }
}

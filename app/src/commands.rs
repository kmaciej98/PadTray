// SPDX-License-Identifier: Apache-2.0

//! What the web page can ask for. The counterpart is `ui/src/tauri.ts`.
//!
//! The settings window runs with the rights of the user: it asks the service, which checks every request.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    thread,
    time::Duration,
};

use padtray_host::{
    client,
    config::Settings,
    log, paths,
    protocol::{Reply, Request, State},
    service,
    setup::{self, old, DriverSetup, Step},
    status, Error,
};
use serde::Deserialize;
use tauri::{ipc::Channel, AppHandle, Builder, Manager, State as Managed, WebviewWindow, Wry};

use crate::{
    failure::{Code, Failure},
    shell,
    view::{Installed, Old, Start, View},
    window, REMOVE_OLD,
};

type Answer<T> = Result<T, Failure>;

/// How long the settings window usually takes to open.
const SETTINGS_APPEAR: Duration = Duration::from_millis(1500);

pub struct Context {
    start: Start,
}

impl Context {
    pub fn new(start: Start) -> Self {
        Self { start }
    }
}

pub fn register(builder: Builder<Wry>) -> Builder<Wry> {
    builder.invoke_handler(tauri::generate_handler![
        start,
        ready,
        view,
        save_settings,
        set_start_with_windows,
        turn_off,
        start_service,
        open_logs,
        open_licences,
        open_link,
        uninstall,
        install_driver,
        old_version,
        close,
        install,
    ])
}

// All commands are `async`, so that they run in their own thread and the window stays alive.

#[tauri::command(async)]
fn start(context: Managed<Context>) -> Start {
    context.start.clone()
}

#[tauri::command(async)]
fn ready(window: WebviewWindow) {
    window::show(&window);
}

/// The service and the pads. The page asks every second.
#[tauri::command(async)]
fn view() -> View {
    let (service, _) = status::service();
    let (state, error) = match client::ask(&Request::Get {}) {
        Ok(Reply::State { state }) => (Some(state), None),
        // Not running or starting: the state of the service says so.
        Err(Error::NoService) => (None, None),
        Ok(other) => (None, Some(format!("unexpected answer {other:?}"))),
        Err(e) => (None, Some(e.to_string())),
    };
    View {
        service,
        state,
        error,
        read_only: !client::may_change(),
    }
}

fn state_of(reply: Reply) -> Answer<State> {
    match reply {
        Reply::State { state } => Ok(state),
        other => Err(Failure::other(format!("unexpected answer {other:?}"))),
    }
}

#[tauri::command(async)]
fn save_settings(settings: Settings) -> Answer<State> {
    settings.check().map_err(Failure::other)?;
    state_of(client::ask(&Request::SetSettings { settings })?)
}

#[tauri::command(async)]
fn set_start_with_windows(on: bool) -> Answer<State> {
    state_of(client::ask(&Request::SetStartWithWindows { on })?)
}

/// `pad`: its number, or `None` for all.
#[tauri::command(async)]
fn turn_off(pad: Option<u32>) -> Answer<()> {
    match client::ask(&Request::TurnOff { pad }) {
        Ok(_) => Ok(()),
        Err(Error::Refused(reason)) => Err(Failure::new(Code::CannotTurnOff, reason)),
        Err(Error::Forbidden) => Err(Failure::new(Code::ReadOnly, Error::Forbidden)),
        Err(e) => Err(e.into()),
    }
}

#[tauri::command(async)]
fn start_service() -> Answer<()> {
    match service::start() {
        Err(padtray_host::Error::System { source, .. })
            if source.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            Err(Failure::new(Code::StartRefused, source))
        }
        result => Ok(result?),
    }
}

/// Every user may read the logs. They open in the user's editor.
#[tauri::command(async)]
fn open_logs() -> Answer<()> {
    let log = paths::log_folder()?.join("service.log");
    if !log.exists() {
        return Err(Failure::new(Code::NoLog, log.display()));
    }
    shell::open(&log.to_string_lossy()).map_err(Failure::other)
}

/// The licences ask to be passed on together with the program.
#[tauri::command(async)]
fn open_licences() -> Answer<()> {
    const TEXTS: [&str; 3] = [
        include_str!("../../NOTICE"),
        include_str!("../../LICENSE"),
        include_str!("../../THIRD-PARTY-LICENSES.txt"),
    ];
    show_text(TEXTS.join("\n\n").as_bytes())
}

/// The copies that [`show_text`] made. They hold nothing secret, but they should not stay behind.
static COPIES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Called when the window has closed. An editor has read the files by then.
pub fn remove_copies() {
    for copy in COPIES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .drain(..)
    {
        // A copy that is still open stays, in the temporary folder of the user.
        let _ = fs::remove_file(copy);
    }
}

/// Opens a text in the user's editor.
fn show_text(text: &[u8]) -> Answer<()> {
    let name = format!("PadTray-{:016x}.txt", shell::random());
    let file = std::env::temp_dir().join(name);
    // A new file with a name that nobody can guess: another program cannot redirect it to somewhere else.
    fs::File::create_new(&file)
        .and_then(|mut target| target.write_all(text))
        .map_err(Failure::other)?;
    COPIES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(file.clone());
    shell::open(&file.to_string_lossy()).map_err(Failure::other)
}

/// Pages that the interface links to. Their addresses are here, so that the page cannot open anything else.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Link {
    Repository,
}

#[tauri::command(async)]
fn open_link(link: Link) -> Answer<()> {
    let address = match link {
        Link::Repository => env!("CARGO_PKG_REPOSITORY"),
    };
    shell::open(address).map_err(Failure::other)
}

/// Another process does it, because this one has to end for it.
#[tauri::command(async)]
fn uninstall(app: AppHandle) -> Answer<()> {
    let program = std::env::current_exe().map_err(Failure::other)?;
    shell::start(&program, &["--uninstall"]).map_err(Failure::other)?;
    app.exit(0);
    Ok(())
}

/// Installs, repairs or updates the driver for the Xbox mode in a process with administrator rights, which shows its own
/// progress. Returns false if the user refused the rights. The service notices the driver by itself.
#[tauri::command(async)]
fn install_driver() -> Answer<bool> {
    Ok(shell::relaunch_elevated(&[shell::INSTALL_DRIVER])?)
}

#[tauri::command(async)]
fn close(app: AppHandle) {
    app.exit(0);
}

/// The first version of PadTray in the startup programs of this user.
#[tauri::command(async)]
fn old_version() -> Option<Old> {
    old::find().map(Old::from)
}

/// Installs, or starts this program again with the rights for it. `remove_old`: the user agreed to take the first
/// version out of the startup programs and to close it, which happens after the new version is in place.
#[tauri::command(async)]
fn install(
    context: Managed<Context>,
    window: WebviewWindow,
    progress: Channel<Step>,
    remove_old: bool,
) -> Answer<Installed> {
    let app = window.app_handle();
    if !setup::is_elevated() {
        // The process with the rights may run as another account. It checks that it acts for this one.
        let account = old::current_user().filter(|_| remove_old);
        let mut arguments = vec!["--install"];
        if let Some(account) = &account {
            arguments.extend([REMOVE_OLD, account]);
        }
        let allowed = shell::relaunch_elevated(&arguments)?;
        if allowed {
            // The new process shows its own window. Closing this one takes a moment, so it is hidden first.
            let _ = window.hide();
            app.exit(0);
        }
        return Ok(Installed {
            allowed,
            old_kept: false,
            driver: None,
        });
    }
    let driver = setup::install(&mut |step| {
        // The page is gone if this fails, and the installation goes on without it.
        let _ = progress.send(step);
    })?;
    // Started with the rights already: the user agreed in this window, as this account.
    let agreed_by = match &context.start.remove_old {
        Some(account) => Some(account.clone()),
        None if remove_old => old::current_user(),
        None => None,
    };
    let old_kept = match old::settle(agreed_by.as_deref()) {
        Ok(settled) => settled == old::Settled::OtherAccount,
        Err(e) => {
            log::warn(&format!("The first version could not be removed: {e}"));
            false
        }
    };
    if let Some(installed) = setup::installed() {
        // Through Explorer, so that the settings have the ordinary rights of the user, like the tray.
        shell::open(&installed.path.to_string_lossy()).map_err(Failure::other)?;
        // Until the settings are visible, this window says that they are coming. With a message about the first
        // version or the driver it stays, so that it can be read.
        if !old_kept && driver == DriverSetup::Ready {
            let app = app.clone();
            thread::spawn(move || {
                thread::sleep(SETTINGS_APPEAR);
                app.exit(0);
            });
        }
    }
    Ok(Installed {
        allowed: true,
        old_kept,
        driver: Some(driver),
    })
}

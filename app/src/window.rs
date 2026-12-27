// SPDX-License-Identifier: Apache-2.0

//! The window with the web page, for the settings and for setup.

use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};

use padtray_host::{log, quit, setup, NAME};
use tauri::{
    webview::{Color, ScrollBarStyle},
    App, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

use crate::{commands, dialogs, shell, texts::texts, view::Start};

const LABEL: &str = "main";
/// The window appears together with its content. If the page never says that it is ready, it appears anyway.
const SHOW_LATEST: Duration = Duration::from_secs(4);

pub struct Window {
    /// Name of the window class, for [`shell::show_window`].
    pub class: &'static str,
    pub size: (f64, f64),
    pub smallest: (f64, f64),
    pub resizable: bool,
    /// Name with which other processes can bring this window to the front, see [`shell::listen_for_show`].
    pub show_request: Option<&'static str>,
}

pub const SETTINGS_SHOW: &str = "ShowSettings";

pub const SETTINGS: Window = Window {
    class: "PadTraySettings",
    size: (600.0, 820.0),
    smallest: (360.0, 360.0),
    resizable: true,
    show_request: Some(SETTINGS_SHOW),
};

/// On a small screen with strong scaling, Windows makes it smaller and the page scrolls.
pub const SETUP: Window = Window {
    class: "PadTraySetup",
    size: (500.0, 600.0),
    smallest: (320.0, 320.0),
    resizable: true,
    show_request: None,
};

/// Why the window could not be shown. Nothing was done in it.
pub enum Unavailable {
    /// WebView2 is not installed.
    NoWebView,
    Failed(String),
}

impl Unavailable {
    /// Says so in a message box.
    pub fn tell(&self) {
        match self {
            // The user has been asked, see `webview::offer`.
            Self::NoWebView => {}
            Self::Failed(reason) => dialogs::fail(texts().error_title, reason),
        }
    }
}

/// Shows the window until it is closed, and returns the exit code.
pub fn run(window: &'static Window, start: Start) -> Result<i32, Unavailable> {
    if tauri::webview_version().is_err() {
        return Err(Unavailable::NoWebView);
    }
    let folder = profile().map_err(|e| Unavailable::Failed(e.to_string()))?;
    // A failure while the window is made would otherwise end the whole process.
    let failure = Arc::new(Mutex::new(None));
    let noted = failure.clone();
    let app = commands::register(tauri::Builder::default())
        .manage(commands::Context::new(start))
        .setup(move |app| {
            if let Err(error) = build(app, window, folder) {
                *noted.lock().unwrap_or_else(PoisonError::into_inner) = Some(error.to_string());
                app.handle().exit(1);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .map_err(|e| Unavailable::Failed(e.to_string()))?;
    let code = app.run_return(|_, _| {});
    commands::remove_copies();
    let failed = failure
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    match failed {
        Some(reason) => Err(Unavailable::Failed(reason)),
        None => Ok(code),
    }
}

fn build(app: &mut App, window: &Window, profile: PathBuf) -> tauri::Result<()> {
    let created = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
        .title(NAME)
        .window_classname(window.class)
        .inner_size(window.size.0, window.size.1)
        .min_inner_size(window.smallest.0, window.smallest.1)
        .resizable(window.resizable)
        .maximizable(window.resizable)
        .prevent_overflow()
        .center()
        .visible(false)
        .data_directory(profile)
        .scroll_bar_style(ScrollBarStyle::FluentOverlay)
        // Nothing but the page that is inside the program, and no browser around it.
        .on_navigation(|url| url.host_str() == Some("tauri.localhost"))
        .browser_accelerator_keys(cfg!(debug_assertions))
        .general_autofill_enabled(false)
        .zoom_hotkeys_enabled(true)
        .disable_drag_drop_handler()
        .build()?;
    // Otherwise there is a white flash before a dark page.
    let background = match created.theme()? {
        Theme::Dark => Color(0x20, 0x20, 0x20, 0xFF),
        _ => Color(0xF3, 0xF3, 0xF3, 0xFF),
    };
    created.set_background_color(Some(background))?;
    if let Some(name) = window.show_request {
        let shown = created.clone();
        let listening = shell::listen_for_show(name, move || {
            // The window may be closing meanwhile.
            let _ = shown.unminimize();
            show(&shown);
            let _ = shown.set_focus();
        });
        if !listening {
            log::warn(
                "Another program has taken the name that brings the settings window to the front",
            );
        }
    }
    let handle = app.handle().clone();
    // Without this the setup closes the window the hard way, which works too.
    if let Err(error) = quit::on_request(move || handle.exit(0)) {
        log::warn(&format!(
            "The window cannot be closed by the setup: {error}"
        ));
    }
    thread::spawn(move || {
        thread::sleep(SHOW_LATEST);
        show(&created);
    });
    Ok(())
}

/// Shows the window if it is not visible yet.
pub fn show(window: &WebviewWindow) {
    if !window.is_visible().unwrap_or(false) {
        // The window may have been closed meanwhile.
        let _ = window.show().and_then(|()| window.set_focus());
    }
}

/// The folder in which WebView2 keeps its files: one for windows with administrator rights and one for those without, as
/// Microsoft recommends, in the local application data of the account. Both have the rights of the folder they are in: the
/// browser does not get along with a folder that is closed to the user, also when the window has administrator rights. They
/// stay, so that no window ever finds one half deleted, and the uninstallation removes them.
fn profile() -> std::io::Result<PathBuf> {
    let kind = if setup::is_elevated() {
        "setup"
    } else {
        "user"
    };
    let folder = shell::data_folder()?.join("WebView2").join(kind);
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

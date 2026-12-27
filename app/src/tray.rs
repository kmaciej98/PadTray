// SPDX-License-Identifier: Apache-2.0

//! The icon next to the clock, its menu, and the notices. It shows what the service says through its pipe; the service
//! does the work, also while no tray runs. A click on the icon opens the menu, like in the first version.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use padtray_host::{
    client::{self, Connection},
    config::{Settings, IDLE_CHOICES},
    log,
    protocol::{
        Charge, Connection as Link, Driver, Model, NoticeKind, Pad, Reply, Request, State, Xbox,
    },
    quit, service, Error,
};
use tauri::{
    image::Image,
    menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
    tray::{TrayIcon, TrayIconBuilder},
    AppHandle, RunEvent, Wry,
};
use windows::{
    core::w,
    Win32::{
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
        UI::{
            HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi},
            WindowsAndMessaging::SM_CXSMICON,
        },
    },
};

use crate::{
    icon::{self, Look},
    overlay::{self, Battery, Notice},
    shell::{self, Instance},
    texts::texts,
    window,
};

const TURN_OFF: &str = "turn-off";
const IDLE_NEVER: &str = "idle-never";
const XBOX: &str = "xbox";
const SETTINGS: &str = "settings";
const CLOSE: &str = "close";
/// The idle time grows, and the size of the icon changes with the scale of the screen.
const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
/// Before the tray tries the service again.
const RETRY: Duration = Duration::from_secs(3);
/// Windows shows at most this much of a tooltip.
const MAX_TOOLTIP: usize = 127;

/// The items of the menu that change. The lines at the top, one for each pad, are made again when their number changes.
struct Items {
    lines: Vec<MenuItem<Wry>>,
    turn_off: MenuItem<Wry>,
    idle: Submenu<Wry>,
    idle_choices: Vec<(Option<u16>, CheckMenuItem<Wry>)>,
    xbox: CheckMenuItem<Wry>,
}

/// The tray and what it shows.
struct Shown {
    app: AppHandle,
    tray: TrayIcon,
    items: Items,
    /// The look of the icon and its size.
    icon: Option<(Look, u32)>,
}

/// What the service said last. `None` while it does not run.
type Latest = Arc<Mutex<Option<State>>>;

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Shows the icon until the user closes it. Does nothing if there already is one in this session.
pub fn run() -> tauri::Result<()> {
    let Some(_instance) = Instance::claim("tray") else {
        return Ok(());
    };
    // Windows sometimes leaves out services with automatic start after a fast startup, and with "Start with Windows"
    // turned off it does not start the service at all. Every user may start it.
    thread::spawn(service::start);
    let latest: Latest = Arc::new(Mutex::new(None));
    let app = tauri::Builder::default()
        .setup({
            let latest = latest.clone();
            move |app| {
                let items = items(app.handle(), 1)?;
                let tray = TrayIconBuilder::new()
                    .icon(image(Look::Off, icon_size()))
                    .tooltip(texts().not_running)
                    .menu(&menu(app.handle(), &items)?)
                    .show_menu_on_left_click(true)
                    .on_menu_event({
                        let latest = latest.clone();
                        move |app, event| on_menu(app, &event, &latest)
                    })
                    .build(app)?;
                let shown = Arc::new(Mutex::new(Shown {
                    app: app.handle().clone(),
                    tray,
                    items,
                    icon: None,
                }));
                refresh(&mut lock(&shown), None);
                watch(shown, latest);
                let handle = app.handle().clone();
                // Without this the setup closes the tray the hard way, which works too.
                if let Err(error) = quit::on_request(move || handle.exit(0)) {
                    log::warn(&format!("The tray cannot be closed by the setup: {error}"));
                }
                Ok(())
            }
        })
        .build(tauri::generate_context!())?;
    app.run(|_, event| {
        // There are no windows, and that is no reason to end.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    Ok(())
}

fn items(app: &AppHandle, lines: usize) -> tauri::Result<Items> {
    let t = texts();
    let mut idle_choices = Vec::new();
    for minutes in IDLE_CHOICES.map(Some).into_iter().chain([None]) {
        let (id, text) = match minutes {
            Some(minutes) => (format!("idle-{minutes}"), (t.minutes)(minutes)),
            None => (IDLE_NEVER.to_owned(), t.never.to_owned()),
        };
        idle_choices.push((
            minutes,
            CheckMenuItem::with_id(app, id, text, true, false, None::<&str>)?,
        ));
    }
    let choices: Vec<&dyn IsMenuItem<Wry>> =
        idle_choices.iter().map(|(_, item)| item as _).collect();
    let idle = Submenu::with_id_and_items(app, "idle", t.turn_off_after, true, &choices)?;
    let lines = (0..lines.max(1))
        .map(|line| MenuItem::with_id(app, format!("line-{line}"), "", false, None::<&str>))
        .collect::<tauri::Result<_>>()?;
    Ok(Items {
        lines,
        turn_off: MenuItem::with_id(app, TURN_OFF, (t.turn_off_now)(1), false, None::<&str>)?,
        idle,
        idle_choices,
        xbox: CheckMenuItem::with_id(app, XBOX, t.xbox_mode, true, false, None::<&str>)?,
    })
}

fn menu(app: &AppHandle, items: &Items) -> tauri::Result<Menu<Wry>> {
    let t = texts();
    let separator = PredefinedMenuItem::separator(app)?;
    let separator_2 = PredefinedMenuItem::separator(app)?;
    let settings = MenuItem::with_id(app, SETTINGS, t.settings, true, None::<&str>)?;
    let close = MenuItem::with_id(app, CLOSE, t.close, true, None::<&str>)?;
    let mut all: Vec<&dyn IsMenuItem<Wry>> = items.lines.iter().map(|line| line as _).collect();
    all.extend::<[&dyn IsMenuItem<Wry>; 7]>([
        &separator,
        &items.turn_off,
        &items.idle,
        &items.xbox,
        &separator_2,
        &settings,
        &close,
    ]);
    Menu::with_items(app, &all)
}

/// Keeps a connection to the service, shows what it says, and connects again when it is gone.
fn watch(shown: Arc<Mutex<Shown>>, latest: Latest) {
    {
        let (shown, latest) = (shown.clone(), latest.clone());
        thread::spawn(move || loop {
            thread::sleep(REFRESH_INTERVAL);
            let state = lock(&latest).clone();
            refresh(&mut lock(&shown), state.as_ref());
        });
    }
    thread::spawn(move || {
        // Said once, not every few seconds while it lasts.
        let mut last_problem = String::new();
        loop {
            let error = match Connection::open() {
                Ok(connection) => connection.watch(|reply| match reply {
                    Reply::State { state } => {
                        refresh(&mut lock(&shown), Some(&state));
                        *lock(&latest) = Some(state);
                    }
                    Reply::Notice { notice } => {
                        overlay::show(notice_for(notice.kind, notice.percent))
                    }
                    Reply::Done | Reply::Failed { .. } | Reply::Forbidden => {}
                }),
                Err(e) => e,
            };
            let problem = error.to_string();
            if !matches!(error, Error::NoService) && problem != last_problem {
                log::warn(&format!("The tray lost the service: {problem}"));
            }
            last_problem = problem;
            *lock(&latest) = None;
            refresh(&mut lock(&shown), None);
            thread::sleep(RETRY);
            // It may have been stopped for an update and not started again, or "Start with Windows" is off.
            let _ = service::start();
        }
    });
}

/// Updates icon, tooltip and menu.
fn refresh(shown: &mut Shown, state: Option<&State>) {
    let (look, size) = (look(state), icon_size());
    if shown.icon != Some((look, size)) {
        // Fails only while the program ends.
        let _ = shown.tray.set_icon(Some(image(look, size)));
        shown.icon = Some((look, size));
    }
    let t = texts();
    let lines = lines(state);
    let tooltip: String = lines.join("\n").chars().take(MAX_TOOLTIP).collect();
    let _ = shown.tray.set_tooltip(Some(tooltip));
    if lines.len() != shown.items.lines.len() {
        // Only when pads come or go, so that an open menu does not close every second.
        let rebuilt = items(&shown.app, lines.len())
            .and_then(|items| menu(&shown.app, &items).map(|menu| (items, menu)));
        if let Ok((items, menu)) = rebuilt {
            if shown.tray.set_menu(Some(menu)).is_ok() {
                shown.items = items;
            }
        }
    }
    let items = &shown.items;
    for (item, line) in items.lines.iter().zip(&lines) {
        let _ = item.set_text(line);
    }
    let may_change = state.is_some() && client::may_change();
    let can_turn_off = state.map_or(0, |s| s.pads.iter().filter(|pad| pad.can_turn_off).count());
    let _ = items.turn_off.set_text((t.turn_off_now)(can_turn_off));
    let _ = items.turn_off.set_enabled(may_change && can_turn_off > 0);
    let _ = items.idle.set_enabled(may_change);
    let _ = items.xbox.set_enabled(may_change);
    if let Some(state) = state {
        for (minutes, item) in &items.idle_choices {
            let _ = item.set_checked(*minutes == state.settings.idle_minutes);
        }
        let _ = items.xbox.set_checked(state.settings.xbox_mode);
    }
}

/// The lines at the top of the menu, which are also the tooltip: one for each pad that is on, then what keeps the Xbox
/// mode from working.
fn lines(state: Option<&State>) -> Vec<String> {
    let t = texts();
    let Some(state) = state else {
        return vec![t.not_running.to_owned()];
    };
    let names = names(&state.pads);
    let mut lines: Vec<String> = state
        .pads
        .iter()
        .zip(&names)
        .filter(|(pad, _)| pad.online)
        .map(|(pad, name)| line(pad, name))
        .collect();
    if lines.is_empty() {
        lines.push(t.no_pad.to_owned());
    }
    if state.settings.xbox_mode {
        match state.xbox_driver {
            Driver::Missing => lines.push(t.driver_missing.to_owned()),
            Driver::Broken { .. } => lines.push(t.driver_broken.to_owned()),
            Driver::Installed { .. } => {}
        }
    }
    if !client::may_change() {
        lines[0] += &format!(" ({})", t.read_only);
    }
    lines
}

/// Names that tell pads of the same model apart: "DualSense 1", "DualSense 2".
fn names(pads: &[Pad]) -> Vec<String> {
    pads.iter()
        .map(|pad| {
            let name = model_name(pad.model);
            let same: Vec<_> = pads
                .iter()
                .filter(|other| other.model == pad.model)
                .collect();
            match same.iter().position(|other| other.number == pad.number) {
                Some(position) if same.len() > 1 => format!("{name} {}", position + 1),
                _ => name.to_owned(),
            }
        })
        .collect()
}

fn model_name(model: Model) -> &'static str {
    match model {
        Model::DualSense => "DualSense",
        Model::DualSenseEdge => "DualSense Edge",
    }
}

fn line(pad: &Pad, name: &str) -> String {
    let t = texts();
    let level = match (pad.battery, pad.connection) {
        (Some(percent), _) => format!("{percent}%"),
        (None, Link::Bluetooth) => t.battery_unknown.to_owned(),
        (None, Link::Usb) => "USB".to_owned(),
    };
    let mut text = format!("{name}: {level}");
    match pad.charge {
        Charge::Charging => text += &format!(", {}", t.charging),
        Charge::Full => text += &format!(", {}", t.charged),
        Charge::Discharging if pad.connection == Link::Bluetooth => {
            text += &format!(" · {}", (t.idle)(pad.idle_seconds / 60));
        }
        Charge::Discharging => {}
    }
    if matches!(pad.xbox, Xbox::Failed { .. }) {
        text += &format!(" · {}", t.xbox_failed);
    }
    text
}

/// The pad the icon shows: of those that are on, the one with the least battery.
fn main_pad(state: &State) -> Option<&Pad> {
    let online = state.pads.iter().filter(|pad| pad.online);
    online.min_by_key(|pad| pad.battery.map_or(u16::MAX, u16::from))
}

fn look(state: Option<&State>) -> Look {
    let pad = state.and_then(main_pad);
    pad.map_or(Look::Off, |pad| Look::On(pad.battery))
}

fn icon_size() -> u32 {
    // SAFETY: Has no requirements.
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
    u32::try_from(size).unwrap_or(16).max(16)
}

fn image(look: Look, size: u32) -> Image<'static> {
    Image::new_owned(icon::draw(size, look), size, size)
}

/// Whether windows are light. The taskbar has its own setting.
pub fn light_apps() -> bool {
    let mut value = 0_u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: The key and value names are constants, and `value` has the size given.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(&mut size),
        )
    };
    result.is_ok() && value == 1
}

pub fn notice_for(kind: NoticeKind, percent: Option<u8>) -> Notice {
    let t = texts();
    let (title, text, percent, charging) = match kind {
        NoticeKind::Charging => (
            t.notice_charging,
            percent.map_or_else(String::new, t.notice_level),
            percent,
            true,
        ),
        NoticeKind::Charged => (
            t.notice_charged,
            t.notice_charged_text.to_owned(),
            Some(100),
            true,
        ),
        NoticeKind::Low => {
            let percent = percent.unwrap_or(25);
            (t.notice_low, (t.notice_left)(percent), Some(percent), false)
        }
        NoticeKind::Critical => {
            let percent = percent.unwrap_or(5);
            (
                t.notice_critical,
                (t.notice_connect)(percent),
                Some(percent),
                false,
            )
        }
    };
    Notice {
        title: title.to_owned(),
        text,
        battery: percent.map(|percent| Battery { percent, charging }),
        alert: matches!(kind, NoticeKind::Low | NoticeKind::Critical),
    }
}

fn on_menu(app: &AppHandle, event: &MenuEvent, latest: &Latest) {
    let id = event.id().as_ref().to_owned();
    match id.as_str() {
        SETTINGS => open_settings(),
        CLOSE => app.exit(0),
        TURN_OFF => {
            thread::spawn(|| {
                if client::ask(&Request::TurnOff { pad: None }).is_err() {
                    overlay::show(Notice {
                        title: texts().notice_not_turned_off.to_owned(),
                        text: String::new(),
                        battery: None,
                        alert: true,
                    });
                }
            });
        }
        XBOX => {
            let Some(state) = lock(latest).clone() else {
                return;
            };
            let xbox_mode = !state.settings.xbox_mode;
            change(Settings {
                xbox_mode,
                ..state.settings
            });
            // The window says why it cannot work and installs the driver.
            if xbox_mode && !matches!(state.xbox_driver, Driver::Installed { .. }) {
                open_settings();
            }
        }
        _ => {
            let Some(state) = lock(latest).clone() else {
                return;
            };
            let minutes = match id.strip_prefix("idle-") {
                Some("never") => None,
                Some(number) => match number.parse() {
                    Ok(minutes) => Some(minutes),
                    Err(_) => return,
                },
                None => return,
            };
            change(Settings {
                idle_minutes: minutes,
                ..state.settings
            });
        }
    }
}

/// The service answers with the new state, and the watch shows it.
fn change(settings: Settings) {
    thread::spawn(move || {
        if let Err(e) = client::ask(&Request::SetSettings { settings }) {
            log::warn(&format!("The settings could not be changed: {e}"));
        }
    });
}

fn open_settings() {
    // An open settings window comes to the front by itself when asked.
    if shell::ask_to_show(window::SETTINGS_SHOW) {
        return;
    }
    let started = std::env::current_exe().and_then(|exe| shell::start(&exe, &["--settings"]));
    if let Err(e) = started {
        log::warn(&format!("The settings could not be opened: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(number: u32, battery: Option<u8>, online: bool) -> Pad {
        Pad {
            number,
            model: Model::DualSense,
            connection: Link::Bluetooth,
            online,
            battery,
            charge: Charge::Discharging,
            idle_seconds: 0,
            can_turn_off: online,
            xbox: Xbox::Off,
        }
    }

    fn state(pads: Vec<Pad>) -> State {
        State {
            pads,
            settings: Settings::default(),
            start_with_windows: true,
            xbox_driver: Driver::Missing,
        }
    }

    /// The marker of a session that may only look, which depends on where the tests run.
    fn plain(line: &str) -> &str {
        line.split(" (").next().unwrap()
    }

    #[test]
    fn the_icon_shows_the_emptiest_pad_that_is_on() {
        let state = state(vec![
            pad(1, Some(55), true),
            pad(2, Some(5), false),
            pad(3, None, true),
            pad(4, Some(25), true),
        ]);
        assert_eq!(main_pad(&state).unwrap().number, 4);
        assert_eq!(look(Some(&state)), Look::On(Some(25)));
        assert_eq!(
            look(Some(&self::state(vec![pad(1, None, true)]))),
            Look::On(None)
        );
        assert_eq!(
            look(Some(&self::state(vec![pad(1, Some(5), false)]))),
            Look::Off
        );
        assert_eq!(look(None), Look::Off);
    }

    #[test]
    fn every_pad_that_is_on_has_a_line() {
        let mut edge = pad(3, Some(85), true);
        edge.model = Model::DualSenseEdge;
        let state = state(vec![
            pad(1, Some(55), true),
            pad(2, Some(5), false),
            edge,
            pad(4, None, true),
        ]);
        let lines = lines(Some(&state));
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(
            plain(&lines[0]).starts_with("DualSense 1: 55%"),
            "{lines:?}"
        );
        assert!(lines[1].starts_with("DualSense Edge: 85%"), "{lines:?}");
        assert!(lines[2].starts_with("DualSense 3: "), "{lines:?}");
    }

    #[test]
    fn texts_of_the_lines() {
        let mut usb = pad(1, None, true);
        usb.connection = Link::Usb;
        assert_eq!(line(&usb, "DualSense"), "DualSense: USB");
        let mut charging = pad(1, Some(45), true);
        charging.charge = Charge::Charging;
        assert!(line(&charging, "DualSense").starts_with("DualSense: 45%, "));
        let mut failed = pad(1, Some(45), true);
        failed.xbox = Xbox::Failed {
            reason: "busy".into(),
        };
        assert!(line(&failed, "DualSense").ends_with(texts().xbox_failed));
    }

    #[test]
    fn the_driver_is_mentioned_only_in_the_xbox_mode() {
        let mut state = state(Vec::new());
        assert_eq!(lines(Some(&state)).len(), 1);
        state.settings.xbox_mode = true;
        assert_eq!(lines(Some(&state)).len(), 2);
        state.xbox_driver = Driver::Installed {
            version: None,
            outdated: true,
        };
        assert_eq!(lines(Some(&state)).len(), 1);
    }

    #[test]
    fn notices_say_what_matters() {
        let critical = notice_for(NoticeKind::Critical, Some(5));
        assert!(critical.alert && critical.text.contains("5%"));
        assert_eq!(
            critical.battery.map(|b| (b.percent, b.charging)),
            Some((5, false))
        );
        let charged = notice_for(NoticeKind::Charged, None);
        assert!(!charged.alert);
        assert_eq!(
            charged.battery.map(|b| (b.percent, b.charging)),
            Some((100, true))
        );
        let unknown = notice_for(NoticeKind::Charging, None);
        assert!(unknown.battery.is_none() && unknown.text.is_empty());
    }
}

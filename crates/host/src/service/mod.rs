// SPDX-License-Identifier: Apache-2.0

//! The Windows service. It owns the pads, also before anybody has logged on, and talks to the trays through its pipe.

pub(crate) mod core;
mod hardware;
pub(crate) mod hub;
mod server;

use std::{
    ffi::c_void,
    sync::{
        mpsc::{self, Sender},
        Mutex, OnceLock, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::{BOOL, PWSTR},
    Win32::{
        Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR},
        System::Console::SetConsoleCtrlHandler,
        System::Services::{
            RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
            SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
            SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
            SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
            SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
        },
    },
};

use self::{
    core::Core,
    hub::{ClientEvent, Event, Host},
    server::Server,
};
use crate::{
    client,
    config::Settings,
    error::Context,
    log, paths,
    protocol::{Reply, Request, Xbox, PIPE},
    setup,
    status::ServiceState,
    win::{self, process, scm, scm::Service, security},
    Error, Result, NAME, VERSION,
};

/// Our own control code. Windows leaves 128 to 255 to the services.
const CONTROL_START_TRAY: u32 = 129;
/// The setup is going to change the driver for the Xbox mode, which it cannot while the service uses it.
const CONTROL_LEAVE_DRIVER: u32 = 130;
const CONTROL_DRIVER_CHANGED: u32 = 131;
/// The controllers have to be set up completely before they can go.
const LEAVE_DRIVER_TIMEOUT: Duration = Duration::from_secs(25);
/// What Windows should expect at most. Stopping includes detaching the Xbox controllers.
const START_HINT: Duration = Duration::from_secs(15);
const STOP_HINT: Duration = Duration::from_secs(15);
/// Any number but zero, so that Windows starts the service again.
const EXIT_FAILURE: u32 = 1;

/// Runs the service. Only Windows can start it like this.
pub fn run() -> Result<()> {
    let mut name: Vec<u16> = NAME.encode_utf16().chain([0]).collect();
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: The table ends with an empty entry and lives until the service has ended, when the call returns.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.context("starting as a service")
}

/// Runs what the service runs in this process, with the log on the console, until Ctrl+C. For trying the program out
/// without installing it, see `examples/console.rs`.
pub fn run_in_console() -> Result<()> {
    log::to_console();
    log::info!("Version {VERSION} started in the console. Ctrl+C ends it.");
    let (sender, events) = mpsc::channel();
    let _ = EVENTS.set(Mutex::new(sender.clone()));
    // SAFETY: The handler is a function, so it is always there.
    unsafe { SetConsoleCtrlHandler(Some(console_handler), true) }
        .context("listening for Ctrl+C")?;
    let hardware = hardware::Pads::start(sender.clone())?;
    let settings = Settings::load().unwrap_or_default();
    let server = start_server(sender)?;
    let core = hub::run(
        Core::new(hardware, settings),
        &events,
        &mut ConsoleHost(settings),
    );
    // Clients get their answer at once, instead of waiting while the Xbox controllers are detached.
    drop(server);
    drop(core);
    Ok(())
}

/// Starts the service if it does not run. Every logged-on user may do that. Does not wait until it runs.
pub fn start() -> Result<()> {
    scm::required(Service::for_start()?)?.start()
}

/// Lets the service start the tray for the user who is logged on, with their ordinary rights, which an administrator
/// process cannot easily give up.
pub(crate) fn start_tray() -> Result<()> {
    let service = scm::required(Service::for_control()?)?;
    let deadline = Instant::now() + START_HINT;
    while service.status()?.state == ServiceState::Starting && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
    }
    service.control(CONTROL_START_TRAY)
}

/// While this lives, a running service has no Xbox controllers and does not touch their driver.
pub(crate) struct DriverLeft(());

/// Unplugs the Xbox controllers of the service and waits for that, so that their driver can be changed.
pub(crate) fn leave_driver() -> Result<DriverLeft> {
    if let Some(service) = Service::for_control()? {
        service.control(CONTROL_LEAVE_DRIVER)?;
    }
    let left = DriverLeft(());
    let deadline = Instant::now() + LEAVE_DRIVER_TIMEOUT;
    while Instant::now() < deadline {
        // The hub takes one thing after the other, so this answer comes after the control code.
        let busy = match client::ask(&Request::Get {}) {
            Ok(Reply::State { state }) => state
                .pads
                .iter()
                .any(|pad| matches!(pad.xbox, Xbox::Starting | Xbox::On { .. })),
            // It does not run.
            _ => break,
        };
        // Also after the last one: unplugging takes a moment longer than the state says.
        thread::sleep(Duration::from_secs(1));
        if !busy {
            break;
        }
    }
    Ok(left)
}

impl Drop for DriverLeft {
    fn drop(&mut self) {
        let told = Service::for_control().and_then(|service| match service {
            Some(service) => service.control(CONTROL_DRIVER_CHANGED),
            None => Ok(()),
        });
        if let Err(e) = told {
            log::warning!("The service will use the driver again later: {e}");
        }
    }
}

/// What Windows knows about this service.
struct ServiceHandle(SERVICE_STATUS_HANDLE);

// SAFETY: The handle is only a number for SetServiceStatus, which can be called from every thread.
unsafe impl Send for ServiceHandle {}
// SAFETY: As above.
unsafe impl Sync for ServiceHandle {}

static HANDLE: OnceLock<ServiceHandle> = OnceLock::new();
/// For the control handler. A `Sender` is not `Sync` in every version of the standard library, hence the lock.
static EVENTS: OnceLock<Mutex<Sender<Event>>> = OnceLock::new();

fn report(state: SERVICE_STATUS_CURRENT_STATE, exit_code: u32, hint: Duration) {
    let Some(handle) = HANDLE.get() else { return };
    let accepted = if state == SERVICE_RUNNING {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
    } else {
        0
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: accepted,
        dwWin32ExitCode: exit_code,
        dwWaitHint: hint.as_millis() as u32,
        ..Default::default()
    };
    // SAFETY: The handle is valid until the process ends, the structure for the call.
    if let Err(e) = unsafe { SetServiceStatus(handle.0, &status) } {
        log::error!("Windows does not take the state of the service: {e}");
    }
}

/// Called by Windows in a new thread.
unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let (sender, events) = mpsc::channel();
    // Windows calls this once per process.
    let _ = EVENTS.set(Mutex::new(sender.clone()));
    // SAFETY: The name is valid for the call and the handler is a function, so it is always there.
    let handle =
        unsafe { RegisterServiceCtrlHandlerExW(&win::wide(NAME), Some(control_handler), None) };
    let Ok(handle) = handle else { return };
    let _ = HANDLE.set(ServiceHandle(handle));
    report(SERVICE_START_PENDING, 0, START_HINT);

    log::log_panics();
    let result = prepare().and_then(|settings| {
        log::info!("Version {VERSION} started");
        let hardware = hardware::Pads::start(sender.clone())?;
        let server = start_server(sender)?;
        report(SERVICE_RUNNING, 0, Duration::ZERO);
        let core = hub::run(Core::new(hardware, settings), &events, &mut ThisPc);
        // Clients get their answer at once, instead of waiting while the Xbox controllers are detached.
        drop(server);
        drop(core);
        Ok(())
    });
    let exit_code = match result {
        Ok(()) => {
            log::info!("Stopped");
            0
        }
        Err(e) => {
            log::error!("The service cannot start: {e}");
            EXIT_FAILURE
        }
    };
    report(SERVICE_STOPPED, exit_code, Duration::ZERO);
}

fn prepare() -> Result<Settings> {
    security::prepare_data_folder()?;
    log::to_file("service")?;
    Ok(Settings::load().unwrap_or_else(|e| {
        log::warning!("The settings are replaced with the defaults: {e}");
        Settings::default()
    }))
}

fn start_server(events: Sender<Event>) -> Result<Server> {
    let events = Mutex::new(events);
    Server::start(PIPE, server::RIGHTS, move |event: ClientEvent| {
        let events = events.lock().unwrap_or_else(PoisonError::into_inner);
        events.send(Event::Client(event)).is_ok()
    })
}

/// Called by Windows in a thread of its own for Ctrl+C and when the console closes. The Xbox controllers are detached
/// before the process ends.
unsafe extern "system" fn console_handler(_: u32) -> BOOL {
    if let Some(events) = EVENTS.get() {
        let _ = events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Event::Stop);
    }
    true.into()
}

/// Called by Windows. Must return quickly, so it only passes on what happened.
unsafe extern "system" fn control_handler(
    control: u32,
    _: u32,
    _: *mut c_void,
    _: *mut c_void,
) -> u32 {
    let event = match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report(SERVICE_STOP_PENDING, 0, STOP_HINT);
            Some(Event::Stop)
        }
        CONTROL_START_TRAY => Some(Event::StartTray),
        CONTROL_LEAVE_DRIVER => Some(Event::LeaveDriver),
        CONTROL_DRIVER_CHANGED => Some(Event::DriverChanged),
        SERVICE_CONTROL_INTERROGATE => None,
        _ => return ERROR_CALL_NOT_IMPLEMENTED.0,
    };
    if let (Some(event), Some(events)) = (event, EVENTS.get()) {
        // Nobody listens any more when the service is stopping.
        let _ = events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(event);
    }
    NO_ERROR.0
}

/// Windows, as the hub sees it.
struct ThisPc;

impl Host for ThisPc {
    fn save(&mut self, settings: &Settings) -> Result<()> {
        settings.save()
    }

    fn start_with_windows(&mut self) -> bool {
        setup::start_with_windows()
    }

    fn set_start_with_windows(&mut self, on: bool) -> Result<()> {
        setup::set_start_with_windows(on)
    }

    fn start_tray(&mut self) {
        if let Err(e) = start_tray_here() {
            log::warning!("The tray does not start: {e}");
        }
    }
}

fn start_tray_here() -> Result<()> {
    let session =
        process::active_session().ok_or_else(|| Error::Other("there is no session".into()))?;
    let exe = paths::installed_exe()?;
    process::start_as_user(session, &exe, &win::command_line(&exe, &["--tray"]))?
        .map(drop)
        .ok_or_else(|| Error::Other("nobody is logged on".into()))
}

/// The console has no service to start with Windows and keeps the settings only while it runs, unless it may write them.
struct ConsoleHost(Settings);

impl Host for ConsoleHost {
    fn save(&mut self, settings: &Settings) -> Result<()> {
        self.0 = *settings;
        if let Err(e) = settings.save() {
            log::info!("The settings are kept only until the end: {e}");
        }
        Ok(())
    }

    fn start_with_windows(&mut self) -> bool {
        false
    }

    fn set_start_with_windows(&mut self, _: bool) -> Result<()> {
        Err(Error::Other("not installed".into()))
    }

    fn start_tray(&mut self) {}
}

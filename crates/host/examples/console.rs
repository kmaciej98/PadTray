// SPDX-License-Identifier: Apache-2.0

//! Runs the service in a console window instead of as a Windows service, with its log on the screen: for trying PadTray
//! out without installing it. The tray and the settings window of a development build connect to it as long as the
//! service is not installed.
//!
//! `cargo run -p padtray-host --example console`. The Xbox mode needs the driver ViGEmBus. Ctrl+C ends it and detaches
//! the Xbox controllers.

fn main() -> std::process::ExitCode {
    padtray_host::harden_process();
    match padtray_host::service::run_in_console() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

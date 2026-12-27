// SPDX-License-Identifier: Apache-2.0

//! The Windows side of PadTray.
//!
//! - [`service`] owns the pads: battery, notices, turning them off, the Xbox mode. It runs as a Windows service.
//! - [`client`] is how the tray and the settings window talk to it, through the messages in [`protocol`].
//! - [`config`] holds the settings, which only the service reads and writes.
//! - [`setup`] installs, updates and removes the program.

pub mod client;
pub mod config;
mod error;
pub mod log;
pub mod paths;
pub mod protocol;
pub mod quit;
pub mod service;
pub mod setup;
pub mod status;
mod win;

pub use error::Error;
pub use win::harden_process;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// The name people see.
pub const NAME: &str = "PadTray";
pub const PUBLISHER: &str = "kmaciej98";
/// Set by the build (`build.ps1 -Version`). The version in Cargo.toml stays 0.0.0, which stands for a build without a number.
pub const VERSION: &str = match option_env!("PADTRAY_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
/// What a build without a version calls itself.
pub const NO_VERSION: &str = "0.0.0";

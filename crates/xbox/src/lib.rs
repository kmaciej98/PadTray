// SPDX-License-Identifier: Apache-2.0
//! A virtual wired Xbox 360 controller for games that know only Xbox pads.
//!
//! The driver ViGEmBus adds the controller to Windows, which then loads its own Xbox 360 driver for it, so every XInput
//! game sees an Xbox pad. [`VirtualPad::attach`] plugs one in, [`VirtualPad::update`] sends the pad's state, [`map`] turns
//! a DualSense's controls into it, and rumble and the player number come back through the callback given to `attach`.
//!
//! `bus` is everything that knows ViGEmBus. Another driver would only need another `bus`. docs/xbox.md explains the
//! driver's requests and where every number comes from.

mod bus;
mod map;
mod state;
mod version;
mod virtual_pad;

pub use bus::{driver_status, DriverStatus};
pub use map::map;
pub use state::{button, Output, XboxInput};
pub use version::Version;
pub use virtual_pad::VirtualPad;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the driver ViGEmBus is not installed")]
    DriverMissing,
    #[error("the driver ViGEmBus does not work: {0}")]
    DriverBroken(String),
    #[error("too many virtual controllers are plugged in already")]
    TooManyControllers,
    #[error("Windows did not get the Xbox controller ready: {0}")]
    NotReady(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

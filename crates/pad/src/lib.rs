// SPDX-License-Identifier: Apache-2.0
//! The PlayStation 5 DualSense and DualSense Edge on Windows.
//!
//! [`watch`] finds the pads over USB and Bluetooth, keeps a reader thread for each and reports what happens through
//! one callback: a pad was added or removed, its battery or activity changed ([`PadState`]), its controls moved
//! ([`Input`]). The [`Watcher`] it returns sends rumble and player lights and switches a pad between shared and
//! exclusive access. [`turn_off`] switches a Bluetooth pad off by disconnecting it.
//!
//! Everything that interprets bytes is pure and lives in [`report`], [`output`] and [`notices`]; the rest is the thin
//! Windows layer around it.

mod bluetooth;
mod crc;
mod hid;
pub mod notices;
pub mod output;
mod queue;
pub mod report;
mod tracker;
mod watch;

use std::time::Instant;

pub use bluetooth::turn_off;
pub use hid::raise_priority;
pub use output::RumbleMode;
pub use report::{Buttons, Charge, Input};
pub use watch::{watch, PadEvent, Watcher};

/// Sony's USB vendor id.
pub const VENDOR_SONY: u16 = 0x054C;
/// Product id of the DualSense.
pub const PRODUCT_DUALSENSE: u16 = 0x0CE6;
/// Product id of the DualSense Edge.
pub const PRODUCT_DUALSENSE_EDGE: u16 = 0x0DF2;

/// A pad as long as it stays in the system. A pad that is removed and comes back gets a new id; switching between
/// shared and exclusive access keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PadId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    DualSense,
    DualSenseEdge,
}

impl Model {
    /// The model of a Sony product id, if it is one of the two pads.
    pub fn from_product(product: u16) -> Option<Model> {
        match product {
            PRODUCT_DUALSENSE => Some(Model::DualSense),
            PRODUCT_DUALSENSE_EDGE => Some(Model::DualSenseEdge),
            _ => None,
        }
    }

    /// The name Sony uses, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Model::DualSense => "DualSense",
            Model::DualSenseEdge => "DualSense Edge",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transport {
    Usb,
    Bluetooth,
}

/// What is known about a pad apart from its changing state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadInfo {
    pub id: PadId,
    pub model: Model,
    pub transport: Transport,
    /// The pad's Bluetooth address, most significant byte first as Windows shows it. Over Bluetooth it comes from the
    /// device's serial number or feature report 0x09; over USB from feature report 0x09, once the pad has answered.
    /// The same pad connected by cable and Bluetooth at once has the same address twice.
    pub mac: Option<[u8; 6]>,
    /// True while PadTray holds the pad without sharing, so that games cannot open it. False if it was not asked
    /// to, or if another program had the pad open already (see [`Watcher::set_exclusive`]).
    pub exclusive: bool,
}

/// The changing state of a pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadState {
    /// Battery level in percent, as the pad reports it in steps of 10 (5, 15, ... 95, 100). None until the pad has
    /// sent a report that contains it: over Bluetooth only the full reports do.
    pub battery: Option<u8>,
    pub charge: Charge,
    /// The last time a stick or trigger moved noticeably or a button changed. Starts at the moment the pad came on.
    pub last_activity: Instant,
    /// False while the pad sends no reports, which is what a pad switched off with the PS button does while it stays
    /// in the device list. Set after 3 seconds without a report.
    pub online: bool,
    /// The controls as of the last report.
    pub input: Input,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{what} failed (Windows error {code})")]
    Os { what: &'static str, code: u32 },
    #[error("no such pad")]
    UnknownPad,
    #[error("another program has the pad open, so it cannot be opened exclusively")]
    InUse,
    #[error("the pad did not answer in time")]
    Timeout,
    #[error("no Bluetooth adapter")]
    NoBluetooth,
    #[error("the pad is not connected over Bluetooth")]
    NotBluetooth,
    #[error("the pad's report is shorter than expected")]
    ShortReport,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

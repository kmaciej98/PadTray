// SPDX-License-Identifier: Apache-2.0

//! What the web page sees. The counterpart is `ui/src/backend.ts`.

use std::path::PathBuf;

use padtray_host::{
    protocol::State,
    setup::{old::OldVersion, DriverSetup},
    status::ServiceState,
};
use serde::Serialize;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Setup,
    Settings,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Start {
    pub mode: Mode,
    pub language: &'static str,
    pub version: &'static str,
    /// The version that is installed on this PC.
    pub installed: Option<String>,
    /// There already are administrator rights: install without asking again.
    pub install_now: bool,
    /// With [`Self::install_now`]: the account of the user who agreed to remove the first version, see
    /// `setup::old::settle`. The page only learns whether there is one.
    #[serde(serialize_with = "is_some")]
    pub remove_old: Option<String>,
}

fn is_some<S: serde::Serializer>(value: &Option<String>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bool(value.is_some())
}

/// The answer of the installation.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    /// False if the user refused administrator rights.
    pub allowed: bool,
    /// The user agreed to remove the first version, but the rights came from another account, which cannot reach it.
    pub old_kept: bool,
    /// How the driver for the Xbox mode went. `None` if nothing was installed.
    pub driver: Option<DriverSetup>,
}

/// The service and what it says.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub service: ServiceState,
    /// `None` while the service does not run or does not answer.
    pub state: Option<State>,
    /// Why the service did not answer, when it runs. In English.
    pub error: Option<String>,
    /// This window is not at the screen of the PC, and has no administrator rights: the service takes no changes.
    pub read_only: bool,
}

/// The first version of PadTray, see `setup::old`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Old {
    pub path: PathBuf,
    pub running: bool,
}

impl From<OldVersion> for Old {
    fn from(old: OldVersion) -> Self {
        Self {
            path: old.exe,
            running: old.running,
        }
    }
}

// SPDX-License-Identifier: Apache-2.0

use std::fmt::Display;

use padtray_host::setup::SetupError;
use serde::Serialize;

/// Errors that the page can explain. Its texts are in `ui/src/texts.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Code {
    /// The service does not run.
    NotRunning,
    NotAllowed,
    /// The service takes changes only from the user at the screen of the PC, or from an administrator.
    ReadOnly,
    /// Windows did not let this user start the service.
    StartRefused,
    /// There is no log yet.
    NoLog,
    /// No pad that could be turned off is on.
    CannotTurnOff,
    SetupBroken,
    /// An older service of this program is still being removed by Windows.
    ServiceBeingRemoved,
    /// The setup file was replaced or moved while it ran with administrator rights.
    SetupFileChanged,
    Other,
}

/// What a command answers to the page when it fails.
#[derive(Debug, Serialize)]
pub struct Failure {
    code: Code,
    /// For somebody who can read it, in English.
    detail: Option<String>,
}

impl Failure {
    pub fn new(code: Code, detail: impl Display) -> Self {
        Self {
            code,
            detail: Some(detail.to_string()),
        }
    }

    pub fn other(detail: impl Display) -> Self {
        Self::new(Code::Other, detail)
    }
}

impl From<padtray_host::Error> for Failure {
    fn from(error: padtray_host::Error) -> Self {
        let code = match &error {
            padtray_host::Error::NoService => Code::NotRunning,
            padtray_host::Error::Forbidden => Code::ReadOnly,
            padtray_host::Error::ServiceBeingRemoved => Code::ServiceBeingRemoved,
            padtray_host::Error::System { source, .. }
                if source.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                Code::NotAllowed
            }
            _ => Code::Other,
        };
        Self::new(code, error)
    }
}

impl From<SetupError> for Failure {
    fn from(error: SetupError) -> Self {
        let code = match &error {
            SetupError::NotElevated => Code::NotAllowed,
            SetupError::Failed {
                cause: padtray_host::Error::ServiceBeingRemoved,
                ..
            } => Code::ServiceBeingRemoved,
            SetupError::Failed {
                cause: padtray_host::Error::SetupFileChanged,
                ..
            } => Code::SetupFileChanged,
            SetupError::Failed { undone: false, .. } => Code::SetupBroken,
            SetupError::Failed { .. } => Code::Other,
        };
        Self::new(code, error)
    }
}

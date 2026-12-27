// SPDX-License-Identifier: Apache-2.0

//! Whether the service is there and runs. Every user may ask.

use serde::{Deserialize, Serialize};

use crate::win::scm::Service;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    NotInstalled,
    Stopped,
    Starting,
    Running,
    Stopping,
}

/// The state of the service and its process, 0 if it does not run. Cheap enough to be called every second.
pub fn service() -> (ServiceState, u32) {
    match Service::for_query() {
        Ok(None) => (ServiceState::NotInstalled, 0),
        Ok(Some(service)) => service
            .status()
            .map_or((ServiceState::Stopped, 0), |s| (s.state, s.process)),
        Err(_) => (ServiceState::Stopped, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asking_never_fails() {
        // Installed or not, it has to work for every user.
        let (state, process) = service();
        if process != 0 {
            assert_ne!(state, ServiceState::NotInstalled);
        }
    }
}

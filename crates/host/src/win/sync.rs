// SPDX-License-Identifier: Apache-2.0

//! Events, and waiting for them.

use std::{os::windows::io::OwnedHandle, time::Duration};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE},
    },
};

use super::{own, raw};
use crate::{error::Context, Result};

/// Stays signalled until it is reset.
pub struct Event(OwnedHandle);

impl Event {
    pub fn new() -> Result<Self> {
        // SAFETY: No pointers are passed.
        let handle = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .context("creating an event")?;
        // SAFETY: The handle is new and nobody else has it.
        Ok(Self(unsafe { own(handle) }))
    }

    pub fn set(&self) {
        // SAFETY: The handle is valid. Cannot fail for an event of our own.
        let _ = unsafe { SetEvent(raw(&self.0)) };
    }

    pub fn is_set(&self) -> bool {
        wait_any(&[&self.0], Some(Duration::ZERO)).is_some()
    }

    pub fn handle(&self) -> &OwnedHandle {
        &self.0
    }
}

/// Waits for the first of some handles. Returns its position, or `None` when the time is over.
pub fn wait_any(handles: &[&OwnedHandle], timeout: Option<Duration>) -> Option<usize> {
    let handles: Vec<HANDLE> = handles.iter().map(|h| raw(h)).collect();
    let milliseconds = timeout.map_or(INFINITE, |t| {
        u32::try_from(t.as_millis()).unwrap_or(INFINITE - 1)
    });
    // SAFETY: The handles are valid, because their owners are borrowed.
    let result = unsafe { WaitForMultipleObjects(&handles, false, milliseconds) };
    let position = result.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    (position < handles.len()).then_some(position)
}

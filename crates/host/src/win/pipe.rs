// SPDX-License-Identifier: Apache-2.0

//! Named pipes between the processes of this program. Every write arrives as one message.
//!
//! Reading and writing at the same time from two threads needs overlapped I/O: with the ordinary kind a waiting read would
//! block the writes.

use std::{
    io::{self, ErrorKind},
    os::windows::io::OwnedHandle,
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
            INVALID_HANDLE_VALUE,
        },
        Security::{
            CheckTokenMembership, CreateWellKnownSid, RevertToSelf, WinBuiltinAdministratorsSid,
            PSID, TOKEN_QUERY,
        },
        Storage::FileSystem::{
            CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES,
            FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ,
            FILE_SHARE_MODE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, OPEN_EXISTING,
            PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
        },
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientSessionId,
                GetNamedPipeServerProcessId, ImpersonateNamedPipeClient, SetNamedPipeHandleState,
                WaitNamedPipeW, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_MESSAGE,
            },
            Threading::{GetCurrentThread, OpenThreadToken},
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    },
};

use super::{
    own, raw,
    security::SecurityDescriptor,
    sync::{wait_any, Event},
    wide,
};
use crate::{error::Context, Error, Result, NAME};

/// Longer than any message between our processes. A longer one fails to be read, which ends the connection.
pub const MAX_MESSAGE: usize = 64 * 1024;
const BUFFER: u32 = 16 * 1024;
/// More clients at once than there are sessions with a tray and a settings window.
const MAX_INSTANCES: u32 = 32;

/// What a client asks for: to read and to write messages, but not to create instances of the pipe. That needs
/// `FILE_APPEND_DATA`, which `GENERIC_WRITE` would include.
pub const CLIENT_ACCESS: u32 = FILE_GENERIC_READ.0 | FILE_WRITE_DATA.0 | FILE_WRITE_ATTRIBUTES.0;

pub struct Pipe {
    handle: OwnedHandle,
}

impl Pipe {
    /// Creates an instance of a pipe for one client. `rights` (SDDL) says who may connect. The `first` instance must be
    /// ours: if somebody else has made a pipe with this name before, it fails. Further instances need the right to
    /// create them, which only the owner has.
    pub fn create(name: &str, rights: &str, first: bool) -> Result<Self> {
        let descriptor = SecurityDescriptor::parse(rights)?;
        let attributes = descriptor.attributes();
        let path = pipe_path(name)?;
        let first = if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            FILE_FLAGS_AND_ATTRIBUTES(0)
        };
        // SAFETY: The path and the attributes are valid for the call.
        let handle = unsafe {
            CreateNamedPipeW(
                &path,
                PIPE_ACCESS_DUPLEX | first | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_INSTANCES,
                BUFFER,
                BUFFER,
                0,
                Some(&attributes),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error()).context("creating the pipe");
        }
        // SAFETY: The handle is new and nobody else has it.
        Ok(Self {
            handle: unsafe { own(handle) },
        })
    }

    /// Waits for a client. Gives up when `cancel` is signalled.
    pub fn accept(&self, cancel: &OwnedHandle, timeout: Duration) -> Result<()> {
        self.transfer(cancel, timeout, |overlapped| {
            // SAFETY: `transfer` keeps the structure alive until the operation has ended.
            match unsafe { ConnectNamedPipe(raw(&self.handle), Some(overlapped)) } {
                // The client was faster. The event does not get signalled then, so there must be no waiting.
                Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Started::Finished,
                other => other.into(),
            }
        })
        .context("waiting for a client")?;
        Ok(())
    }

    /// The Windows session of the client, for a pipe from [`Self::create`].
    pub fn client_session(&self) -> Result<u32> {
        let mut session = 0;
        // SAFETY: The handle is a connected pipe, `session` is for the result.
        unsafe { GetNamedPipeClientSessionId(raw(&self.handle), &mut session) }
            .context("finding the session of the other process")?;
        Ok(session)
    }

    /// Whether the client is an administrator with the full rights, for a pipe from [`Self::create`]. Windows tells only
    /// after a message from the client was read. False if it cannot be told.
    pub fn client_is_admin(&self) -> bool {
        // SAFETY: The handle is a connected pipe. The thread acts as the client only until RevertToSelf below, and the
        // client allowed identification only, so nothing can be done as the client meanwhile.
        if unsafe { ImpersonateNamedPipeClient(raw(&self.handle)) }.is_err() {
            return false;
        }
        let mut token = HANDLE::default();
        // SAFETY: Has no requirements; `token` is for the result. With "as self" the service's own rights open it.
        let opened = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token) };
        // SAFETY: Ends the impersonation of this thread. It cannot fail while the thread impersonates.
        if unsafe { RevertToSelf() }.is_err() {
            // A thread that might still act as the client must not go on.
            std::process::abort();
        }
        if opened.is_err() {
            return false;
        }
        // SAFETY: The handle is new and nobody else has it.
        let token = unsafe { own(token) };
        let mut sid = [0_u64; 16];
        let mut size = size_of_val(&sid) as u32;
        let sid = PSID(sid.as_mut_ptr().cast());
        // SAFETY: The buffer has `size` bytes and the alignment that a SID needs.
        if unsafe { CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(sid), &mut size) }
            .is_err()
        {
            return false;
        }
        let mut member = windows::core::BOOL::default();
        // SAFETY: The token is an impersonation token of the client and the SID lives in the buffer above.
        let checked = unsafe { CheckTokenMembership(Some(raw(&token)), sid, &mut member) };
        checked.is_ok() && member.as_bool()
    }

    /// The process that made the pipe, for a pipe from [`Self::connect`].
    pub fn server_process(&self) -> Result<u32> {
        let mut id = 0;
        // SAFETY: The handle is a connected pipe, `id` is for the result.
        unsafe { GetNamedPipeServerProcessId(raw(&self.handle), &mut id) }
            .context("identifying the other process")?;
        Ok(id)
    }

    /// Connects to a pipe from [`Self::create`], waiting up to `timeout` while all its instances are busy. Fails at once
    /// if nobody has made the pipe, see [`is_missing`].
    pub fn connect(name: &str, timeout: Duration) -> Result<Self> {
        let path = pipe_path(name)?;
        let deadline = Instant::now() + timeout;
        loop {
            match Self::open(&path) {
                Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(e).context("connecting to the pipe");
                    }
                    let milliseconds = u32::try_from(left.as_millis()).unwrap_or(u32::MAX).max(1);
                    // SAFETY: The path is valid for the call. A failure is noticed by the next attempt.
                    if !unsafe { WaitNamedPipeW(&path, milliseconds) }.as_bool() {
                        // The free instance may have been taken in between; a short pause avoids spinning.
                        thread::sleep(Duration::from_millis(10));
                    }
                }
                result => return result.context("connecting to the pipe"),
            }
        }
    }

    fn open(path: &HSTRING) -> windows::core::Result<Self> {
        // The other side may learn who we are, but not act as us.
        let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
        // SAFETY: The path is valid for the call.
        let handle = unsafe {
            CreateFileW(
                path,
                CLIENT_ACCESS,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                flags,
                None,
            )
        }?;
        // SAFETY: The handle is new and nobody else has it.
        let handle = unsafe { own(handle) };
        // SAFETY: The handle is a pipe and the mode is valid for the call.
        unsafe { SetNamedPipeHandleState(raw(&handle), Some(&PIPE_READMODE_MESSAGE), None, None) }?;
        Ok(Self { handle })
    }

    /// Waits for the next message. `cancel` ends the waiting with [`ErrorKind::Interrupted`].
    #[cfg(test)]
    pub fn read(&self, cancel: &OwnedHandle) -> io::Result<Vec<u8>> {
        self.read_until(cancel, Duration::MAX)
    }

    /// Like [`Self::read`], but gives up with [`ErrorKind::TimedOut`].
    pub fn read_until(&self, cancel: &OwnedHandle, timeout: Duration) -> io::Result<Vec<u8>> {
        let mut buffer = vec![0; MAX_MESSAGE];
        let length = self.transfer(cancel, timeout, |overlapped| {
            // SAFETY: `transfer` returns only after the operation has ended, so buffer and structure live long enough.
            unsafe { ReadFile(raw(&self.handle), Some(&mut buffer), None, Some(overlapped)) }.into()
        })?;
        buffer.truncate(length);
        Ok(buffer)
    }

    /// Sends one message. Fails if the other side does not make room for it in time.
    pub fn write(&self, message: &[u8], cancel: &OwnedHandle, timeout: Duration) -> io::Result<()> {
        self.transfer(cancel, timeout, |overlapped| {
            // SAFETY: As in `read`.
            unsafe { WriteFile(raw(&self.handle), Some(message), None, Some(overlapped)) }.into()
        })?;
        Ok(())
    }

    /// Runs one overlapped operation and returns the number of bytes. In every case the operation has ended afterwards.
    fn transfer(
        &self,
        cancel: &OwnedHandle,
        timeout: Duration,
        start: impl FnOnce(*mut OVERLAPPED) -> Started,
    ) -> io::Result<usize> {
        let done = Event::new().map_err(io::Error::other)?;
        let mut overlapped = OVERLAPPED {
            hEvent: raw(done.handle()),
            ..Default::default()
        };
        let overlapped = std::ptr::from_mut(&mut overlapped);
        match start(overlapped) {
            Started::Finished => return Ok(0),
            Started::Failed(e) => return Err(e),
            Started::Pending => {}
        }
        let timeout = (timeout != Duration::MAX).then_some(timeout);
        let stopped = match wait_any(&[done.handle(), cancel], timeout) {
            Some(0) => None,
            Some(_) => Some(ErrorKind::Interrupted),
            None => Some(ErrorKind::TimedOut),
        };
        if stopped.is_some() {
            // SAFETY: Handle and structure are valid. Fails if the operation has ended in the meantime.
            let _ = unsafe { CancelIoEx(raw(&self.handle), Some(overlapped)) };
        }
        let mut bytes = 0;
        // SAFETY: As above. Waits until Windows does not use the structure and the buffer any more.
        let result =
            unsafe { GetOverlappedResult(raw(&self.handle), overlapped, &mut bytes, true) };
        match (result, stopped) {
            // It may have succeeded just before it was cancelled.
            (Ok(()), _) => Ok(bytes as usize),
            (Err(_), Some(reason)) => Err(reason.into()),
            (Err(e), None) => Err(e.into()),
        }
    }
}

enum Started {
    /// Nothing is running, the structure is not in use.
    Finished,
    Failed(io::Error),
    Pending,
}

impl From<windows::core::Result<()>> for Started {
    fn from(result: windows::core::Result<()>) -> Self {
        match result {
            // Success is also reported through the event.
            Ok(()) => Self::Pending,
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => Self::Pending,
            Err(e) => Self::Failed(e.into()),
        }
    }
}

/// Whether connecting failed because nobody has made the pipe.
pub fn is_missing(error: &Error) -> bool {
    error.windows_code() == Some(ERROR_FILE_NOT_FOUND.0)
}

fn pipe_path(name: &str) -> Result<HSTRING> {
    // It must not be able to name anything but a pipe of ours.
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(Error::Other("not a name of a pipe".into()));
    }
    Ok(wide(format!(r"\\.\pipe\{NAME}.{name}")))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::win::random_hex;

    /// The user who runs the tests.
    pub const OWNER: &str = "D:P(A;;GA;;;OW)(A;;GA;;;SY)";
    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn messages_in_both_directions_at_once() {
        let name = random_hex(16);
        let never = Event::new().unwrap();
        let server = Pipe::create(&name, OWNER, true).unwrap();
        assert!(
            Pipe::create(&name, OWNER, true).is_err(),
            "the first is ours"
        );
        let client = Pipe::connect(&name, SECOND).unwrap();
        server.accept(never.handle(), SECOND).unwrap();
        assert_eq!(client.server_process().unwrap(), std::process::id());
        assert_eq!(
            server.client_session().unwrap(),
            crate::win::process::session_of(std::process::id()).unwrap()
        );
        std::thread::scope(|scope| {
            // Waits while the same handle is used for writing.
            let reader = scope.spawn(|| client.read(never.handle()).unwrap());
            std::thread::sleep(Duration::from_millis(50));
            client
                .write(b"from the client", never.handle(), SECOND)
                .unwrap();
            assert_eq!(server.read(never.handle()).unwrap(), b"from the client");
            // The tests may run with full administrator rights or without them, and either is right.
            assert_eq!(server.client_is_admin(), crate::win::process::is_elevated());
            server.write(b"one", never.handle(), SECOND).unwrap();
            server.write(b"two", never.handle(), SECOND).unwrap();
            assert_eq!(reader.join().unwrap(), b"one");
        });
        assert_eq!(client.read(never.handle()).unwrap(), b"two");
        drop(server);
        assert!(client.read(never.handle()).is_err());
    }

    #[test]
    fn several_clients() {
        let name = random_hex(16);
        let never = Event::new().unwrap();
        let first = Pipe::create(&name, OWNER, true).unwrap();
        let second = Pipe::create(&name, OWNER, false).unwrap();
        let a = Pipe::connect(&name, SECOND).unwrap();
        let b = Pipe::connect(&name, SECOND).unwrap();
        first.accept(never.handle(), SECOND).unwrap();
        second.accept(never.handle(), SECOND).unwrap();
        a.write(b"a", never.handle(), SECOND).unwrap();
        b.write(b"b", never.handle(), SECOND).unwrap();
        assert_eq!(first.read(never.handle()).unwrap(), b"a");
        assert_eq!(second.read(never.handle()).unwrap(), b"b");
        // Both instances are taken: a third client waits and then gives up.
        let Err(busy) = Pipe::connect(&name, Duration::from_millis(50)) else {
            panic!("connected to a busy pipe");
        };
        assert_eq!(busy.windows_code(), Some(ERROR_PIPE_BUSY.0));
    }

    #[test]
    fn missing_pipes_are_recognised() {
        let Err(error) = Pipe::connect(&random_hex(16), SECOND) else {
            panic!("connected to nothing");
        };
        assert!(is_missing(&error));
    }

    #[test]
    fn waiting_can_be_cancelled_or_time_out() {
        let (cancel, never) = (Event::new().unwrap(), Event::new().unwrap());
        let name = random_hex(16);
        let server = Pipe::create(&name, OWNER, true).unwrap();
        assert!(server
            .accept(never.handle(), Duration::from_millis(20))
            .is_err());
        let client = Pipe::connect(&name, SECOND).unwrap();
        server.accept(never.handle(), SECOND).unwrap();
        assert_eq!(
            client
                .read_until(never.handle(), Duration::from_millis(20))
                .unwrap_err()
                .kind(),
            ErrorKind::TimedOut
        );
        cancel.set();
        assert_eq!(
            client.read(cancel.handle()).unwrap_err().kind(),
            ErrorKind::Interrupted
        );
    }

    #[test]
    fn messages_that_are_too_long_fail() {
        let never = Event::new().unwrap();
        let name = random_hex(16);
        let server = Pipe::create(&name, OWNER, true).unwrap();
        let client = Pipe::connect(&name, SECOND).unwrap();
        server.accept(never.handle(), SECOND).unwrap();
        let long = vec![b'x'; MAX_MESSAGE + 1];
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _ = client.write(&long, never.handle(), SECOND);
            });
            assert!(server.read(never.handle()).is_err());
        });
    }

    #[test]
    fn only_names_of_our_pipes() {
        for bad in ["", "..", r"..\other", "a b", "x/y"] {
            assert!(pipe_path(bad).is_err());
        }
        assert!(pipe_path("service").is_ok());
    }
}

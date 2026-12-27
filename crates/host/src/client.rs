// SPDX-License-Identifier: Apache-2.0

//! The side of the tray and the settings window: they ask the service through its pipe.

use std::{io::ErrorKind, time::Duration};

use crate::{
    error::Context,
    protocol::{Reply, Request, PIPE},
    status::{self, ServiceState},
    win::{
        pipe::{self, Pipe},
        process,
        sync::Event,
    },
    Error, Result,
};

/// A service that does not answer within this time hangs.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// It sends the state at least every few seconds while it is watched.
const WATCH_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Connection {
    pipe: Pipe,
    /// Never signalled: nothing cancels the waiting except the time.
    never: Event,
}

impl Connection {
    /// Connects to the service. Fails with [`Error::NoService`] if it does not run.
    pub fn open() -> Result<Self> {
        Self::open_named(PIPE, true)
    }

    fn open_named(name: &str, check_server: bool) -> Result<Self> {
        let pipe = match Pipe::connect(name, CONNECT_TIMEOUT) {
            Err(e) if pipe::is_missing(&e) => return Err(Error::NoService),
            result => result?,
        };
        if check_server {
            check(pipe.server_process()?)?;
        }
        Ok(Self {
            pipe,
            never: Event::new()?,
        })
    }

    /// Sends a request and waits for its answer. [`Reply::Failed`] becomes [`Error::Refused`], [`Reply::Forbidden`]
    /// [`Error::Forbidden`].
    pub fn ask(&self, request: &Request) -> Result<Reply> {
        self.send(request)?;
        match self.receive(ANSWER_TIMEOUT)? {
            Reply::Failed { reason } => Err(Error::Refused(reason)),
            Reply::Forbidden => Err(Error::Forbidden),
            reply => Ok(reply),
        }
    }

    /// Asks the service to send the state and the notices until the connection ends. Each of them goes to `received`,
    /// and this returns only with an error: when the service has stopped or hangs.
    pub fn watch(self, mut received: impl FnMut(Reply)) -> Error {
        if let Err(e) = self.send(&Request::Watch {}) {
            return e;
        }
        loop {
            match self.receive(WATCH_TIMEOUT) {
                Ok(reply) => received(reply),
                Err(e) => return e,
            }
        }
    }

    fn send(&self, request: &Request) -> Result<()> {
        let message = serde_json::to_vec(request).map_err(|e| Error::Other(e.to_string()))?;
        self.pipe
            .write(&message, self.never.handle(), WRITE_TIMEOUT)
            .context("asking the service")
    }

    fn receive(&self, timeout: Duration) -> Result<Reply> {
        let message = match self.pipe.read_until(self.never.handle(), timeout) {
            // The service has ended the connection: it stops.
            Err(e) if e.kind() == ErrorKind::BrokenPipe => return Err(Error::NoService),
            result => result.context("waiting for the service")?,
        };
        Reply::decode(&message).map_err(|e| Error::Other(format!("the service answered: {e}")))
    }
}

/// Whether the service takes changes from this process: it is at the screen of the PC, or has the full rights of an
/// administrator. Other sessions may only look.
pub fn may_change() -> bool {
    let here = process::session_of(std::process::id()).ok();
    process::is_elevated() || (here.is_some() && here == process::active_session())
}

/// Sends one request on a connection of its own.
pub fn ask(request: &Request) -> Result<Reply> {
    Connection::open()?.ask(request)
}

/// Every user may create a pipe of any name, also before the service. One that does not belong to the service is
/// refused, unless the service is not installed at all, which is the case while the program is developed.
fn check(server: u32) -> Result<()> {
    match status::service() {
        (ServiceState::NotInstalled, _) => Ok(()),
        (_, process) if process == server => Ok(()),
        _ => Err(Error::Other(
            "another program pretends to be the service".into(),
        )),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::win::{pipe::tests::OWNER, random_hex};

    /// A client for a pipe of a test, which no service made.
    pub fn connect(name: &str) -> Connection {
        Connection::open_named(name, false).unwrap()
    }

    #[test]
    fn a_missing_service_is_recognised() {
        assert!(matches!(
            Connection::open_named(&random_hex(16), false),
            Err(Error::NoService)
        ));
    }

    #[test]
    fn answers_and_refusals() {
        let name = random_hex(16);
        let never = Event::new().unwrap();
        let server = Pipe::create(&name, OWNER, true).unwrap();
        let client = connect(&name);
        server.accept(never.handle(), CONNECT_TIMEOUT).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let request = server.read(never.handle()).unwrap();
                assert_eq!(Request::decode(&request), Ok(Request::Get {}));
                let failed = Reply::Failed {
                    reason: "busy".into(),
                };
                server
                    .write(&failed.encode(), never.handle(), WRITE_TIMEOUT)
                    .unwrap();
                server.read(never.handle()).unwrap();
                server
                    .write(b"nonsense", never.handle(), WRITE_TIMEOUT)
                    .unwrap();
                server.read(never.handle()).unwrap();
                drop(server);
            });
            assert!(matches!(client.ask(&Request::Get {}), Err(Error::Refused(r)) if r == "busy"));
            assert!(matches!(client.ask(&Request::Get {}), Err(Error::Other(_))));
            assert!(matches!(
                client.watch(|_: Reply| panic!("nothing is sent")),
                Error::NoService
            ));
        });
    }

    #[test]
    fn foreign_pipes_are_refused_when_the_service_is_installed() {
        // On a PC with the service installed, a server that is not its process must be refused.
        let installed = status::service().0 != ServiceState::NotInstalled;
        assert_eq!(check(u32::MAX).is_ok(), !installed);
    }
}

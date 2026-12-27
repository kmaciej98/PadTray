// SPDX-License-Identifier: Apache-2.0

//! The pipe through which the tray and the settings window talk to the service.
//!
//! Every interactive user may connect and see the state: nothing in it is secret. Only the user at the screen of this
//! PC (the active console session) and administrators may change something; other sessions, for example of a user who
//! was switched away from, get read-only answers. What arrives is checked by `protocol`; anything that is not a valid
//! request ends the connection, and so does a client that says nothing for too long.

use std::{
    collections::{HashMap, VecDeque},
    io::ErrorKind,
    sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::hub::ClientEvent;
use crate::{
    error::Context,
    log,
    protocol::{Reply, Request},
    win::{
        pipe::Pipe,
        process,
        sync::{wait_any, Event},
    },
    Result,
};

/// SYSTEM and the owner, which is the service, everything. Interactive users may read and write messages, but not create
/// instances of the pipe (see `pipe::CLIENT_ACCESS`). Remote clients are refused by the pipe itself.
pub const RIGHTS: &str = "D:P(A;;GA;;;SY)(A;;GA;;;OW)(A;;0x12018b;;;IU)";
/// Trays and settings windows of all sessions.
const MAX_CLIENTS: usize = 32;
/// A tray, a settings window and a few questions of the window at once. More from one session would only lock out the
/// others.
const MAX_PER_SESSION: usize = 6;
/// The first request must come this soon after connecting. Shorter in the tests, which wait for it.
const FIRST_REQUEST: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 10_000 });
/// A connection that only asks is closed after this long without a question.
const IDLE: Duration = Duration::from_millis(if cfg!(test) { 600 } else { 60_000 });
/// Changes one connection may make within [`CHANGE_WINDOW`].
const MAX_CHANGES: usize = 20;
const CHANGE_WINDOW: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// A client that does not read for this long hangs and is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Messages a watcher may fall behind before it is dropped.
const WATCH_BACKLOG: usize = 64;
/// Before the pipe is created again after it failed.
const RETRY: Duration = Duration::from_secs(5);
/// The same kind of complaint about clients is logged at most this often.
const LOG_PAUSE: Duration = Duration::from_secs(60);
/// What a client sent is quoted in the log up to this length.
const MAX_QUOTE: usize = 200;

pub struct Server {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on the pipe `name` until dropped. Each request goes to `send`, which returns false when nobody takes it
    /// any more. If somebody else has made a pipe of this name, it is tried again every few seconds, and everything else
    /// of the service works meanwhile.
    pub fn start(
        name: &str,
        rights: &'static str,
        send: impl Fn(ClientEvent) -> bool + Send + Sync + 'static,
    ) -> Result<Self> {
        let stop = Arc::new(Event::new()?);
        // Only the first instance proves that the pipe is ours. While one of ours is open, nobody else can make one.
        // It is made here already, so that clients can connect as soon as this returns.
        let first = Pipe::create(name, rights, true)
            .inspect_err(|e| {
                log::error!("The pipe for the tray cannot be created, trying again: {e}")
            })
            .ok();
        let (name, stopped) = (name.to_owned(), stop.clone());
        let send: Arc<Deliver> = Arc::new(send);
        let thread = thread::Builder::new()
            .name("pipe".into())
            .spawn(move || listen(first, &name, rights, &stopped, &send))
            .context("starting a thread")?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            // A panic there is in the log already.
            let _ = thread.join();
        }
    }
}

type Deliver = dyn Fn(ClientEvent) -> bool + Send + Sync;

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    // Counters and times only: a panic elsewhere leaves them usable.
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Says something about clients now and then, so that a client that misbehaves cannot fill the log.
#[derive(Default)]
struct Quiet(Mutex<HashMap<&'static str, Instant>>);

impl Quiet {
    fn allows(&self, kind: &'static str) -> bool {
        let mut said = lock(&self.0);
        let now = Instant::now();
        if said
            .get(kind)
            .is_some_and(|at| now.duration_since(*at) < LOG_PAUSE)
        {
            return false;
        }
        said.insert(kind, now);
        true
    }
}

/// Connections by session. A [`Slot`] counts one while it lives.
#[derive(Default)]
struct Clients(Mutex<HashMap<u32, usize>>);

impl Clients {
    fn take(self: &Arc<Self>, session: u32) -> Option<Slot> {
        let mut counts = lock(&self.0);
        let total: usize = counts.values().sum();
        let mine = counts.entry(session).or_default();
        if total >= MAX_CLIENTS || *mine >= MAX_PER_SESSION {
            return None;
        }
        *mine += 1;
        Some(Slot {
            clients: self.clone(),
            session,
        })
    }
}

/// Gives the place back however the connection ends, also by a panic or when its thread cannot start.
struct Slot {
    clients: Arc<Clients>,
    session: u32,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut counts = lock(&self.clients.0);
        if let Some(count) = counts.get_mut(&self.session) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.session);
            }
        }
    }
}

/// Whether a client may change something: the user at the screen of this PC, or an administrator.
fn may_change(session: u32, active: Option<u32>, admin: bool) -> bool {
    admin || active == Some(session)
}

fn listen(
    mut next: Option<Pipe>,
    name: &str,
    rights: &'static str,
    stop: &Arc<Event>,
    send: &Arc<Deliver>,
) {
    let clients = Arc::new(Clients::default());
    let quiet = Arc::new(Quiet::default());
    // Until the first instance is ours.
    let mut first = next.is_none();
    loop {
        let pipe = match next
            .take()
            .map_or_else(|| Pipe::create(name, rights, first), Ok)
        {
            Ok(pipe) => pipe,
            Err(e) => {
                if quiet.allows("create") {
                    log::error!("The pipe for the tray cannot be created, trying again: {e}");
                }
                if wait_any(&[stop.handle()], Some(RETRY)).is_some() {
                    return;
                }
                continue;
            }
        };
        if first {
            log::info!("The pipe for the tray is ready");
            first = false;
        }
        match pipe.accept(stop.handle(), Duration::MAX) {
            Ok(()) => {}
            Err(_) if stop.is_set() => return,
            Err(e) => {
                if quiet.allows("accept") {
                    log::warning!("A client could not connect: {e}");
                }
                continue;
            }
        }
        // The next instance is there before this one is handed on, so that a client never finds none. If it cannot be
        // made now, the loop tries again.
        next = Pipe::create(name, rights, false).ok();
        let session = match pipe.client_session() {
            Ok(session) => session,
            Err(e) => {
                if quiet.allows("session") {
                    log::warning!("A client was refused: {e}");
                }
                continue;
            }
        };
        let Some(slot) = clients.take(session) else {
            if quiet.allows("full") {
                log::warning!("Too many clients, some from session {session}, are refused");
            }
            continue;
        };
        let (stop, send, quiet) = (stop.clone(), send.clone(), quiet.clone());
        let started = thread::Builder::new().name("client".into()).spawn(move || {
            let _slot = slot;
            serve(&pipe, session, &stop, &*send, &quiet);
        });
        if let Err(e) = started {
            log::error!("No thread for a client: {e}");
        }
    }
}

/// The end of a message from a client, for the log.
fn quote(text: &str) -> &str {
    match text.char_indices().nth(MAX_QUOTE) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

/// Answers the requests of one client until it disconnects, sends something wrong or says nothing for too long.
fn serve(pipe: &Pipe, session: u32, stop: &Event, send: &Deliver, quiet: &Quiet) {
    let mut allowed = None;
    let mut changes = VecDeque::new();
    loop {
        let timeout = if allowed.is_none() {
            FIRST_REQUEST
        } else {
            IDLE
        };
        let message = match pipe.read_until(stop.handle(), timeout) {
            Ok(message) => message,
            // It has closed the connection, or the service stops.
            Err(e) if matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::Interrupted) => return,
            Err(e) if e.kind() == ErrorKind::TimedOut => return,
            Err(e) => {
                if quiet.allows("unreadable") {
                    log::warning!("A client in session {session} sent something unreadable: {e}");
                }
                return;
            }
        };
        // A message and the stop may come together; the stop wins.
        if stop.is_set() {
            return;
        }
        let request = match Request::decode(&message) {
            Ok(request) => request,
            Err(e) => {
                if quiet.allows("wrong") {
                    log::warning!(
                        "A client in session {session} sent a wrong request: {}",
                        quote(&e)
                    );
                }
                return;
            }
        };
        // Windows tells who the client is only after it has sent something.
        let allowed = *allowed.get_or_insert_with(|| {
            may_change(session, process::active_session(), pipe.client_is_admin())
        });
        if request == (Request::Watch {}) {
            let (sender, watched) = mpsc::sync_channel(WATCH_BACKLOG);
            if send(ClientEvent::Watch(sender)) {
                // Ends when the hub drops the sender or the client stops reading.
                for reply in watched {
                    // A write that fits into the pipe's buffer finishes at once, without looking at `stop`.
                    if stop.is_set()
                        || pipe
                            .write(&reply.encode(), stop.handle(), WRITE_TIMEOUT)
                            .is_err()
                    {
                        break;
                    }
                }
            }
            return;
        }
        let changing = !matches!(request, Request::Get {});
        let reply = if changing && !allowed {
            if quiet.allows("forbidden") {
                log::info!(
                    "A change from session {session}, which is not at the screen, was refused"
                );
            }
            Reply::Forbidden
        } else if changing && too_many(&mut changes, Instant::now()) {
            Reply::Failed {
                reason: "too many changes at once".into(),
            }
        } else {
            let (sender, answered) = mpsc::sync_channel(1);
            if send(ClientEvent::Request(request, session, sender)) {
                answered
                    .recv_timeout(ANSWER_TIMEOUT)
                    .unwrap_or(Reply::Failed {
                        reason: "the service is busy".into(),
                    })
            } else {
                Reply::Failed {
                    reason: "the service is stopping".into(),
                }
            }
        };
        if pipe
            .write(&reply.encode(), stop.handle(), WRITE_TIMEOUT)
            .is_err()
        {
            return;
        }
    }
}

/// Notes a change and says whether there were too many of them lately.
fn too_many(changes: &mut VecDeque<Instant>, now: Instant) -> bool {
    while changes
        .front()
        .is_some_and(|at| now.duration_since(*at) >= CHANGE_WINDOW)
    {
        changes.pop_front();
    }
    if changes.len() >= MAX_CHANGES {
        return true;
    }
    changes.push_back(now);
    false
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::{
        client::tests::connect,
        config::Settings,
        protocol::Request,
        service::hub::{self, Event as HubEvent},
        win::{pipe::tests::OWNER, random_hex},
        Error,
    };

    /// A hub and a server on a pipe of the test.
    fn service() -> (String, Server, mpsc::Sender<HubEvent>) {
        let (hub, _thread) = hub::tests::start(Settings::default());
        let name = random_hex(16);
        let sender = std::sync::Mutex::new(hub.clone());
        let server = Server::start(&name, OWNER, move |event| {
            sender.lock().unwrap().send(HubEvent::Client(event)).is_ok()
        })
        .unwrap();
        (name, server, hub)
    }

    #[test]
    fn clients_ask_and_watch() {
        let (name, server, _hub) = service();
        let client = connect(&name);
        let Reply::State { state } = client.ask(&Request::Get {}).unwrap() else {
            panic!()
        };
        assert_eq!(state.settings, Settings::default());
        // The same connection can ask again. Whether it may change things depends on where the tests run.
        assert!(matches!(
            client.ask(&Request::TurnOff { pad: Some(3) }),
            Err(Error::Refused(_) | Error::Forbidden)
        ));
        let (seen, replies) = mpsc::channel();
        let watcher = connect(&name);
        let watch = thread::spawn(move || watcher.watch(|reply| drop(seen.send(reply))));
        assert!(matches!(
            replies.recv_timeout(ANSWER_TIMEOUT),
            Ok(Reply::State { .. })
        ));
        drop(server);
        assert!(matches!(watch.join().unwrap(), Error::NoService));
    }

    #[test]
    fn wrong_requests_end_the_connection() {
        let (name, _server, _hub) = service();
        let pipe = Pipe::connect(&name, Duration::from_secs(1)).unwrap();
        let never = Event::new().unwrap();
        pipe.write(
            br#"{"type":"get","extra":1}"#,
            never.handle(),
            WRITE_TIMEOUT,
        )
        .unwrap();
        assert_eq!(
            pipe.read(never.handle()).unwrap_err().kind(),
            ErrorKind::BrokenPipe
        );
        // Others are still served.
        assert!(connect(&name).ask(&Request::Get {}).is_ok());
    }

    #[test]
    fn many_clients_at_once() {
        let (name, _server, _hub) = service();
        let started = Instant::now();
        thread::scope(|scope| {
            for _ in 0..MAX_PER_SESSION {
                scope.spawn(|| {
                    let client = connect(&name);
                    for _ in 0..20 {
                        client.ask(&Request::Get {}).unwrap();
                    }
                });
            }
        });
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn stopping_ends_all_connections() {
        let (name, server, _hub) = service();
        let client = connect(&name);
        client.ask(&Request::Get {}).unwrap();
        drop(server);
        assert!(client.ask(&Request::Get {}).is_err());
    }

    #[test]
    fn one_session_cannot_take_every_connection() {
        let (name, _server, _hub) = service();
        let clients: Vec<_> = (0..MAX_PER_SESSION).map(|_| connect(&name)).collect();
        for client in &clients {
            client.ask(&Request::Get {}).unwrap();
        }
        let one_more = connect(&name);
        assert!(one_more.ask(&Request::Get {}).is_err());
        drop(clients);
        // The places are given back.
        let started = Instant::now();
        while connect(&name).ask(&Request::Get {}).is_err() {
            assert!(started.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn silent_clients_are_dropped() {
        let (name, _server, _hub) = service();
        let never = Event::new().unwrap();
        let silent = Pipe::connect(&name, Duration::from_secs(1)).unwrap();
        let started = Instant::now();
        assert_eq!(
            silent.read(never.handle()).unwrap_err().kind(),
            ErrorKind::BrokenPipe
        );
        assert!(started.elapsed() < FIRST_REQUEST * 5);
        let idle = connect(&name);
        idle.ask(&Request::Get {}).unwrap();
        thread::sleep(IDLE * 2);
        assert!(idle.ask(&Request::Get {}).is_err());
    }

    #[test]
    fn a_taken_name_does_not_stop_the_service() {
        let name = random_hex(16);
        let squatter = Pipe::create(&name, OWNER, true).unwrap();
        let server = Server::start(&name, OWNER, |_| false).unwrap();
        drop(squatter);
        drop(server);
    }

    #[test]
    fn who_may_change() {
        assert!(may_change(2, Some(2), false));
        assert!(!may_change(3, Some(2), false));
        assert!(may_change(3, Some(2), true));
        assert!(!may_change(0, None, false));
    }

    #[test]
    fn changes_are_limited() {
        let mut changes = VecDeque::new();
        let start = Instant::now();
        for _ in 0..MAX_CHANGES {
            assert!(!too_many(&mut changes, start));
        }
        assert!(too_many(&mut changes, start));
        assert!(!too_many(&mut changes, start + CHANGE_WINDOW));
    }

    #[test]
    fn complaints_are_quoted_shortly_and_said_now_and_then() {
        let long = "é".repeat(1000);
        assert_eq!(quote(&long).chars().count(), MAX_QUOTE);
        assert_eq!(quote("short"), "short");
        let quiet = Quiet::default();
        assert!(quiet.allows("a") && quiet.allows("b"));
        assert!(!quiet.allows("a"));
    }
}

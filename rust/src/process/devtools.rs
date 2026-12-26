//! The browser's DevTools, for this process and whoever it gives the address to.
//!
//! Chromium tells every user of the machine the address of its own `--remote-debugging-port`, and
//! takes orders from whoever connects. So it gets a pipe instead, which only this process holds,
//! and a relay listens on 127.0.0.1 at an address that holds a secret.

mod client;
mod message;
mod routes;
#[cfg(test)]
mod tests;

use std::io::{self, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{ChildStdin, ChildStdout};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use client::Client;
use message::{Message, Read};
use routes::{Asker, Routes};

/// How long the relay waits before it takes connections again, once the system had no socket left.
const NO_SOCKET: Duration = Duration::from_millis(50);

/// The pipe to one browser, shared by the clients of its relay.
pub(super) struct Devtools {
    to: Mutex<ChildStdin>,
    routes: Mutex<Routes>,
}

/// Relays the pipe until the browser closes it, and returns the relay's address.
pub(super) fn relay(
    to: ChildStdin,
    from: ChildStdout,
) -> Result<(Arc<Devtools>, String), io::Error> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    let mut secret = [0; 16];
    getrandom::fill(&mut secret).map_err(io::Error::other)?;
    let path = format!("/devtools/browser/{:032x}", u128::from_ne_bytes(secret));
    let url = format!("ws://{address}{path}");
    let devtools = Arc::new(Devtools {
        to: Mutex::new(to),
        routes: Mutex::default(),
    });
    let reading = Arc::clone(&devtools);
    named("devtools-pipe", move || reading.read(from, address))?;
    let serving = Arc::clone(&devtools);
    named("devtools-relay", move || serving.serve(&listener, &path))?;
    Ok((devtools, url))
}

fn named(name: &str, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let thread = thread::Builder::new().name(format!("stophwright-{name}"));
    thread.spawn(work).map(drop)
}

impl Devtools {
    /// Asks the browser itself, for the relay. The answer holds the session it names, if any, and
    /// never comes once the browser is gone.
    pub(super) fn ask(&self, method: &str, params: &str) -> Receiver<Option<String>> {
        let (answer, answered) = channel();
        self.send(Asker::Relay(answer), Message::request(method, params));
        answered
    }

    fn send(&self, asker: Asker, mut message: Message<'_>) {
        let Some(id) = self.routes().ask(asker) else {
            return;
        };
        message.id = Some(id);
        let mut text = message.text();
        text.push(0);
        let mut to = self.to.lock().unwrap_or_else(PoisonError::into_inner);
        to.write_all(&text).ok();
    }

    fn routes(&self) -> std::sync::MutexGuard<'_, Routes> {
        self.routes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self, from: ChildStdout, relay: SocketAddr) {
        let mut from = BufReader::with_capacity(1 << 16, from);
        while let Some(read) = message::read(&mut from) {
            match read {
                Read::Whole(text) => self.routes().pass_on(&text),
                Read::TooLarge { length, end } => self.routes().refuse(length, &end),
            }
        }
        self.routes().close();
        TcpStream::connect_timeout(&relay, Duration::from_secs(1)).ok();
    }

    fn serve(self: Arc<Self>, listener: &TcpListener, path: &str) {
        for client in listener.incoming().take_while(|_| !self.routes().closed()) {
            match client {
                Ok(client) => self.take(client, path.to_owned()),
                Err(_) => thread::sleep(NO_SOCKET),
            }
        }
    }

    fn take(self: &Arc<Self>, client: TcpStream, path: String) {
        let devtools = Arc::clone(self);
        let work = move || client::serve(&devtools, client, &path);
        named("devtools-client", work).ok();
    }

    fn enter(&self, client: &Arc<Client>) -> bool {
        self.routes().enter(client)
    }

    /// The browser drops what the client's session held, such as its contexts, with it.
    fn leave(&self, client: &Arc<Client>) {
        self.routes().leave(client);
        let params = format!("{{\"sessionId\":\"{}\"}}", client.session);
        drop(self.ask("Target.detachFromTarget", &params));
    }
}

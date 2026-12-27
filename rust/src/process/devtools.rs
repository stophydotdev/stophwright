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
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use message::{Message, Read};
use routes::{Asker, Routes, UNHEARD};

/// How long the relay waits before it takes connections again, once the system had no socket left.
const NO_SOCKET: Duration = Duration::from_millis(50);

/// A message for the browser, and what drops once it is written or never will be.
type Order = (Vec<u8>, Sender<()>);

/// The pipe to one browser, shared by the clients of its relay. A thread of its own writes to it, so
/// a browser that stops reading holds up nobody who only asks.
pub(super) struct Devtools {
    to: Sender<Order>,
    routes: Mutex<Routes>,
}

/// A client's own session on the browser. Dropping it ends it, and the browser drops what it held
/// with it, such as its contexts.
pub(super) struct Session {
    id: String,
    to: Sender<Order>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let params = format!("{{\"sessionId\":\"{}\"}}", self.id);
        let mut detach = Message::request("Target.detachFromTarget", &params);
        detach.id = Some(UNHEARD);
        drop(queue(&self.to, &detach));
    }
}

/// The receiver ends once the browser took the message, or is gone.
fn queue(to: &Sender<Order>, message: &Message<'_>) -> Receiver<()> {
    let mut text = message.text();
    text.push(0);
    let (written, taken) = channel();
    to.send((text, written)).ok();
    taken
}

fn write(mut to: ChildStdin, orders: Receiver<Order>) {
    for (text, written) in orders {
        if to.write_all(&text).is_err() {
            break;
        }
        drop(written);
    }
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
    let (orders, queued) = channel();
    named("devtools-orders", move || write(to, queued))?;
    let devtools = Arc::new(Devtools {
        to: orders,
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
    pub(super) fn ask(&self, method: &str, params: &str) -> Receiver<Option<Session>> {
        let (answer, answered) = channel();
        let asker = Asker::Relay(answer, self.to.clone());
        self.send(asker, Message::request(method, params));
        answered
    }

    /// `None` once the browser is gone. A client waits for the receiver to end before it sends more,
    /// so it queues one message at most.
    fn send(&self, asker: Asker, mut message: Message<'_>) -> Option<Receiver<()>> {
        message.id = Some(self.routes().ask(asker)?);
        Some(queue(&self.to, &message))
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
}

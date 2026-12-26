//! One WebSocket client of the relay: a thread that reads it, and one that writes what is queued.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::http::StatusCode;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message as Frame, WebSocket};

use super::message::Message;
use super::routes::Asker;
use super::{Devtools, named};

/// How long a client may take to say which address it wants.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// How long the browser may take to give a client its session.
const ATTACH: Duration = Duration::from_secs(30);
/// How far behind a client may fall before the relay drops it. A message is queued whatever its
/// size when nothing else is.
const BEHIND: usize = 64 << 20;

pub(super) struct Client {
    /// Its own on the browser.
    pub(super) session: String,
    line: Line,
}

/// Where both the relay and the client's own WebSocket write, so no frame lands inside another.
#[derive(Clone)]
struct Line {
    socket: Arc<TcpStream>,
    queue: Sender<Vec<u8>>,
    queued: Arc<AtomicUsize>,
}

impl Line {
    fn over(socket: TcpStream) -> io::Result<Self> {
        let (queue, frames) = channel();
        let line = Self {
            socket: Arc::new(socket),
            queue,
            queued: Arc::default(),
        };
        let (to, queued) = (Arc::clone(&line.socket), Arc::clone(&line.queued));
        named("devtools-writer", move || write(&to, &frames, &queued))?;
        Ok(line)
    }

    fn put(&self, bytes: Vec<u8>) {
        let length = bytes.len();
        let before = self.queued.fetch_add(length, Ordering::SeqCst);
        if before > 0 && before + length > BEHIND {
            self.socket.shutdown(Shutdown::Both).ok();
        } else {
            self.queue.send(bytes).ok();
        }
    }
}

/// Writes until nothing can queue more, or an empty entry says to end.
fn write(mut socket: &TcpStream, frames: &Receiver<Vec<u8>>, queued: &AtomicUsize) {
    for bytes in frames {
        if bytes.is_empty() || socket.write_all(&bytes).is_err() {
            break;
        }
        queued.fetch_sub(bytes.len(), Ordering::SeqCst);
    }
    socket.shutdown(Shutdown::Both).ok();
}

impl Read for Line {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.socket).read(buf)
    }
}

impl Write for Line {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !buf.is_empty() {
            self.put(buf.to_vec());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Client {
    pub(super) fn send(&self, text: &[u8]) {
        let mut frame = header(u64::try_from(text.len()).unwrap_or(u64::MAX));
        frame.extend_from_slice(text);
        self.line.put(frame);
    }

    /// Announces a message of `length` bytes that never comes, so the client can tell why it ends.
    pub(super) fn refuse(&self, length: u64) {
        self.line.put(header(length));
        self.end();
    }

    /// Ends it once it got what is queued.
    pub(super) fn end(&self) {
        self.line.queue.send(Vec::new()).ok();
    }
}

/// What a WebSocket server writes before a text message.
fn header(length: u64) -> Vec<u8> {
    const TEXT: u8 = 0x81;
    match (u8::try_from(length), u16::try_from(length)) {
        (Ok(short @ ..=125), _) => vec![TEXT, short],
        (_, Ok(medium)) => [&[TEXT, 126][..], &medium.to_be_bytes()].concat(),
        _ => [&[TEXT, 127][..], &length.to_be_bytes()].concat(),
    }
}

/// Serves `socket` until it or the browser closes. One that asks for another address than `path`
/// gets nothing.
pub(super) fn serve(devtools: &Arc<Devtools>, socket: TcpStream, path: &str) {
    socket.set_nodelay(true).ok();
    socket.set_read_timeout(Some(HANDSHAKE)).ok();
    let Ok(line) = Line::over(socket) else {
        return;
    };
    let Some((mut accepted, session)) = accept(devtools, line.clone(), path) else {
        return;
    };
    line.socket.set_read_timeout(None).ok();
    let client = Arc::new(Client { session, line });
    if devtools.enter(&client) {
        let mut frames = std::iter::from_fn(|| accepted.read().ok());
        while frames
            .next()
            .is_some_and(|frame| pass_on(devtools, &client, &frame))
        {}
    }
    devtools.leave(&client);
    client.end();
}

/// The client gets its answer once the browser gave it a session, so a hung browser keeps it
/// waiting, as Chromium's own server does.
fn accept(devtools: &Devtools, line: Line, path: &str) -> Option<(WebSocket<Line>, String)> {
    let mut session = None;
    let config = WebSocketConfig::default()
        .max_message_size(None)
        .max_frame_size(None);
    let check = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        if request.uri().path() == path {
            let attached = devtools.ask("Target.attachToBrowserTarget", "{}");
            session = attached.recv_timeout(ATTACH).ok().flatten();
        }
        if session.is_some() {
            return Ok(response);
        }
        let mut refused = ErrorResponse::new(None);
        *refused.status_mut() = StatusCode::NOT_FOUND;
        Err(refused)
    };
    let socket = tungstenite::accept_hdr_with_config(line, check, Some(config)).ok()?;
    Some((socket, session?))
}

/// `false` ends the client.
fn pass_on(devtools: &Devtools, client: &Arc<Client>, frame: &Frame) -> bool {
    let text = match frame {
        Frame::Text(text) => text.as_bytes(),
        Frame::Binary(bytes) => bytes,
        Frame::Ping(_) | Frame::Pong(_) | Frame::Close(_) | Frame::Frame(_) => return true,
    };
    let Some(mut message) = Message::parse(text) else {
        return false;
    };
    let Some(id) = message.id else {
        return false;
    };
    let own = || client.session.as_str().into();
    message.session = message.session.take().or_else(|| Some(own()));
    devtools.send(Asker::Client(Arc::clone(client), id), message);
    true
}

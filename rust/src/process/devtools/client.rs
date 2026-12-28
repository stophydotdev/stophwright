//! One WebSocket client of the relay: a thread that reads it, and one that writes what is queued.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::http::StatusCode;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message as Frame, WebSocket};

use super::message::{LARGEST, Message};
use super::routes::Asker;
use super::{Devtools, Session, named};

/// How long a client may take to say which address it wants.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// How long the browser may take to give a client its session.
const ATTACH: Duration = Duration::from_secs(30);
/// How much may wait for a client before the relay drops it: 64 MiB behind a message of any size
/// the relay holds.
const BEHIND: u64 = LARGEST + (64 << 20);

/// The answer to what is no request. Chromium keeps such a client too.
const NO_REQUEST: &str =
    r#"{"error":{"code":-32600,"message":"Message must have integer 'id' property"}}"#;

pub(super) struct Client {
    pub(super) session: Session,
    line: Line,
}

/// Where both the relay and the client's own WebSocket write, so no frame lands inside another.
#[derive(Clone)]
struct Line {
    socket: Arc<TcpStream>,
    queue: Sender<Vec<u8>>,
    queued: Arc<AtomicU64>,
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
        let length = size(&bytes);
        if self.queued.fetch_add(length, Ordering::SeqCst) + length > BEHIND {
            self.socket.shutdown(Shutdown::Both).ok();
        } else {
            self.queue.send(bytes).ok();
        }
    }
}

fn size(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

/// Writes until nothing can queue more, or an empty entry says to end.
fn write(mut socket: &TcpStream, frames: &Receiver<Vec<u8>>, queued: &AtomicU64) {
    for bytes in frames {
        if bytes.is_empty() || socket.write_all(&bytes).is_err() {
            break;
        }
        queued.fetch_sub(size(&bytes), Ordering::SeqCst);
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
    pub(super) fn send(&self, mut text: Vec<u8>) {
        let header = header(size(&text));
        text.splice(0..0, header);
        self.line.put(text);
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
    if devtools.routes().enter(&client) {
        let mut frames = std::iter::from_fn(|| accepted.read().ok());
        while frames
            .next()
            .is_some_and(|frame| pass_on(devtools, &client, &frame))
        {}
    }
    devtools.routes().leave(&client);
    client.end();
}

/// The client gets its answer once the browser gave it a session, so a hung browser keeps it
/// waiting, as Chromium's own server does.
fn accept(devtools: &Devtools, line: Line, path: &str) -> Option<(WebSocket<Line>, Session)> {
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
    let message = Message::parse(text).and_then(|message| Some((message.id?, message)));
    let Some((id, mut message)) = message else {
        client.send(NO_REQUEST.into());
        return true;
    };
    let own = || client.session.id.as_str().into();
    message.session = message.session.take().or_else(|| Some(own()));
    let taken = devtools.send(Asker::Client(Arc::clone(client), id), message);
    taken.is_some_and(|taken| taken.recv().is_err())
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::net::{TcpListener, TcpStream};

    use super::Line;

    #[test]
    fn a_small_message_behind_a_large_one_does_not_drop_the_client() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let line = Line::over(listener.accept().unwrap().0).unwrap();
        let large = 100 << 20;
        line.put(vec![1; large]);
        line.put(vec![2; 10]);
        line.queue.send(Vec::new()).unwrap();
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert_eq!(got.len(), large + 10);
    }
}

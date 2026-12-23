use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::rc::Rc;
use std::time::Instant;

use tungstenite::WebSocket;
use tungstenite::http::Uri;
use tungstenite::protocol::WebSocketConfig;

use super::{COMMAND_TIMEOUT, Connection, Link, Stream};
use crate::error::{Error, ErrorKind, Result};

/// Chromium sends each message in one frame, so a frame may be as large.
pub(crate) const MAX_MESSAGE: usize = 16 << 20;

impl Link {
    pub(super) fn over(socket: WebSocket<Stream>) -> Self {
        Self {
            socket,
            next_id: 0,
            events: VecDeque::new(),
            kept_bytes: 0,
            sessions: HashMap::new(),
            worlds: HashMap::new(),
            deadline: None,
            handlers: Vec::new(),
            armed: None,
            write_armed: Some(COMMAND_TIMEOUT),
            guarded: None,
            closing: Vec::new(),
            poisoned: false,
            doing: None,
        }
    }
}

fn connect_host(host: &str, port: u16, until: Instant) -> Result<TcpStream> {
    let failed = |error: &dyn std::fmt::Display| {
        Error::new(ErrorKind::Connection, format!("{host}: {error}"))
    };
    let left = || {
        let left = until.saturating_duration_since(Instant::now());
        Some(left).filter(|left| !left.is_zero())
    };
    let mut refused = failed(&"no address");
    if let Ok(ip) = host.parse::<IpAddr>() {
        let at = SocketAddr::new(ip, port);
        let wait = left().ok_or_else(|| failed(&"no answer before the deadline"))?;
        return TcpStream::connect_timeout(&at, wait).map_err(|error| failed(&error));
    }
    let mut found = (host, port)
        .to_socket_addrs()
        .map_err(|error| failed(&error))?;
    let stream = found.find_map(|at| {
        let stream = TcpStream::connect_timeout(&at, left()?);
        stream.map_err(|error| refused = failed(&error)).ok()
    });
    stream.ok_or(refused)
}

impl Connection {
    /// A browser that hangs still takes the TCP connection, from its kernel's backlog, and never
    /// answers the handshake.
    pub(crate) fn open_until(ws_url: &str, until: Instant) -> Result<Self> {
        Self::open_capped(ws_url, until, MAX_MESSAGE)
    }

    pub(crate) fn open_capped(ws_url: &str, until: Instant, most: usize) -> Result<Self> {
        let failed = |at: &str, error: &dyn std::fmt::Display| {
            Error::new(ErrorKind::Connection, format!("{at}: {error}"))
        };
        let wrong = || Error::new(ErrorKind::Usage, "expected a ws:// or wss:// address");
        let Ok(address) = ws_url.parse::<Uri>() else {
            return Err(wrong());
        };
        let secure = match address.scheme_str() {
            Some("ws") => false,
            Some("wss") => true,
            _ => return Err(wrong()),
        };
        let host = address.host().ok_or_else(wrong)?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let port = address.port_u16().unwrap_or(if secure { 443 } else { 80 });
        let left = || {
            let left = until.saturating_duration_since(Instant::now());
            Some(left).filter(|left| !left.is_zero())
        };
        let late = || failed(host, &"no answer before the deadline");
        let stream = connect_host(host, port, until)?;
        stream.set_nodelay(true).ok();
        let timeouts = |socket: &TcpStream, read, write| {
            socket.set_read_timeout(read)?;
            socket.set_write_timeout(write)
        };
        let wait = left().ok_or_else(late)?;
        timeouts(&stream, Some(wait), Some(wait)).map_err(|error| failed(host, &error))?;
        let stream = if secure {
            Stream::tls(host, stream).map_err(|error| failed(host, &error))?
        } else {
            Stream::Plain(stream)
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(most))
            .max_frame_size(Some(most));
        let (socket, _) = tungstenite::client::client_with_config(ws_url, stream, Some(config))
            .map_err(|error| failed(host, &error))?;
        let write = Some(COMMAND_TIMEOUT);
        timeouts(socket.get_ref(), None, write).map_err(|error| failed(host, &error))?;
        Ok(Self {
            link: Rc::new(RefCell::new(Link::over(socket))),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    use crate::cdp::Connection;
    use crate::error::ErrorKind;

    #[test]
    fn a_bad_address_is_a_usage_error_and_no_error_repeats_a_token() {
        let until = || Instant::now() + Duration::from_secs(5);
        let open = |address: &str| Connection::open_until(address, until()).err().unwrap();
        for address in ["http://127.0.0.1:1/", "127.0.0.1:9222", "wss://"] {
            assert_eq!(open(address).code, ErrorKind::Usage, "{address}");
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || listener.incoming().flatten().for_each(drop));
        for scheme in ["ws", "wss"] {
            let failure = open(&format!("{scheme}://127.0.0.1:{port}/cdp?token=secret"));
            assert_eq!(failure.code, ErrorKind::Connection);
            assert!(!failure.message.contains("secret"), "{}", failure.message);
        }
    }
}

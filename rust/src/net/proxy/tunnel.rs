//! Opening a tunnel through the upstream proxy, with its login, for one connection.

use std::io;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use rustls::ClientConnection;

use super::dial::{dial_any, turn};
use super::guard::Guard;
use super::handshake::{Timed, http_connect, socks5_connect};
use super::held::{Held, Tunnels};
use super::lookup::{Lookups, Worker};
use super::reach::{self, Ahead};
use super::share::RELAYS;
use super::traffic::{Counted, Traffic};
use super::{Scheme, Upstream, authority};
use crate::net::tls;

/// How long reaching the upstream and its handshake may take, all together.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);

/// Everything the tunnels of one relay share. Without an upstream, they go straight to their
/// targets.
pub(crate) struct Resolved {
    pub(crate) upstream: Option<Upstream>,
    pub(crate) guard: Guard,
    pub(crate) ahead: Ahead,
    pub(crate) tunnels: Tunnels,
    pub(crate) traffic: Traffic,
    pub(crate) lookups: Lookups,
}

impl Resolved {
    pub(crate) fn new(upstream: Option<Upstream>, guard: Guard) -> Self {
        RELAYS.fetch_add(1, Ordering::SeqCst);
        Self {
            upstream,
            guard,
            ahead: Ahead::default(),
            tunnels: Tunnels::default(),
            traffic: Traffic::default(),
            lookups: Lookups::default(),
        }
    }
}

impl Drop for Resolved {
    fn drop(&mut self) {
        RELAYS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A tunnel ready to carry bytes.
pub(crate) struct Opened {
    pub(crate) stream: TcpStream,
    /// What the bytes on `stream` go through, for a proxy reached over TLS.
    pub(crate) tls: Option<Box<ClientConnection>>,
    /// The tunnel's first bytes, when the proxy sent them with its reply.
    pub(crate) early: Vec<u8>,
}

/// A connection to `host:port`.
///
/// Only the handshake is sent: no `User-Agent` or other header beyond `Host` and the login. The
/// upstream socket joins `held` as soon as it connects, so a context that closes mid-handshake cuts
/// it. `checked`, the addresses the guard admitted, are the only ones tried.
pub(crate) fn open(
    resolved: &Resolved,
    (host, port): (&str, u16),
    held: &Held<'_>,
    checked: Option<&[SocketAddr]>,
) -> io::Result<Opened> {
    let until = Instant::now() + HANDSHAKE_TIMEOUT;
    open_until(resolved, (host, port), (held, until), checked)
}

/// [`open`], all of it before `until`, each address tried for its turn of what is left.
fn open_until(
    resolved: &Resolved,
    (host, port): (&str, u16),
    (held, until): (&Held<'_>, Instant),
    checked: Option<&[SocketAddr]>,
) -> io::Result<Opened> {
    let cut = || resolved.tunnels.is_cut();
    let other = resolved.guard.other_proxy(host);
    let Some(upstream) = resolved.upstream.as_ref().map(|own| other.unwrap_or(own)) else {
        let stream = dial_any(checked.unwrap_or_default(), until, &cut)?;
        held.add(&stream)?;
        stream.set_nodelay(true)?;
        return Ok(Opened {
            stream,
            tls: None,
            early: Vec::new(),
        });
    };
    let targets = checked.map_or_else(Vec::new, reach::ipv4_first);
    let names = [host.to_owned()];
    let ips: Vec<String> = targets
        .iter()
        .map(|address| address.ip().to_string())
        .collect();
    let tried = if ips.is_empty() { &names[..] } else { &ips[..] };
    let mut opened = Err(io::Error::new(io::ErrorKind::NotFound, "no address"));
    for (attempt, target) in tried.iter().enumerate() {
        let turn = turn(until, tried.len() - attempt);
        opened = through(resolved, upstream, (target, port), (held, turn));
        if opened.is_ok() || cut() || Instant::now() >= until {
            break;
        }
    }
    opened
}

/// Uses the socket opened ahead when one is waiting.
fn through(
    resolved: &Resolved,
    upstream: &Upstream,
    (host, port): (&str, u16),
    (held, until): (&Held<'_>, Instant),
) -> io::Result<Opened> {
    let cut = || resolved.tunnels.is_cut();
    let worker = Worker {
        lookups: &resolved.lookups,
        cut: &cut,
    };
    let reach = || reach::reach_proxy(upstream, until, worker);
    let own = resolved.upstream.as_ref() == Some(upstream);
    let ahead = own.then(|| resolved.ahead.take()).flatten();
    let stream = ahead.map_or_else(reach, Ok)?;
    held.add(&stream)?;
    handshake(resolved, upstream, (host, port), (stream, until)).inspect_err(|_| held.forget_last())
}

fn handshake(
    resolved: &Resolved,
    upstream: &Upstream,
    (host, port): (&str, u16),
    (stream, until): (TcpStream, Instant),
) -> io::Result<Opened> {
    let login = upstream.login.as_ref();
    let mut timed = Timed {
        stream: &stream,
        until,
    };
    let mut counted = Counted {
        stream: &mut timed,
        traffic: &resolved.traffic,
    };
    let mut tls = None;
    let early = match upstream.scheme {
        Scheme::Http => http_connect(&mut counted, login, &authority(host, port))?,
        Scheme::Https => {
            let session = tls.insert(Box::new(tls::client(&upstream.host)?));
            let mut sealed = rustls::Stream::new(&mut **session, &mut counted);
            http_connect(&mut sealed, login, &authority(host, port))?
        }
        Scheme::Socks5 => {
            socks5_connect(&mut counted, login, host, port)?;
            Vec::new()
        }
    };
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    stream.set_nodelay(true)?;
    Ok(Opened { stream, tls, early })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    use super::{Resolved, open, open_until};
    use crate::net::proxy::Upstream;
    use crate::net::proxy::guard::Guard;

    /// A proxy that tunnels only to `192.0.2.2` and notes every target asked for.
    fn picky(stream: &TcpStream, asked: &Mutex<Vec<String>>) {
        let mut lines = BufReader::new(stream).lines().map_while(Result::ok);
        let first = lines.next().unwrap_or_default();
        lines.take_while(|line| !line.is_empty()).for_each(drop);
        let target = first.split(' ').nth(1).unwrap_or_default().to_owned();
        let reply = if target == "192.0.2.2:80" {
            "200 OK"
        } else {
            "502 Bad Gateway"
        };
        asked.lock().unwrap().push(target);
        let mut writer = stream;
        writer
            .write_all(format!("HTTP/1.1 {reply}\r\n\r\n").as_bytes())
            .ok();
    }

    #[test]
    fn a_tunnel_through_a_proxy_tries_each_checked_address_ipv4_first() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = listener.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&asked);
        std::thread::spawn(move || {
            listener
                .incoming()
                .flatten()
                .for_each(|stream| picky(&stream, &noted));
        });
        let upstream = Upstream::parse(&format!("http://{proxy}")).unwrap();
        let resolved = Resolved::new(Some(upstream), Guard::default());
        let browser = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(browser.local_addr().unwrap()).unwrap();
        let held = resolved.tunnels.hold(&client).unwrap();
        let checked: Vec<SocketAddr> = ["[2001:db8::1]:80", "192.0.2.1:80", "192.0.2.2:80"]
            .iter()
            .map(|address| address.parse().unwrap())
            .collect();
        let opened = open(&resolved, ("site.test", 80), &held, Some(&checked));
        assert!(opened.is_ok(), "{:?}", opened.err());
        assert_eq!(*asked.lock().unwrap(), ["192.0.2.1:80", "192.0.2.2:80"]);
    }

    /// A proxy that never answers a `CONNECT` to `192.0.2.1`, and tunnels to any other.
    fn stalls(stream: &TcpStream) {
        let mut lines = BufReader::new(stream).lines().map_while(Result::ok);
        let first = lines.next().unwrap_or_default();
        lines.take_while(|line| !line.is_empty()).for_each(drop);
        if first.contains("192.0.2.1:") {
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
        let mut writer = stream;
        writer.write_all(b"HTTP/1.1 200 OK\r\n\r\n").ok();
    }

    #[test]
    fn a_target_the_proxy_never_answers_leaves_the_next_its_turn_and_no_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let each = |stream: TcpStream| drop(std::thread::spawn(move || stalls(&stream)));
            listener.incoming().flatten().for_each(each);
        });
        let upstream = Upstream::parse(&format!("http://{proxy}")).unwrap();
        let resolved = Resolved::new(Some(upstream), Guard::default());
        let browser = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(browser.local_addr().unwrap()).unwrap();
        let held = resolved.tunnels.hold(&client).unwrap();
        let checked: Vec<SocketAddr> = ["192.0.2.1:80", "192.0.2.2:80"]
            .iter()
            .map(|address| address.parse().unwrap())
            .collect();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let opened = open_until(&resolved, ("site.test", 80), (&held, until), Some(&checked));
        assert!(opened.is_ok(), "{:?}", opened.err());
        assert_eq!(held.held(), 2, "a failed attempt's socket stayed held");
    }
}

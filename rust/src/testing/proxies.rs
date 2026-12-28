//! Proxies that ask for a login, and the site behind them.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rustix::process::geteuid;

use crate::net::proxy::guard::Guard;
use crate::net::proxy::{
    Lookup, Resolved, Traffic, Upstream, hand_off, pipe, read_array, read_target,
};
use crate::testing::tls::{TRUSTED, accept};

pub(crate) const USER: &str = "user";
pub(crate) const PASSWORD: &str = "p@ss";

/// Shaped like `GeoJS`'s answer.
pub(crate) const EXIT: &str =
    r#"{"ip":"203.0.113.9","timezone":"Asia/Tokyo","country_code":"JP","city":"Tokyo"}"#;

const PAGE: &str = "<!doctype html><title>page</title><script>document.title = \
    Intl.DateTimeFormat().resolvedOptions().timeZone + ' ' + navigator.language</script>";

type Log = Arc<Mutex<Vec<String>>>;

pub(crate) struct Origin {
    pub address: SocketAddr,
    requests: Log,
}

impl Origin {
    pub(crate) fn start() -> Self {
        let requests = Log::default();
        let address = listen(Arc::clone(&requests), answer);
        Self { address, requests }
    }

    pub(crate) fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

pub(crate) struct Proxy {
    scheme: &'static str,
    address: SocketAddr,
    targets: Log,
}

impl Proxy {
    pub(crate) fn http(origin: SocketAddr) -> Self {
        Self::start("http", origin, http_handshake)
    }

    /// [`Proxy::http`] behind TLS, reached as `localhost`.
    fn https(origin: SocketAddr) -> Self {
        let plain = Self::http(origin);
        let inner = plain.address;
        let address = crate::testing::listen(move |client| {
            let proxy = TcpStream::connect(inner).unwrap();
            pipe::tls::pipe(&proxy, &client, &mut accept(TRUSTED), &Traffic::default()).ok();
        });
        Self {
            scheme: "https",
            address,
            ..plain
        }
    }

    pub(crate) fn each(origin: SocketAddr) -> [Self; 3] {
        [Self::http, Self::socks5, Self::https].map(|start| start(origin))
    }

    /// RFC 1929 user name and password.
    pub(crate) fn socks5(origin: SocketAddr) -> Self {
        Self::start("socks5", origin, |client| {
            let [_, count] = read_array(client).ok()?;
            let mut methods = vec![0; usize::from(count)];
            std::io::Read::read_exact(client, &mut methods).ok()?;
            client.write_all(&[5, 2]).ok()?;
            let [_version] = read_array(client).ok()?;
            let user = read_field(client)?;
            let password = read_field(client)?;
            let accepted = user == USER && password == PASSWORD;
            client.write_all(&[1, u8::from(!accepted)]).ok()?;
            let (host, port) = read_target(client).ok().filter(|_| accepted)?;
            client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).ok()?;
            Some(format!("{host}:{port}"))
        })
    }

    fn start(
        scheme: &'static str,
        origin: SocketAddr,
        handshake: fn(&mut TcpStream) -> Option<String>,
    ) -> Self {
        let targets = Log::default();
        let address = listen(Arc::clone(&targets), move |client, targets| {
            forward(client, targets, origin, handshake);
        });
        Self {
            scheme,
            address,
            targets,
        }
    }

    pub(crate) fn url(&self, user: &str, password: &str) -> String {
        let encode = |part| utf8_percent_encode(part, NON_ALPHANUMERIC).to_string();
        let (user, password) = (encode(user), encode(password));
        let host = match self.scheme {
            "https" => format!("localhost:{}", self.address.port()),
            _ => self.address.to_string(),
        };
        format!("{}://{user}:{password}@{host}", self.scheme)
    }

    pub(crate) fn targets(&self) -> Vec<String> {
        self.targets.lock().unwrap().clone()
    }
}

pub(crate) fn relay(upstream: &str) -> String {
    relay_for(upstream, geteuid().as_raw())
}

pub(crate) fn relay_for(upstream: &str, user: u32) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let upstream = Upstream::parse(upstream).unwrap();
    let upstream = Arc::new(Resolved::new(Some(upstream), Guard::default()));
    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            hand_off(client, &upstream, user);
        }
    });
    format!("socks5://{address}")
}

pub(crate) fn fake_lookup(cache: Option<PathBuf>) -> Lookup {
    let endpoint = "http://geo.test/geo.json".to_owned();
    Lookup { endpoint, cache }
}

fn listen(log: Log, handle: impl Fn(TcpStream, &Log) + Send + Sync + 'static) -> SocketAddr {
    crate::testing::listen(move |client| handle(client, &log))
}

fn answer(mut client: TcpStream, requests: &Log) {
    let head = read_head(&mut client);
    let (kind, body) = if head.starts_with("GET /geo.json ") {
        ("application/json", EXIT)
    } else {
        ("text/html", PAGE)
    };
    requests.lock().unwrap().push(head);
    write!(
        client,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
    .ok();
}

fn http_handshake(client: &mut TcpStream) -> Option<String> {
    let head = read_head(client);
    let target = head.strip_prefix("CONNECT ")?.split(' ').next()?.to_owned();
    let login = STANDARD.encode(format!("{USER}:{PASSWORD}"));
    let accepted = head.contains(&format!("\r\nProxy-Authorization: Basic {login}\r\n"));
    let reply = if accepted {
        "200 Connection established"
    } else {
        "407 Proxy Authentication Required"
    };
    write!(client, "HTTP/1.1 {reply}\r\n\r\n").ok()?;
    accepted.then_some(target)
}

fn forward(
    mut client: TcpStream,
    targets: &Log,
    origin: SocketAddr,
    handshake: fn(&mut TcpStream) -> Option<String>,
) {
    let Some(target) = handshake(&mut client) else {
        return;
    };
    targets.lock().unwrap().push(target);
    pipe::pipe(
        &client,
        &TcpStream::connect(origin).unwrap(),
        &Traffic::default(),
    )
    .ok();
}

fn read_head(client: &mut TcpStream) -> String {
    let mut reader = BufReader::new(client);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head).is_ok_and(|read| read > 0) {}
    head
}

fn read_field(client: &mut TcpStream) -> Option<String> {
    let [length] = read_array(client).ok()?;
    let mut field = vec![0; usize::from(length)];
    std::io::Read::read_exact(client, &mut field).ok()?;
    String::from_utf8(field).ok()
}

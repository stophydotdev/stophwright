//! The local relay that lets Chromium use a proxy that needs a login: `--proxy-server` takes
//! none. It drops connections from other users, where the platform can tell them apart.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::handshake::read_array;
use super::lookup::Worker;
#[cfg(target_os = "linux")]
use super::owner::opened_by;
use super::pipe::{self, pipe};
use super::share::{self, RELAYS, Seat};
use super::target::read_target;
use super::traffic::Traffic;
use super::tunnel::{self, Opened, Resolved};

/// Other platforms have no table of socket owners to read, so every local user can use the
/// relay while the browser runs, and through it the upstream proxy with its login.
#[cfg(not(target_os = "linux"))]
const fn opened_by(_client: &TcpStream, _user: u32) -> bool {
    true
}

/// How long a client may take to ask for its tunnel.
const NEGOTIATION_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a tunnel may carry nothing either way before it ends. Chromium opens a new one
/// for its next request.
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_mins(2);

/// The most tunnels one context's relay holds open; Chromium keeps at most 32 sockets to one
/// proxy.
pub(super) const MAX_TUNNELS: u64 = 64;

/// The most relay workers this process runs at once, across every context: each is a thread
/// with two sockets, and a host with many contexts must not grow without bound.
pub(crate) const MAX_WORKERS: u64 = 512;

pub(crate) static WORKERS: Traffic = Traffic::new();

pub(super) fn failed(error: impl std::fmt::Display) -> String {
    format!("proxy relay: {error}")
}

/// One tunnel's place among its context's tunnels and the process's workers, given back when
/// it drops.
struct Place(Arc<Resolved>, Seat);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.traffic.release();
        if self.1 == Seat::Shared {
            WORKERS.release();
        }
    }
}

/// Relays `client` on a thread of its own, or drops it when its context holds its share of tunnels,
/// or the process has no worker free. Nothing here waits.
pub(crate) fn hand_off(client: TcpStream, upstream: &Arc<Resolved>, user: u32) {
    let open = upstream.traffic.open();
    if !upstream
        .traffic
        .claim(share::share(RELAYS.load(Ordering::SeqCst)))
    {
        return;
    }
    let Some(seat) = share::seat(open, WORKERS.claim(MAX_WORKERS)) else {
        upstream.traffic.release();
        return;
    };
    let place = Place(Arc::clone(upstream), seat);
    let relaying = thread::Builder::new().spawn(move || relay(client, &place.0, user));
    drop(relaying);
}

fn relay(mut client: TcpStream, upstream: &Resolved, user: u32) -> io::Result<()> {
    let held = upstream.tunnels.hold(&client)?;
    if !opened_by(&client, user) {
        let other = "another user's connection";
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, other));
    }
    client.set_nodelay(true)?;
    client.set_read_timeout(Some(NEGOTIATION_TIMEOUT))?;
    client.set_write_timeout(Some(NEGOTIATION_TIMEOUT))?;
    let [version, count] = read_array(&mut client)?;
    let mut methods = vec![0; usize::from(count)];
    client.read_exact(&mut methods)?;
    if version != 5 || !methods.contains(&0) {
        client.write_all(&[5, 0xff])?;
        return Err(io::Error::other("not a SOCKS5 client without a login"));
    }
    client.write_all(&[5, 0])?;
    let (host, port) = read_target(&mut client)?;
    let proxied = upstream.upstream.is_some();
    let until = Instant::now() + NEGOTIATION_TIMEOUT;
    let cut = || upstream.tunnels.is_cut();
    let worker = Worker {
        lookups: &upstream.lookups,
        cut: &cut,
    };
    let admitted = upstream
        .guard
        .admit((&host, port), (proxied, until), worker);
    let open =
        |checked: Option<Vec<_>>| tunnel::open(upstream, (&host, port), &held, checked.as_deref());
    let site = admitted.and_then(open);
    let reply = match &site {
        Ok(_) => 0,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => 2,
        Err(_) => 1,
    };
    client.write_all(&[5, reply, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let Opened {
        stream: site,
        tls,
        early,
    } = site?;
    client.write_all(&early)?;
    for socket in [&client, &site] {
        socket.set_read_timeout(Some(IDLE_TIMEOUT))?;
        socket.set_write_timeout(Some(IDLE_TIMEOUT))?;
    }
    match tls {
        Some(mut tls) => pipe::tls::pipe(&client, &site, &mut tls, &upstream.traffic),
        None => pipe(&client, &site, &upstream.traffic),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::TcpListener;
    use std::time::Duration;

    use crate::net::proxy::Upstream;
    use crate::testing::proxies::{Origin, PASSWORD, Proxy, USER, relay};
    use crate::testing::tls::{STRANGER, TRUSTED, accept};

    fn get(through: &str) -> Result<String, ureq::Error> {
        let proxy = Upstream::parse(through).unwrap().client().unwrap();
        let agent = crate::net::proxy::agent(Some(proxy), Duration::from_secs(10));
        agent
            .get("http://shop.test/")
            .call()?
            .body_mut()
            .read_to_string()
    }

    #[test]
    fn a_client_without_a_login_reaches_the_site_through_the_logged_in_upstream() {
        let origin = Origin::start();
        for upstream in Proxy::each(origin.address) {
            let page = get(&relay(&upstream.url(USER, PASSWORD))).unwrap();
            assert!(page.contains("<title>"), "{page}");
            assert_eq!(upstream.targets(), ["shop.test:80"]);
            get(&relay(&upstream.url(USER, "wrong"))).unwrap_err();
        }
    }

    /// What one client sends inside TLS, and whether it left before the handshake was done.
    fn heard(listener: &TcpListener, certificate: &'static [u8]) -> (Vec<u8>, bool) {
        let (mut client, mut tls) = (listener.accept().unwrap().0, accept(certificate));
        let mut heard = Vec::new();
        let mut sealed = rustls::Stream::new(&mut tls, &mut client);
        sealed.read_to_end(&mut heard).unwrap_err();
        (heard, tls.is_handshaking())
    }

    #[test]
    fn a_proxy_whose_certificate_is_not_trusted_or_not_its_own_is_sent_nothing() {
        for (certificate, host) in [(STRANGER, "localhost"), (TRUSTED, "127.0.0.1")] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let hearing = std::thread::spawn(move || heard(&listener, certificate));
            get(&relay(&format!("https://{USER}:secret@{host}:{port}"))).unwrap_err();
            assert_eq!(hearing.join().unwrap(), (Vec::new(), true), "{host}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_relay_for_another_user_opens_nothing_through_the_upstream() {
        let me = rustix::process::geteuid().as_raw();
        let upstream = Proxy::http(Origin::start().address);
        let stranger = crate::testing::proxies::relay_for(&upstream.url(USER, PASSWORD), me + 1);
        get(&stranger).unwrap_err();
        assert_eq!(upstream.targets(), Vec::<String>::new());
    }
}

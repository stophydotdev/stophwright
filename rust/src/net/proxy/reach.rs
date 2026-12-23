//! Reaching the upstream proxy: its addresses, kept for every context of this process; a
//! socket opened ahead for a context's first tunnel; and the tunnels open now, which a
//! closing context cuts.

use std::collections::HashMap;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::Upstream;
use super::dial::dial_any;
use super::lookup::{Worker, resolve};

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// How long an upstream's addresses are kept before its name is looked up again.
const ADDRESSES_KEPT: Duration = Duration::from_secs(30);

const ADDRESSES_MOST: usize = 64;

/// How long a socket opened ahead is used: a proxy drops a connection that idles too long.
pub(crate) const AHEAD_KEPT: Duration = Duration::from_secs(5);

type Addresses = HashMap<(String, u16), (Instant, Vec<SocketAddr>)>;

/// Every upstream's addresses, looked up once for every context: a lookup through the
/// system's resolver takes about a millisecond, and every context of a pool often shares one
/// proxy host.
static ADDRESSES: LazyLock<Mutex<Addresses>> = LazyLock::new(Mutex::default);

/// Addresses none of which answers are forgotten, so the next connection looks the name up again.
pub(crate) fn connect_until(
    host: &str,
    port: u16,
    until: Instant,
    worker: Worker<'_>,
) -> io::Result<TcpStream> {
    let found = addresses(host, port, until, worker)?;
    let stream = dial_any(
        &found,
        until.min(Instant::now() + CONNECT_TIMEOUT),
        worker.cut,
    );
    if stream.is_err() {
        let mut kept = ADDRESSES.lock().unwrap_or_else(PoisonError::into_inner);
        kept.remove(&(host.to_owned(), port));
    }
    stream
}

pub(crate) fn reach_proxy(
    upstream: &Upstream,
    until: Instant,
    worker: Worker<'_>,
) -> io::Result<TcpStream> {
    if upstream.pinned.is_empty() {
        return connect_until(&upstream.host, upstream.port, until, worker);
    }
    let until = until.min(Instant::now() + CONNECT_TIMEOUT);
    dial_any(&upstream.pinned, until, worker.cut)
}

/// A proxy reached over either is likelier to speak IPv4.
pub(crate) fn ipv4_first(addresses: &[SocketAddr]) -> Vec<SocketAddr> {
    let (v4, v6): (Vec<SocketAddr>, Vec<SocketAddr>) =
        addresses.iter().partition(|address| address.is_ipv4());
    v4.into_iter().chain(v6).collect()
}

/// The lookup runs outside the lock, so a slow resolver holds up only the connections to that host.
fn addresses(
    host: &str,
    port: u16,
    until: Instant,
    worker: Worker<'_>,
) -> io::Result<Vec<SocketAddr>> {
    let key = (host.to_owned(), port);
    {
        let kept = ADDRESSES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((found, addresses)) = kept.get(&key)
            && found.elapsed() < ADDRESSES_KEPT
        {
            return Ok(addresses.clone());
        }
    }
    let addresses = resolve(host, port, until, worker)?;
    let mut kept = ADDRESSES.lock().unwrap_or_else(PoisonError::into_inner);
    keep(&mut kept, key, addresses.clone(), Instant::now());
    Ok(addresses)
}

/// Drops what expired first, and the oldest past [`ADDRESSES_MOST`] hosts.
fn keep(kept: &mut Addresses, key: (String, u16), addresses: Vec<SocketAddr>, now: Instant) {
    kept.retain(|_, (found, _)| now.saturating_duration_since(*found) < ADDRESSES_KEPT);
    while kept.len() >= ADDRESSES_MOST {
        let oldest = kept.iter().min_by_key(|(_, (found, _))| *found);
        let Some(oldest) = oldest.map(|(stale, _)| stale.clone()) else {
            break;
        };
        kept.remove(&oldest);
    }
    kept.insert(key, (now, addresses));
}

/// A socket to the upstream opened before the context asks for its first tunnel, so that
/// tunnel skips the TCP handshake.
#[derive(Default)]
pub(crate) struct Ahead(Mutex<Option<(Instant, TcpStream)>>);

impl Ahead {
    pub(crate) fn keep(&self, stream: TcpStream) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), stream));
    }

    pub(crate) fn take(&self) -> Option<TcpStream> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        kept.filter(|(opened, _)| opened.elapsed() < AHEAD_KEPT)
            .map(|(_, stream)| stream)
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use std::time::{Duration, Instant};

    use super::{
        ADDRESSES, ADDRESSES_KEPT, ADDRESSES_MOST, Addresses, CONNECT_TIMEOUT, addresses,
        connect_until, keep,
    };
    use crate::net::proxy::lookup::{Lookups, Worker};

    #[test]
    fn an_upstreams_addresses_are_kept_until_none_of_them_answers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let soon = Instant::now() + CONNECT_TIMEOUT;
        let lookups = Lookups::default();
        let worker = Worker {
            lookups: &lookups,
            cut: &|| false,
        };
        let found = addresses("localhost", port, soon, worker).unwrap();
        assert!(found.iter().any(|address| address.port() == port));
        assert_eq!(addresses("localhost", port, soon, worker).unwrap(), found);
        drop(listener);
        let until = Instant::now() + CONNECT_TIMEOUT;
        connect_until("localhost", port, until, worker).unwrap_err();
        let key = ("localhost".to_owned(), port);
        assert!(!ADDRESSES.lock().unwrap().contains_key(&key));
    }

    #[test]
    fn the_address_cache_drops_what_expired_and_stays_within_its_size() {
        let now = Instant::now();
        let old = now.checked_sub(ADDRESSES_KEPT * 2).unwrap();
        let mut kept = Addresses::new();
        keep(&mut kept, ("stale.test".to_owned(), 1), Vec::new(), old);
        keep(&mut kept, ("fresh.test".to_owned(), 1), Vec::new(), now);
        assert!(!kept.contains_key(&("stale.test".to_owned(), 1)));
        for port in 0..u16::try_from(ADDRESSES_MOST * 2).unwrap() {
            keep(&mut kept, ("host.test".to_owned(), port), Vec::new(), now);
        }
        assert!(kept.len() <= ADDRESSES_MOST, "{}", kept.len());
    }

    #[test]
    fn a_proxy_address_that_never_answers_leaves_the_next_its_turn() {
        let (_queue, _filled, unanswered) = crate::net::proxy::dial::unanswered();
        let live = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut upstream = crate::net::proxy::Upstream::parse("http://proxy.test:8080").unwrap();
        upstream.pinned = vec![unanswered, live.local_addr().unwrap()];
        let lookups = Lookups::default();
        let worker = Worker {
            lookups: &lookups,
            cut: &|| false,
        };
        let started = Instant::now();
        let reached = super::reach_proxy(&upstream, started + Duration::from_secs(2), worker);
        assert!(reached.is_ok(), "{:?}", reached.err());
        assert!(
            started.elapsed() < Duration::from_millis(1_500),
            "{:?}",
            started.elapsed()
        );
    }
}

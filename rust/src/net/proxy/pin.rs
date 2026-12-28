//! Holding a proxy to the public address its name was checked at.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::browser::context::LOOKUP_FOR;
use crate::error::{Error, ErrorKind, Result};
use crate::net::proxy::guard::Guard;
use crate::net::proxy::lookup::{Lookups, Worker};
use crate::net::proxy::{Scheme, Upstream, ipv4_first};

/// When `guard` asks for public addresses, `upstream` at the public IP address its name resolved
/// to, so nothing reaches this machine's network through a caller's proxy address, nor resolves it
/// again.
pub(crate) fn pinned(upstream: Upstream, guard: &Guard, within: Duration) -> Result<Upstream> {
    if !guard.public_only {
        return Ok(upstream);
    }
    let public = Guard {
        allow: None,
        ..guard.clone()
    };
    let until = Instant::now() + within.min(LOOKUP_FOR);
    let lookups = Lookups::default();
    let worker = Worker {
        lookups: &lookups,
        cut: &|| false,
    };
    let checked = public.admit((&upstream.host, upstream.port), (false, until), worker);
    let refused =
        |error: std::io::Error| Error::new(ErrorKind::Proxy, format!("the proxy: {error}"));
    let checked = checked.map_err(refused)?.unwrap_or_default();
    pin(upstream, &checked).ok_or_else(|| Error::new(ErrorKind::Proxy, "the proxy has no address"))
}

/// Names `upstream` by the first of the addresses `checked`, IPv4 first, and keeps them all for the
/// relay to try in turn. One with TLS keeps its own name, which its certificate must match.
fn pin(upstream: Upstream, checked: &[SocketAddr]) -> Option<Upstream> {
    let pinned = ipv4_first(checked);
    let first = pinned.first()?.ip().to_string();
    let host = match upstream.scheme {
        Scheme::Https => upstream.host,
        Scheme::Http | Scheme::Socks5 => first,
    };
    Some(Upstream {
        host,
        pinned,
        ..upstream
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinned_proxy_keeps_every_checked_address_ipv4_first() {
        let upstream = Upstream::parse("http://proxy.test:8080").unwrap();
        let checked: Vec<SocketAddr> = ["[2001:db8::7]:8080", "192.0.2.7:8080"]
            .iter()
            .map(|address| address.parse().unwrap())
            .collect();
        let secure = Upstream::parse("https://proxy.test:8080").unwrap();
        let secure = pin(secure, &checked).unwrap();
        assert_eq!(secure.host, "proxy.test");
        assert_eq!(secure.pinned, [checked[1], checked[0]]);
        let pinned = pin(upstream, &checked).unwrap();
        assert_eq!(pinned.host, "192.0.2.7");
        assert_eq!(pinned.pinned, [checked[1], checked[0]]);
    }
}

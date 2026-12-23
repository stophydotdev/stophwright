//! What a context's relay lets its pages reach. Every connection a page opens, for a
//! navigation, a redirect or a subresource, in any frame or worker, goes through the relay,
//! which checks its target before it connects: a page then cannot reach this machine's
//! network through the browser.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::lookup::{Worker, resolve};
pub(crate) use super::refusals::Refusals;

const DNS_TTL: Duration = Duration::from_secs(30);
const MAX_DNS_ENTRIES: usize = 1024;

type DnsCache = HashMap<(String, u16), (Instant, Vec<SocketAddr>)>;

static TARGET_DNS: LazyLock<Mutex<DnsCache>> = LazyLock::new(Mutex::default);

fn cached_dns(host: &str, port: u16) -> Option<Vec<SocketAddr>> {
    let map = TARGET_DNS.lock().unwrap_or_else(PoisonError::into_inner);
    let (at, addresses) = map.get(&(host.to_owned(), port))?;
    (at.elapsed() <= DNS_TTL).then(|| addresses.clone())
}

fn remember_dns(host: &str, port: u16, addresses: &[SocketAddr]) {
    if addresses.is_empty() || host.parse::<IpAddr>().is_ok() {
        return;
    }
    let mut map = TARGET_DNS.lock().unwrap_or_else(PoisonError::into_inner);
    if map.len() >= MAX_DNS_ENTRIES {
        map.retain(|_, (at, _)| at.elapsed() <= DNS_TTL);
        if map.len() >= MAX_DNS_ENTRIES {
            map.clear();
        }
    }
    map.insert(
        (host.to_owned(), port),
        (Instant::now(), addresses.to_vec()),
    );
}

/// Asked about each connection a page opens, with its host, lowercase and without brackets
/// or a trailing dot, and its port: `false` refuses it.
pub type Allow = Arc<dyn Fn(&str, u16) -> bool + Send + Sync>;

/// The checks a relay makes on each tunnel's target.
#[derive(Clone, Default)]
pub(crate) struct Guard {
    /// Refuses a target that is, or resolves to, an address that is not public.
    pub(crate) public_only: bool,
    /// Refuses a target it answers `false` for.
    pub(crate) allow: Option<Allow>,
    /// What it refused, for the errors of the pages it checks.
    pub(crate) refusals: Refusals,
    /// Addresses a test treats as public, as its servers run on this machine.
    #[cfg(test)]
    pub(crate) public_too: Vec<SocketAddr>,
}

impl Guard {
    pub(crate) fn checks(&self) -> bool {
        self.public_only || self.allow.is_some()
    }

    /// The addresses a tunnel to `host:port` may go to, found before `until`, or
    /// `PermissionDenied`.
    ///
    /// A tunnel connects to, or asks its proxy for, exactly an address checked here, so a name that
    /// resolves again to another address cannot slip past. `None`, only through a proxy when
    /// nothing asks for public addresses, says to ask the proxy for the name itself.
    pub(crate) fn admit(
        &self,
        (host, port): (&str, u16),
        (proxied, until): (bool, Instant),
        worker: Worker<'_>,
    ) -> io::Result<Option<Vec<SocketAddr>>> {
        let host = normal(host)?;
        let refused = |why: &str| {
            let message = format!("{host}:{port} is refused: {why}");
            io::Error::new(io::ErrorKind::PermissionDenied, message)
        };
        if port == 0 || self.allow.as_ref().is_some_and(|allow| !allow(&host, port)) {
            return Err(self.record(&host, refused("the filter does not allow this site")));
        }
        if proxied && !self.public_only {
            return Ok(None);
        }
        let addresses = if let Some(found) = cached_dns(&host, port) {
            found
        } else {
            let found =
                resolve(&host, port, until, worker).map_err(|error| refused(&error.to_string()))?;
            remember_dns(&host, port, &found);
            found
        };
        if self.public_only && !addresses.iter().all(|address| self.public(*address)) {
            return Err(self.record(&host, refused("the filter allows only public addresses")));
        }
        Ok(Some(addresses))
    }

    fn record(&self, host: &str, refusal: io::Error) -> io::Error {
        self.refusals.add(host, &refusal.to_string());
        refusal
    }

    #[cfg_attr(
        not(test),
        expect(
            clippy::unused_self,
            reason = "tests add addresses that count as public"
        )
    )]
    fn public(&self, address: SocketAddr) -> bool {
        #[cfg(test)]
        if self.public_too.contains(&address) {
            return true;
        }
        public(address.ip())
    }
}

/// `host` lowercase, without the brackets of an IPv6 address or a trailing dot. Only an IP address
/// or a name of letters, digits, `-`, `_` and `.` may reach a proxy's `CONNECT` line or a filter.
pub(crate) fn normal(host: &str) -> io::Result<String> {
    let bare = host
        .strip_prefix('[')
        .and_then(|v6| v6.strip_suffix(']'))
        .unwrap_or(host);
    let bare = bare.strip_suffix('.').unwrap_or(bare).to_ascii_lowercase();
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.';
    let named = !bare.is_empty() && bare.len() <= 253 && bare.bytes().all(allowed);
    if named || bare.parse::<IpAddr>().is_ok() {
        return Ok(bare);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "not a host name or address",
    ))
}

/// Whether `ip` is reachable on the public internet.
///
/// IPv6 counts only in `2000::/3`, outside the special `2001::/23` ranges, documentation's and
/// 6to4's. An IPv6 address that carries an IPv4 one, mapped or NAT64, is public as that one is.
pub(crate) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => match embedded_v4(ip) {
            Some(v4) => public_v4(v4),
            None => public_v6(ip),
        },
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let shared = a == 100 && (64..128).contains(&b);
    let protocol = a == 192 && b == 0 && c == 0;
    let benchmarking = a == 198 && (b == 18 || b == 19);
    let reserved = a >= 240 || a == 0;
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || ip.is_multicast()
        || ip.is_broadcast()
        || shared
        || protocol
        || benchmarking
        || reserved)
}

const fn public_v6(ip: Ipv6Addr) -> bool {
    let [first, second, ..] = ip.segments();
    let global = first & 0xe000 == 0x2000;
    let special = first == 0x2001 && second < 0x0200;
    let documentation = first == 0x2001 && second == 0x0db8;
    let six_to_four = first == 0x2002;
    global && !special && !documentation && !six_to_four
}

/// The IPv4 address an IPv6 one carries, mapped into `::ffff:0:0/96` or translated in NAT64's
/// `64:ff9b::/96`.
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return Some(mapped);
    }
    let [s0, s1, s2, s3, s4, s5, high, low] = ip.segments();
    let nat64 = [s0, s1, s2, s3, s4, s5] == [0x64, 0xff9b, 0, 0, 0, 0];
    nat64.then(|| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::{Guard, normal, public};
    use crate::net::proxy::lookup::{Lookups, Worker};

    #[test]
    fn only_public_addresses_pass_and_names_are_checked_by_what_they_resolve_to() {
        let refused = [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "::",
            "::2",
            "::ffff",
            "fe80::1",
            "fd00::1",
            "fec0::1",
            "100::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::1",
            "2001::1",
            "2001:0:4136:e378::1",
            "2001:db8::1",
            "2002:a9fe:a9fe::1",
            "2001:10::1",
            "ff02::1",
        ];
        for ip in refused {
            assert!(!public(ip.parse().unwrap()), "{ip} passed");
        }
        for ip in [
            "93.184.216.34",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "64:ff9b::101:101",
        ] {
            assert!(public(ip.parse().unwrap()), "{ip} was refused");
        }
    }

    #[test]
    fn names_are_checked_by_what_they_resolve_to_and_a_filter_by_its_host() {
        let soon = || Instant::now() + Duration::from_secs(5);
        let lookups = Lookups::default();
        let worker = || Worker {
            lookups: &lookups,
            cut: &|| false,
        };
        let guard = Guard {
            public_only: true,
            ..Guard::default()
        };
        for (host, proxied) in [("localhost", false), ("localhost", true), ("[::1]", true)] {
            assert!(
                guard
                    .admit((host, 80), (proxied, soon()), worker())
                    .is_err(),
                "{host} passed"
            );
        }
        let checked = guard
            .admit(("1.1.1.1", 443), (true, soon()), worker())
            .unwrap();
        assert_eq!(checked, Some(vec!["1.1.1.1:443".parse().unwrap()]));
        guard
            .admit(("unresolvable.invalid", 80), (true, soon()), worker())
            .unwrap_err();
        guard
            .admit(("1.1.1.1", 0), (false, soon()), worker())
            .unwrap_err();
        let open = Guard::default();
        assert!(
            open.admit(("unresolvable.invalid", 80), (true, soon()), worker())
                .unwrap()
                .is_none()
        );
        let picky = Guard {
            allow: Some(Arc::new(|host: &str, port| {
                host != "blocked.test" && port != 25
            })),
            ..Guard::default()
        };
        picky
            .admit(("Blocked.Test.", 80), (true, soon()), worker())
            .unwrap_err();
        picky
            .admit(("1.1.1.1", 25), (true, soon()), worker())
            .unwrap_err();
        picky
            .admit(("127.0.0.1", 80), (true, soon()), worker())
            .unwrap();
    }

    #[test]
    fn a_host_reaches_a_filter_or_a_proxy_only_as_a_plain_name_or_address() {
        assert_eq!(normal("[::1]").unwrap(), "::1");
        assert_eq!(normal("Shop.Test.").unwrap(), "shop.test");
        let injected = [
            "a\r\nX-Evil: 1",
            "shop.test/x",
            "a b",
            "",
            "*.test",
            "shop.test:80",
        ];
        for host in injected {
            assert!(normal(host).is_err(), "{host:?} passed");
        }
    }
}

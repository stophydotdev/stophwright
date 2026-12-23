//! Reaching an address within a deadline, giving up at once when the context closes, and
//! looking a name up within a deadline: neither the network nor the resolver holds a relay
//! worker past either.

use std::io;
use std::net::{SocketAddr, TcpStream};
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::{AddressFamily, SocketFlags, SocketType, connect, socket_with, sockopt};

const CHECK: Duration = Duration::from_millis(50);

/// Connects to `address`, giving up at `until` or as soon as `cut` says so.
pub(crate) fn dial(
    address: SocketAddr,
    until: Instant,
    cut: &dyn Fn() -> bool,
) -> io::Result<TcpStream> {
    let family = match address {
        SocketAddr::V4(_) => AddressFamily::INET,
        SocketAddr::V6(_) => AddressFamily::INET6,
    };
    let socket = nonblocking(family)?;
    match connect(&socket, &address) {
        Ok(()) => return blocking(socket),
        Err(rustix::io::Errno::INPROGRESS | rustix::io::Errno::INTR) => {}
        Err(error) => return Err(error.into()),
    }
    while !cut() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let wait = Timespec::try_from(left.min(CHECK)).map_err(io::Error::other)?;
        let mut asked = [PollFd::new(&socket, PollFlags::OUT)];
        match poll(&mut asked, Some(&wait)) {
            Ok(0) | Err(rustix::io::Errno::INTR) => {}
            Ok(_) => {
                sockopt::socket_error(&socket)??;
                return blocking(socket);
            }
            Err(error) => return Err(error.into()),
        }
    }
    Err(io::Error::other("the context closed"))
}

/// The shortest turn an attempt gets, unless less than twice this is left: long enough for a
/// distant handshake and a lost first SYN.
const LEAST_TURN: Duration = Duration::from_secs(3);

/// The deadline of one of `left` attempts still to make before `until`.
///
/// An even part of what is left keeps one address that never answers from taking the time the
/// others need; [`LEAST_TURN`] keeps many addresses from cutting every turn below a healthy round
/// trip.
pub(crate) fn turn(until: Instant, left: usize) -> Instant {
    let rest = until.saturating_duration_since(Instant::now());
    let even = rest / u32::try_from(left.max(1)).unwrap_or(u32::MAX);
    Instant::now() + even.max((rest / 2).min(LEAST_TURN))
}

/// Connects to the first of `addresses` that answers, each tried for its [`turn`].
pub(crate) fn dial_any(
    addresses: &[SocketAddr],
    until: Instant,
    cut: &dyn Fn() -> bool,
) -> io::Result<TcpStream> {
    let mut stream = Err(io::Error::new(io::ErrorKind::NotFound, "no address"));
    for (tried, address) in addresses.iter().enumerate() {
        stream = dial(*address, turn(until, addresses.len() - tried), cut);
        if stream.is_ok() || cut() || Instant::now() >= until {
            break;
        }
    }
    stream
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn nonblocking(family: AddressFamily) -> io::Result<OwnedFd> {
    let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
    Ok(socket_with(family, SocketType::STREAM, flags, None)?)
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn nonblocking(family: AddressFamily) -> io::Result<OwnedFd> {
    let socket = socket_with(family, SocketType::STREAM, SocketFlags::empty(), None)?;
    rustix::io::fcntl_setfd(&socket, rustix::io::FdFlags::CLOEXEC)?;
    rustix::io::ioctl_fionbio(&socket, true)?;
    Ok(socket)
}

fn blocking(socket: OwnedFd) -> io::Result<TcpStream> {
    let stream = TcpStream::from(socket);
    stream.set_nonblocking(false)?;
    Ok(stream)
}

#[cfg(test)]
pub(crate) fn unanswered() -> (OwnedFd, Vec<TcpStream>, SocketAddr) {
    use rustix::net::{bind, listen, socket};
    let socket = socket(AddressFamily::INET, SocketType::STREAM, None).unwrap();
    bind(&socket, &SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    listen(&socket, 1).unwrap();
    let address = rustix::net::getsockname(&socket).unwrap();
    let address = SocketAddr::try_from(address).unwrap();
    let filled = (0..6)
        .filter_map(|_| TcpStream::connect_timeout(&address, Duration::from_millis(200)).ok())
        .collect();
    (socket, filled, address)
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::{LEAST_TURN, dial, turn};
    use crate::net::proxy::lookup::{Lookups, Worker, resolve};

    #[test]
    fn many_addresses_still_give_each_turn_time_for_a_handshake() {
        let until = Instant::now() + Duration::from_secs(20);
        let first = turn(until, 64).saturating_duration_since(Instant::now());
        assert!(first + Duration::from_millis(50) > LEAST_TURN, "{first:?}");
        let short = Instant::now() + Duration::from_secs(2);
        let half = turn(short, 2).saturating_duration_since(Instant::now());
        assert!(half <= Duration::from_secs(1), "{half:?}");
    }

    #[test]
    fn a_connection_ends_when_its_context_closes_and_a_lookup_by_its_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        dial(listener.local_addr().unwrap(), until, &|| false).unwrap();
        let (_queue, _filled, unanswered) = super::unanswered();
        let cut = AtomicBool::new(false);
        let started = Instant::now();
        let close_soon = || {
            std::thread::sleep(Duration::from_millis(200));
            cut.store(true, Ordering::SeqCst);
        };
        std::thread::scope(|scope| {
            scope.spawn(close_soon);
            dial(unanswered, until, &|| cut.load(Ordering::SeqCst)).unwrap_err();
        });
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        let lookups = Lookups::default();
        let worker = Worker {
            lookups: &lookups,
            cut: &|| false,
        };
        let soon = Instant::now() + Duration::from_secs(5);
        let found = resolve("localhost", 80, soon, worker).unwrap();
        assert!(found.iter().all(|address| address.ip().is_loopback()));
        resolve("example.test", 80, Instant::now(), worker).unwrap_err();
    }
}

//! Looking names up within a deadline: on threads of their own, at most a few at once for
//! the process and for each context, so neither a slow resolver nor a closed context holds a
//! relay worker, and a resolver that hangs cannot pile up threads.

use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const CHECK: Duration = Duration::from_millis(50);

/// Lookups waited for now across the process. A lookup's place is given back as soon as its
/// caller stops waiting, though its thread may run on: `getaddrinfo` cannot be stopped.
static LOOKUPS: AtomicUsize = AtomicUsize::new(0);

/// The most lookup threads a resolver runs at once, waited for or left behind by a caller
/// that gave up, so a resolver that hangs cannot pile up threads.
const MOST_THREADS: usize = 64;

/// Looks names up with `lookup`, on at most `most` threads at once.
pub(crate) struct Resolver {
    threads: Arc<AtomicUsize>,
    most: usize,
    lookup: fn(&str, u16) -> io::Result<Vec<SocketAddr>>,
}

/// The system's resolver, through `getaddrinfo`.
static SYSTEM: LazyLock<Resolver> = LazyLock::new(|| Resolver {
    threads: Arc::default(),
    most: MOST_THREADS,
    lookup: |host, port| (host, port).to_socket_addrs().map(Iterator::collect),
});

/// A lookup thread's place among its resolver's, given back when the thread ends.
struct Running(Arc<AtomicUsize>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

const MOST_LOOKUPS: usize = 32;

const MOST_LOOKUPS_EACH: usize = 4;

#[derive(Default)]
pub(crate) struct Lookups(Arc<AtomicUsize>);

/// What a relay worker's waits answer to: its context's lookups, and whether the context
/// closed, which ends every wait at once.
#[derive(Clone, Copy)]
pub(crate) struct Worker<'a> {
    pub(crate) lookups: &'a Lookups,
    pub(crate) cut: &'a dyn Fn() -> bool,
}

/// A lookup's place among the process's and its context's, given back when its caller stops
/// waiting.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
        LOOKUPS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn claim(count: &AtomicUsize, most: usize) -> bool {
    let more = |now: usize| (now < most).then_some(now + 1);
    count
        .try_update(Ordering::SeqCst, Ordering::SeqCst, more)
        .is_ok()
}

fn take(lookups: &Lookups) -> Option<Slot> {
    if !claim(&LOOKUPS, MOST_LOOKUPS) {
        return None;
    }
    if claim(&lookups.0, MOST_LOOKUPS_EACH) {
        return Some(Slot(Arc::clone(&lookups.0)));
    }
    LOOKUPS.fetch_sub(1, Ordering::SeqCst);
    None
}

fn slot(lookups: &Lookups, until: Instant, cut: &dyn Fn() -> bool) -> io::Result<Slot> {
    loop {
        if let Some(slot) = take(lookups) {
            return Ok(slot);
        }
        waited(until, cut)?;
        thread::sleep(CHECK);
    }
}

fn waited(until: Instant, cut: &dyn Fn() -> bool) -> io::Result<()> {
    if cut() {
        return Err(io::Error::other("the context closed"));
    }
    if Instant::now() >= until {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the name lookup took too long",
        ));
    }
    Ok(())
}

/// The addresses of `host:port`, looked up on a thread of its own, so the wait ends by `until`, or
/// as soon as the context closes, whatever the resolver does.
pub(crate) fn resolve(
    host: &str,
    port: u16,
    until: Instant,
    worker: Worker<'_>,
) -> io::Result<Vec<SocketAddr>> {
    resolve_on(&SYSTEM, (host, port), until, worker)
}

/// The caller's place goes back when it stops waiting; the thread's only when the thread ends, and
/// no thread starts while the resolver runs its most.
fn resolve_on(
    resolver: &Resolver,
    (host, port): (&str, u16),
    until: Instant,
    worker: Worker<'_>,
) -> io::Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let _waiting = slot(worker.lookups, until, worker.cut)?;
    while !claim(&resolver.threads, resolver.most) {
        waited(until, worker.cut)?;
        thread::sleep(CHECK);
    }
    let running = Running(Arc::clone(&resolver.threads));
    let (send, receive) = mpsc::channel();
    let (name, lookup) = (host.to_owned(), resolver.lookup);
    let looked_up = move || {
        send.send(lookup(&name, port)).ok();
        drop(running);
    };
    thread::Builder::new()
        .name("stophwright-resolve".to_owned())
        .spawn(looked_up)?;
    loop {
        waited(until, worker.cut)?;
        let left = until.saturating_duration_since(Instant::now());
        match receive.recv_timeout(left.min(CHECK)) {
            Ok(found) => return found,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("the lookup ended"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::{Lookups, MOST_LOOKUPS_EACH, Resolver, Worker, resolve_on, slot};

    /// Whether [`stalled`] hangs.
    static STALLED: AtomicBool = AtomicBool::new(true);

    /// A resolver that hangs until [`STALLED`] clears.
    #[expect(clippy::unnecessary_wraps, reason = "a resolver's lookup can fail")]
    fn stalled(_: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
        while STALLED.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(Vec::new())
    }

    #[test]
    fn a_context_runs_at_most_its_lookups_and_stops_waiting_once_it_closes() {
        let lookups = Lookups::default();
        let soon = Instant::now() + Duration::from_secs(5);
        let held: Vec<_> = (0..MOST_LOOKUPS_EACH)
            .map(|_| slot(&lookups, soon, &|| false).unwrap())
            .collect();
        let started = Instant::now();
        assert!(
            slot(&lookups, soon, &|| true).is_err(),
            "a fifth lookup started"
        );
        assert!(started.elapsed() < Duration::from_millis(200));
        drop(held);
        assert_eq!(lookups.0.load(Ordering::SeqCst), 0);
        slot(&lookups, soon, &|| false).unwrap();
    }

    #[test]
    fn a_hung_resolver_keeps_no_lookup_place_and_at_most_its_threads() {
        let lookups = Lookups::default();
        let worker = Worker {
            lookups: &lookups,
            cut: &|| false,
        };
        let hung = Resolver {
            threads: Arc::default(),
            most: 3,
            lookup: stalled,
        };
        for _ in 0..MOST_LOOKUPS_EACH * 2 {
            let until = Instant::now() + Duration::from_millis(60);
            resolve_on(&hung, ("hung.test", 80), until, worker).unwrap_err();
        }
        assert_eq!(
            lookups.0.load(Ordering::SeqCst),
            0,
            "a lookup past its deadline kept its place"
        );
        assert_eq!(
            hung.threads.load(Ordering::SeqCst),
            3,
            "the threads outgrew their bound"
        );
        let answering = Resolver {
            threads: Arc::default(),
            most: 3,
            lookup: |_, port| Ok(vec![SocketAddr::from(([192, 0, 2, 1], port))]),
        };
        let soon = Instant::now() + Duration::from_secs(1);
        let found = resolve_on(&answering, ("next.test", 80), soon, worker);
        assert!(
            found.is_ok(),
            "a new lookup did not proceed: {:?}",
            found.err()
        );
        STALLED.store(false, Ordering::SeqCst);
    }
}

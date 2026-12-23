//! The bytes a proxy carried for one browser context: what the relay sent the upstream and
//! got back, its handshake included, as a proxy that bills by the gigabyte counts them.

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Bytes a proxy carried.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Bytes {
    /// What went to the proxy: requests, uploads and handshakes.
    pub sent: u64,
    /// What came back from it.
    pub received: u64,
}

impl Bytes {
    /// Both ways together, as proxies bill them.
    #[must_use]
    pub const fn total(&self) -> u64 {
        self.sent.saturating_add(self.received)
    }
}

/// Counts bytes from the threads of every connection of one context.
#[derive(Debug, Default)]
pub(crate) struct Traffic {
    sent: AtomicU64,
    received: AtomicU64,
    open: AtomicU64,
    /// Held to wait for, and to say, that no connection is open.
    idle: Mutex<()>,
    ended: Condvar,
}

impl Traffic {
    pub(crate) const fn new() -> Self {
        Self {
            sent: AtomicU64::new(0),
            received: AtomicU64::new(0),
            open: AtomicU64::new(0),
            idle: Mutex::new(()),
            ended: Condvar::new(),
        }
    }

    pub(crate) fn sent(&self, bytes: usize) {
        self.sent.fetch_add(as_u64(bytes), Ordering::Relaxed);
    }

    pub(crate) fn received(&self, bytes: usize) {
        self.received.fetch_add(as_u64(bytes), Ordering::Relaxed);
    }

    /// Counts one more connection open, unless `cap` are already.
    pub(crate) fn claim(&self, cap: u64) -> bool {
        let more = |open: u64| (open < cap).then_some(open + 1);
        self.open
            .try_update(Ordering::SeqCst, Ordering::SeqCst, more)
            .is_ok()
    }

    pub(crate) fn release(&self) {
        if self.open.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
            self.ended.notify_all();
        }
    }

    /// Returns once no connection is open, or once `limit` passes.
    pub(crate) fn wait_idle(&self, limit: Duration) {
        let idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        let open = |(): &mut ()| self.open() != 0;
        let waited = self.ended.wait_timeout_while(idle, limit, open);
        drop(waited.unwrap_or_else(PoisonError::into_inner));
    }

    pub(crate) fn open(&self) -> u64 {
        self.open.load(Ordering::SeqCst)
    }

    pub(crate) fn bytes(&self) -> Bytes {
        Bytes {
            sent: self.sent.load(Ordering::Relaxed),
            received: self.received.load(Ordering::Relaxed),
        }
    }
}

fn as_u64(bytes: usize) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

/// A stream whose reads and writes count against `traffic`.
pub(crate) struct Counted<'a, S> {
    pub(crate) stream: &'a mut S,
    pub(crate) traffic: &'a Traffic,
}

impl<S: Read> Read for Counted<'_, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.stream.read(buf)?;
        self.traffic.received(read);
        Ok(read)
    }
}

impl<S: Write> Write for Counted<'_, S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.stream.write(buf)?;
        self.traffic.sent(written);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use super::Traffic;

    /// Ends two connections in turn, each counting its last bytes first.
    fn end_two(traffic: &Traffic) {
        for _ in 0..2 {
            thread::sleep(Duration::from_millis(20));
            traffic.received(3);
            traffic.release();
        }
    }

    #[test]
    fn a_wait_ends_with_the_last_connection_and_its_bytes_counted() {
        let traffic = Traffic::new();
        assert!(traffic.claim(2) && traffic.claim(2));
        let started = Instant::now();
        traffic.wait_idle(Duration::from_millis(20));
        assert!(started.elapsed() >= Duration::from_millis(20));
        assert_eq!(traffic.open(), 2);
        thread::scope(|scope| {
            scope.spawn(|| end_two(&traffic));
            traffic.wait_idle(Duration::from_secs(10));
            assert_eq!((traffic.open(), traffic.bytes().received), (0, 6));
        });
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

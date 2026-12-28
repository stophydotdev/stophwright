//! Moving a tunnel's bytes between its two sockets.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::thread;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use super::relay::{IDLE_TIMEOUT, MAX_WORKERS, WORKERS};
use super::traffic::Traffic;

/// Copies both ways until each side finishes, passing each end-of-stream along.
///
/// On Linux one thread moves both ways through the kernel. Elsewhere, or where the kernel cannot
/// splice these sockets, each way copies on a thread of its own, which counts among the relay's
/// workers: without one free the tunnel fails.
pub(crate) fn pipe(client: &TcpStream, site: &TcpStream, traffic: &Traffic) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if splice::both(client, site, traffic)? {
        return Ok(());
    }
    let (from_client, to_site) = (client.try_clone()?, site.try_clone()?);
    let permit = Permit::claim(&WORKERS, MAX_WORKERS)
        .ok_or_else(|| io::Error::other("no relay worker free"))?;
    let upload = thread::Builder::new().spawn(move || pass(&from_client, &to_site))?;
    traffic.received(pass(site, client));
    traffic.sent(upload.join().unwrap_or(0));
    drop(permit);
    Ok(())
}

/// One of `count`'s places, given back when it drops, however its holder ends.
struct Permit<'a>(&'a Traffic);

impl<'a> Permit<'a> {
    fn claim(count: &'a Traffic, most: u64) -> Option<Self> {
        count.claim(most).then(|| Self(count))
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// Copies until `from` ends, either side fails or the tunnel idles past its timeout, then ends
/// `to`'s side. Returns how many bytes it copied.
fn pass(mut from: &TcpStream, mut to: &TcpStream) -> usize {
    let mut buffer = vec![0; 64 * 1024];
    let mut copied = 0_usize;
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let chunk = buffer.get(..read).unwrap_or_default();
        if to.write_all(chunk).is_err() {
            break;
        }
        copied = copied.saturating_add(read);
    }
    to.shutdown(Shutdown::Write).ok();
    copied
}

/// A socket to wait for, and whether to read from it or write to it.
type Wait<'a> = (&'a TcpStream, PollFlags);

/// Waits for any of `waits`, or says `false` once the tunnel idled past its timeout.
fn ready(waits: &[Wait<'_>]) -> io::Result<bool> {
    let idle = Timespec {
        tv_sec: i64::try_from(IDLE_TIMEOUT.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: 0,
    };
    let mut asked: Vec<_> = waits
        .iter()
        .map(|&(socket, how)| PollFd::new(socket, how))
        .collect();
    match poll(&mut asked, Some(&idle)) {
        Ok(0) => Ok(false),
        Ok(_) | Err(Errno::INTR) => Ok(true),
        Err(error) => Err(error.into()),
    }
}

#[cfg(target_os = "linux")]
mod splice;
pub(crate) mod tls;

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::thread;

    use super::Traffic;

    pub(super) fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (near, listener.accept().unwrap().0)
    }

    /// Sends bytes both ways through `tunnel`, given its two sockets, and returns how many went up
    /// and came down.
    pub(super) fn carries_every_byte(
        tunnel: impl FnOnce(TcpStream, TcpStream) + Send + 'static,
    ) -> [u64; 2] {
        let ((mut browser, client), (site, mut origin)) = (pair(), pair());
        let piped = thread::spawn(move || tunnel(client, site));
        let download: Vec<u8> = (0..3_000_000_u32).map(|n| n.to_le_bytes()[1]).collect();
        let upload = b"GET / HTTP/1.1\r\n\r\n".repeat(5_000);
        let sent = download.clone();
        let origin_side = thread::spawn(move || {
            let mut got = Vec::new();
            origin.read_to_end(&mut got).unwrap();
            origin.write_all(&sent).unwrap();
            origin.shutdown(Shutdown::Write).unwrap();
            got
        });
        browser.write_all(&upload).unwrap();
        browser.shutdown(Shutdown::Write).unwrap();
        let mut got = Vec::new();
        browser.read_to_end(&mut got).unwrap();
        assert_eq!(origin_side.join().unwrap(), upload);
        assert!(got == download, "{} of {} bytes", got.len(), download.len());
        piped.join().unwrap();
        [upload.len(), download.len()].map(|length| u64::try_from(length).unwrap())
    }

    #[test]
    fn a_tunnel_carries_every_byte_both_ways_and_passes_each_end_along() {
        let traffic = Arc::new(Traffic::default());
        let counted = Arc::clone(&traffic);
        let lengths = carries_every_byte(move |client, site| {
            super::pipe(&client, &site, &counted).unwrap();
        });
        let bytes = traffic.bytes();
        assert_eq!([bytes.sent, bytes.received], lengths);
    }

    #[test]
    fn a_permit_comes_back_however_its_holder_ends() {
        let count = Traffic::default();
        let ended = std::panic::catch_unwind(|| {
            let _permit = super::Permit::claim(&count, 1).unwrap();
            assert!(super::Permit::claim(&count, 1).is_none());
            panic!("the copy failed");
        });
        ended.unwrap_err();
        assert_eq!(count.open(), 0, "a permit leaked");
    }
}

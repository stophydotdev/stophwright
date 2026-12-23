//! The tunnels a context holds open: the browser's and the upstream's socket of each, until
//! the context closes.

use std::collections::HashMap;
use std::io;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Once the context closes, every socket here is shut and none may join.
#[derive(Default)]
pub(crate) struct Tunnels {
    next: AtomicU64,
    open: Mutex<Registry>,
}

#[derive(Default)]
struct Registry {
    closed: bool,
    sockets: HashMap<u64, Vec<TcpStream>>,
}

/// A tunnel's place in [`Tunnels`], given up when it drops.
pub(crate) struct Held<'a>(&'a Tunnels, u64);

fn closed() -> io::Error {
    io::Error::other("the context closed")
}

impl Tunnels {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is_cut(&self) -> bool {
        self.lock().closed
    }

    /// Holds a handle on the browser's socket of a new tunnel, before it asks for anything,
    /// so a context that closes while the tunnel negotiates or reaches the upstream cuts it
    /// too. Refused once the context closed.
    pub(crate) fn hold(&self, client: &TcpStream) -> io::Result<Held<'_>> {
        let handle = client.try_clone()?;
        let mut open = self.lock();
        if open.closed {
            return Err(closed());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        open.sockets.insert(id, vec![handle]);
        Ok(Held(self, id))
    }

    /// Ends every tunnel both ways, so its threads count their last bytes and stop, and no tunnel
    /// joins after. A tunnel cannot tell a browser that half-closed from one that went, so only the
    /// context, once closed, says its tunnels are done.
    pub(crate) fn cut(&self) {
        let mut open = self.lock();
        open.closed = true;
        for socket in open.sockets.values().flatten() {
            socket.shutdown(Shutdown::Both).ok();
        }
    }
}

impl Held<'_> {
    /// Adds the tunnel's upstream socket, or shuts it at once when the context closed while
    /// the tunnel reached the upstream.
    pub(crate) fn add(&self, site: &TcpStream) -> io::Result<()> {
        let handle = site.try_clone()?;
        let mut open = self.0.lock();
        if open.closed {
            site.shutdown(Shutdown::Both).ok();
            return Err(closed());
        }
        if let Some(sockets) = open.sockets.get_mut(&self.1) {
            sockets.push(handle);
        }
        Ok(())
    }

    /// Shuts the upstream socket added last, one whose handshake failed, so a tunnel that tried
    /// several holds only the one it uses.
    pub(crate) fn forget_last(&self) {
        let mut open = self.0.lock();
        let sockets = open
            .sockets
            .get_mut(&self.1)
            .filter(|sockets| sockets.len() > 1);
        if let Some(site) = sockets.and_then(Vec::pop) {
            site.shutdown(Shutdown::Both).ok();
        }
    }

    /// How many sockets the tunnel holds, the browser's included.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        let open = self.0.lock();
        open.sockets.get(&self.1).map_or(0, Vec::len)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut open = self.0.lock();
        open.sockets.remove(&self.1);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};

    use super::Tunnels;

    #[test]
    fn a_cut_ends_held_tunnels_and_lets_none_join_after() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pair = || {
            let far = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            (far, listener.accept().unwrap().0)
        };
        let ((mut browser, near), (mut upstream, site)) = (pair(), pair());
        let tunnels = Tunnels::default();
        let held = tunnels.hold(&near).unwrap();
        tunnels.cut();
        assert_eq!(
            browser.read(&mut [0; 8]).unwrap(),
            0,
            "the held tunnel was not cut"
        );
        assert!(held.add(&site).is_err(), "an upstream joined after the cut");
        assert_eq!(
            upstream.read(&mut [0; 8]).unwrap(),
            0,
            "the late upstream was left open"
        );
        let (_, late) = pair();
        assert!(
            tunnels.hold(&late).is_err(),
            "a tunnel joined after the cut"
        );
        drop(held);
        assert!(tunnels.open.lock().unwrap().sockets.is_empty());
    }
}

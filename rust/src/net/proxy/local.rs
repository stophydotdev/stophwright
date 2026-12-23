//! The relay one browser context's proxy runs through, served on threads of this process for
//! as long as the context lives.

use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::geteuid;

use super::Upstream;
use super::guard::{Guard, Refusals};
use super::lookup::Worker;
use super::reach;
use super::relay::{failed, hand_off};
use super::traffic::Bytes;
use super::tunnel::Resolved;

/// A SOCKS5 listener on 127.0.0.1 without a login, opening each connection through the
/// upstream with its login. Dropping it stops taking connections; open ones end with the
/// context's sockets.
pub(crate) struct Local {
    port: u16,
    stop: Arc<AtomicBool>,
    upstream: Arc<Resolved>,
}

impl Local {
    /// With no `upstream`, the relay reaches each target itself.
    pub(crate) fn start(upstream: Option<&Upstream>, guard: Guard) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let upstream = Arc::new(Resolved::new(upstream.cloned(), guard));
        if upstream.upstream.is_some() {
            let ahead = Arc::clone(&upstream);
            thread::spawn(move || open_ahead(&ahead));
        }
        let serving = Arc::clone(&upstream);
        thread::spawn(move || serve(&listener, &serving, &stopped));
        Ok(Self {
            port,
            stop,
            upstream,
        })
    }

    pub(crate) fn bytes(&self) -> Bytes {
        self.upstream.traffic.bytes()
    }

    pub(crate) fn refusals(&self) -> Refusals {
        self.upstream.guard.refusals.clone()
    }

    /// Ends every tunnel still open, then returns what the upstream carried once each
    /// counted its last bytes, or once `grace` passed. Call it once the context closed:
    /// nothing it sends after counts.
    pub(crate) fn finish(&self, grace: Duration) -> Bytes {
        self.upstream.tunnels.cut();
        let traffic = &self.upstream.traffic;
        traffic.wait_idle(grace);
        traffic.bytes()
    }

    pub(crate) fn upstream(&self) -> Upstream {
        Upstream::local(self.port)
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        self.upstream.tunnels.cut();
        self.stop.store(true, Ordering::SeqCst);
        let listener = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        TcpStream::connect_timeout(&listener, Duration::from_secs(1)).ok();
    }
}

/// Opens a socket to the upstream for the context's first tunnel, while the browser still
/// makes the context. It tries no longer than a socket opened ahead is used for, so the
/// thread ends soon after its context, whatever the upstream does.
fn open_ahead(resolved: &Resolved) {
    let Some(upstream) = &resolved.upstream else {
        return;
    };
    let until = Instant::now() + reach::AHEAD_KEPT;
    let cut = || resolved.tunnels.is_cut();
    let worker = Worker {
        lookups: &resolved.lookups,
        cut: &cut,
    };
    if let Ok(stream) = reach::reach_proxy(upstream, until, worker) {
        resolved.ahead.keep(stream);
    }
}

fn serve(listener: &TcpListener, upstream: &Arc<Resolved>, stop: &AtomicBool) {
    let user = geteuid().as_raw();
    for client in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if let Ok(client) = client {
            hand_off(client, upstream, user);
        }
    }
}

#[cfg(test)]
mod tests;

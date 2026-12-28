//! Both ways of a tunnel on one thread, through the TLS that the site's side speaks.

use std::io::{self, BufRead, Read, Write};
use std::net::{Shutdown, TcpStream};

use rustix::event::PollFlags;
use rustls::{ConnectionCommon, SideData};

use super::super::traffic::{Counted, Traffic};
use super::{Wait, ready};

/// The most plaintext one TLS record holds.
const RECORD: usize = 16 * 1024;

struct Tunnel<'a, D> {
    client: &'a TcpStream,
    site: &'a TcpStream,
    tls: &'a mut ConnectionCommon<D>,
    traffic: &'a Traffic,
    buffer: Vec<u8>,
    client_ended: bool,
}

impl<'a, D: SideData> Tunnel<'a, D> {
    /// One step from the client to the site: `false` once the client ended and the site was told.
    fn upload(&mut self) -> io::Result<bool> {
        let (mut client, mut site) = (self.client, self.site);
        if self.tls.wants_write() {
            let stream = &mut site;
            let traffic = self.traffic;
            self.tls.write_tls(&mut Counted { stream, traffic })?;
            return Ok(true);
        }
        if self.client_ended {
            return Ok(false);
        }
        let read = client.read(&mut self.buffer)?;
        if read == 0 {
            self.tls.send_close_notify();
            self.client_ended = true;
        }
        let chunk = self.buffer.get(..read).unwrap_or_default();
        self.tls.writer().write_all(chunk)?;
        Ok(true)
    }

    /// One step from the site to the client: `false` once the site ended.
    fn download(&mut self) -> io::Result<bool> {
        let (mut client, mut site) = (self.client, self.site);
        let mut reader = self.tls.reader();
        match reader.fill_buf() {
            Ok([]) => Ok(false),
            Ok(chunk) => {
                let written = client.write(chunk)?;
                reader.consume(written);
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let stream = &mut site;
                let traffic = self.traffic;
                self.tls.read_tls(&mut Counted { stream, traffic })?;
                let read = self.tls.process_new_packets();
                read.map(|_| true).map_err(io::Error::other)
            }
            Err(error) => Err(error),
        }
    }

    fn upload_waits(&self) -> Wait<'a> {
        if self.tls.wants_write() {
            (self.site, PollFlags::OUT)
        } else {
            (self.client, PollFlags::IN)
        }
    }

    fn download_waits(&mut self) -> Wait<'a> {
        if self.tls.reader().fill_buf().is_ok() {
            (self.client, PollFlags::OUT)
        } else {
            (self.site, PollFlags::IN)
        }
    }
}

/// Copies both ways until each side finishes, passing each end-of-stream along, or until the
/// tunnel idles past its timeout. `traffic` counts what crosses the site's socket, TLS included.
pub(crate) fn pipe<D: SideData>(
    client: &TcpStream,
    site: &TcpStream,
    tls: &mut ConnectionCommon<D>,
    traffic: &Traffic,
) -> io::Result<()> {
    client.set_nonblocking(true)?;
    site.set_nonblocking(true)?;
    let mut tunnel = Tunnel {
        client,
        site,
        tls,
        traffic,
        buffer: vec![0; RECORD],
        client_ended: false,
    };
    let (mut up, mut down) = (true, true);
    loop {
        if up && !goes_on(|| tunnel.upload()) {
            up = false;
            site.shutdown(Shutdown::Write).ok();
        }
        if down && !goes_on(|| tunnel.download()) {
            down = false;
            client.shutdown(Shutdown::Write).ok();
        }
        let waits = [
            up.then(|| tunnel.upload_waits()),
            down.then(|| tunnel.download_waits()),
        ];
        let waits: Vec<_> = waits.into_iter().flatten().collect();
        if waits.is_empty() {
            return Ok(());
        }
        if !ready(&waits)? {
            client.shutdown(Shutdown::Both).ok();
            site.shutdown(Shutdown::Both).ok();
            return Ok(());
        }
    }
}

/// Takes steps until one would have to wait, or says `false` once the way ended or failed.
fn goes_on(mut step: impl FnMut() -> io::Result<bool>) -> bool {
    loop {
        match step() {
            Ok(true) => {}
            Ok(false) => return false,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return error.kind() == io::ErrorKind::WouldBlock,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::super::tests::{carries_every_byte, pair};
    use super::{Traffic, pipe};
    use crate::testing::tls::{TRUSTED, accept};

    #[test]
    fn a_tunnel_inside_tls_carries_every_byte_both_ways_and_passes_each_end_along() {
        carries_every_byte(|client, site| {
            let (near, far) = pair();
            let traffic = Traffic::default();
            let ending =
                thread::spawn(move || pipe(&site, &far, &mut accept(TRUSTED), &traffic).unwrap());
            let mut tls = crate::net::tls::client("localhost").unwrap();
            tls.complete_io(&mut &near).unwrap();
            pipe(&client, &near, &mut tls, &Traffic::default()).unwrap();
            ending.join().unwrap();
        });
    }
}

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::ops::Deref;

use rustls::{ClientConnection, StreamOwned};

pub(super) enum Stream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Stream {
    pub(super) fn tls(host: &str, socket: TcpStream) -> Result<Self, String> {
        let session = crate::net::tls::client(host).map_err(|error| error.to_string())?;
        Ok(Self::Tls(Box::new(StreamOwned::new(session, socket))))
    }
}

impl Deref for Stream {
    type Target = TcpStream;

    /// TLS may hold decrypted bytes the socket no longer shows, so a wait must first read until
    /// nothing is left.
    fn deref(&self) -> &TcpStream {
        match self {
            Self::Plain(socket) => socket,
            Self::Tls(tls) => tls.get_ref(),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(buf),
            Self::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.write(buf),
            Self::Tls(tls) => tls.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(socket) => socket.flush(),
            Self::Tls(tls) => tls.flush(),
        }
    }
}

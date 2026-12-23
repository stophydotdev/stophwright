//! What a SOCKS5 client asks the relay to reach.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, TcpStream};

use super::guard::normal;
use super::handshake::read_array;

/// Reads an RFC 1928 CONNECT request. A name that is not a plain host name is refused, as it goes
/// on into a proxy's `CONNECT` line.
pub(crate) fn read_target(client: &mut TcpStream) -> io::Result<(String, u16)> {
    let [version, command, _, kind] = read_array(client)?;
    if version != 5 {
        return Err(io::Error::other("not SOCKS5"));
    }
    if command != 1 {
        client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0])?;
        return Err(io::Error::other("only CONNECT is relayed"));
    }
    let host = match kind {
        1 => Ipv4Addr::from(read_array::<4>(client)?).to_string(),
        4 => Ipv6Addr::from(read_array::<16>(client)?).to_string(),
        3 => {
            let mut name = vec![0; usize::from(u8::from_be_bytes(read_array(client)?))];
            client.read_exact(&mut name)?;
            let name = String::from_utf8(name).map_err(io::Error::other)?;
            normal(&name)?
        }
        _ => return Err(io::Error::other("unknown SOCKS5 address type")),
    };
    let port = u16::from_be_bytes(read_array(client)?);
    if port == 0 {
        client.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0])?;
        return Err(io::Error::other("port 0"));
    }
    Ok((host, port))
}

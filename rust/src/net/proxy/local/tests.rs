use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use super::Local;
use crate::net::proxy::Upstream;
use crate::net::proxy::guard::Guard;
use crate::net::proxy::traffic::Traffic;
use crate::testing::proxies::{Origin, PASSWORD, Proxy, USER};

/// A client of the relay that asked for a tunnel to `target` and got it.
fn tunnel(local: &Local, target: std::net::SocketAddr) -> TcpStream {
    let mut client = TcpStream::connect(("127.0.0.1", local.upstream().port)).unwrap();
    client.write_all(&[5, 1, 0]).unwrap();
    let mut chosen = [0; 2];
    client.read_exact(&mut chosen).unwrap();
    let mut ask = vec![5, 1, 0, 1];
    let std::net::IpAddr::V4(ip) = target.ip() else {
        panic!("not IPv4")
    };
    ask.extend(ip.octets());
    ask.extend(target.port().to_be_bytes());
    client.write_all(&ask).unwrap();
    let mut reply = [0; 10];
    client.read_exact(&mut reply).unwrap();
    assert_eq!(reply[1], 0, "the relay refused the tunnel");
    client
}

/// Reads until the relay ends the connection; how long that took.
fn ended(mut client: TcpStream) -> Duration {
    let started = Instant::now();
    client
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let mut sink = [0; 1024];
    while matches!(client.read(&mut sink), Ok(1..)) {}
    started.elapsed()
}

#[test]
fn dropping_the_relay_ends_its_tunnels_and_a_silent_client_is_let_go() {
    let origin = Origin::start();
    let upstream = Proxy::http(origin.address);
    let local = Local::start(
        Some(&Upstream::parse(&upstream.url(USER, PASSWORD)).unwrap()),
        Guard::default(),
    )
    .unwrap();
    let silent = TcpStream::connect(("127.0.0.1", local.upstream().port)).unwrap();
    let waited = ended(silent);
    assert!(
        waited > Duration::from_secs(4) && waited < Duration::from_secs(8),
        "{waited:?}"
    );
    let open = tunnel(&local, origin.address);
    drop(local);
    assert!(ended(open) < Duration::from_secs(2));
}

#[test]
fn a_relay_holds_at_most_its_cap_of_tunnels() {
    let traffic = Traffic::default();
    assert!(traffic.claim(2) && traffic.claim(2));
    assert!(!traffic.claim(2));
    traffic.release();
    assert!(traffic.claim(2));
    assert_eq!(traffic.open(), 2);
}

#[test]
fn closing_a_context_while_the_upstream_stalls_its_handshake_leaves_nothing_running() {
    let stalling = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = stalling.local_addr().unwrap();
    let upstream = Upstream::parse(&format!("http://{USER}:{PASSWORD}@{address}")).unwrap();
    let local = Local::start(Some(&upstream), Guard::default()).unwrap();
    let mut client = TcpStream::connect(("127.0.0.1", local.upstream().port)).unwrap();
    client.write_all(&[5, 1, 0]).unwrap();
    client.read_exact(&mut [0; 2]).unwrap();
    client.write_all(&[5, 1, 0, 1, 10, 0, 0, 1, 0, 80]).unwrap();
    let traffic = &local.upstream.traffic;
    let asked = Instant::now();
    while traffic.bytes().sent == 0 {
        assert!(
            asked.elapsed() < Duration::from_secs(5),
            "the relay never asked"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(traffic.open(), 1);
    let closing = Instant::now();
    local.finish(Duration::from_secs(5));
    let took = closing.elapsed();
    assert_eq!(traffic.open(), 0, "a worker still negotiates");
    assert!(took < Duration::from_millis(500), "{took:?}");
    drop(stalling);
}

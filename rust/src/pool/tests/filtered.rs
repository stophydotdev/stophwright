//! Reads and wakes that may reach only public addresses.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::browser::Context;
use crate::error::{Error, ErrorKind};
use crate::pool::Filter;
use crate::pool::{Pool, Read, Settings};
use crate::session::Parked;
use crate::testing;

const SECONDS: Duration = Duration::from_secs(20);

type Load<'a> = dyn Fn(&str) -> Result<String, Error> + 'a;

/// Answers `/hop` with a redirect to `private`, and any other path with a page.
fn answer(mut stream: TcpStream, private: &str) {
    let lines = BufReader::new(&stream).lines().map_while(Result::ok);
    let head: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
    let hops = head
        .first()
        .is_some_and(|first| first.starts_with("GET /hop"));
    let response = if hops {
        format!("HTTP/1.1 302 Found\r\nLocation: {private}\r\nContent-Length: 0\r\n\r\n")
    } else {
        let page = "<title>Public</title>";
        let length = page.len();
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\r\n{page}"
        )
    };
    stream.write_all(response.as_bytes()).ok();
}

/// A server on this machine that answers with a page and counts each connection.
fn private() -> (SocketAddr, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let counting = Arc::clone(&hits);
    let address = testing::listen(move |stream| {
        counting.fetch_add(1, Ordering::SeqCst);
        answer(stream, "/");
    });
    (address, hits)
}

#[test]
fn reads_and_wakes_refuse_a_private_target_or_a_redirect_to_one_and_load_a_public_one() {
    let (private, hits) = private();
    let private = format!("http://{private}/");
    let to = private.clone();
    let site = testing::listen(move |stream| answer(stream, &to));
    let filter = Filter {
        public_only: true,
        public_too: vec![site],
        ..Filter::default()
    };
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let public = format!("http://{site}/");
    let hop = format!("http://{site}/hop");
    let read = |url: &str| {
        let asked = Read {
            url: url.to_owned(),
            deadline: SECONDS,
            filter: filter.clone(),
            ..Read::default()
        };
        pool.read(&asked).map(|outcome| outcome.page.html)
    };
    let fresh = Parked::new(Context::default());
    let wake = |url: &str| {
        let woken = pool.resume(&fresh, Some(url), SECONDS, &filter);
        woken.map(|(page, _)| page.html)
    };
    let loads: [&Load<'_>; 2] = [&read, &wake];
    for load in loads {
        assert!(load(&public).unwrap().contains("<title>Public</title>"));
        for refused in [&private, &hop] {
            let code = load(refused).err().map(|failure| failure.code);
            assert_eq!(code, Some(ErrorKind::Refused), "{refused} loaded");
        }
        let file = load("file:///etc/passwd").err().map(|failure| failure.code);
        assert_eq!(file, Some(ErrorKind::Usage));
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "a page reached this machine"
    );
}

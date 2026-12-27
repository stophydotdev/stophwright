//! Reads and wakes that may reach only public addresses.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::browser::Context;
use crate::error::{Error, ErrorKind};
use crate::pool::{Filter, PageOptions, Pool, Read, Settings, Split};
use crate::session::Parked;
use crate::testing;
use crate::testing::proxies::{PASSWORD, Proxy, USER};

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

#[test]
fn a_split_keeps_a_site_on_its_proxy_and_sends_every_other_host_through_another() {
    let html = "<!doctype html><script>const seen = Promise.allSettled(\
        ['http://api.shop.test/', 'http://cdn.test/', 'http://notshop.test/']\
        .map(url => fetch(url, {mode: 'no-cors'})))</script>";
    let origin = testing::listen(move |mut stream| {
        let lines = BufReader::new(&stream).lines().map_while(Result::ok);
        lines.take_while(|line| !line.is_empty()).for_each(drop);
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close";
        let answer = format!("{head}\r\nContent-Length: {}\r\n\r\n{html}", html.len());
        stream.write_all(answer.as_bytes()).ok();
    });
    let [own, others] = [Proxy::http(origin), Proxy::socks5(origin)];
    let options = PageOptions {
        context: Context {
            proxy: Some(own.url(USER, PASSWORD)),
            timezone: Some("America/New_York".to_owned()),
            ..Context::default()
        },
        filter: Filter {
            split: Some(Split {
                sites: vec!["shop.test".to_owned()],
                others: others.url(USER, PASSWORD),
            }),
            ..Filter::default()
        },
    };
    let shown = format!("{:?}", options.filter);
    assert!(shown.contains("shop.test") && !shown.contains(PASSWORD));
    let pool = Pool::new(Settings::default());
    pool.with_page(SECONDS, &options, |page| {
        page.goto("http://www.shop.test/")?;
        page.evaluate("seen.then(() => true)")
    })
    .unwrap();
    let through = |proxy: &Proxy| {
        let mut targets = proxy.targets();
        targets.sort();
        targets.dedup();
        targets
    };
    assert_eq!(through(&own), ["api.shop.test:80", "www.shop.test:80"]);
    assert_eq!(through(&others), ["cdn.test:80", "notshop.test:80"]);
}

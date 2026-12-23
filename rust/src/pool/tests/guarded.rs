//! Pages that may reach only public addresses, whatever they load or redirect to.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::browser::Context;
use crate::error::ErrorKind;
use crate::net::proxy::Upstream;
use crate::pool::{Filter, PageOptions};
use crate::pool::{Pool, Settings};
use crate::testing;
use crate::testing::proxies::{PASSWORD, Proxy, USER};

const SECONDS: Duration = Duration::from_secs(20);

/// Answers `/hop` with a redirect to the cloud's metadata address, and any other path with
/// a page whose image is on this machine at port `image`.
fn answer(mut stream: TcpStream, image: u16) {
    let lines = BufReader::new(&stream).lines().map_while(Result::ok);
    let head: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
    let hop = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\n\
               Content-Length: 0\r\nConnection: close\r\n\r\n";
    let page = format!(
        "<title>Shop</title><img src=\"http://127.0.0.1:{image}/x.png\" \
         onerror=\"document.title = 'refused'\">"
    );
    let length = page.len();
    let ok = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\
         Connection: close\r\n\r\n{page}"
    );
    let hops = head
        .first()
        .is_some_and(|first| first.starts_with("GET /hop"));
    let response = if hops { hop } else { ok.as_str() };
    stream.write_all(response.as_bytes()).ok();
}

/// A server on this machine that counts each connection and answers none.
fn counted() -> (u16, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let counting = Arc::clone(&hits);
    let address = testing::listen(move |_| {
        counting.fetch_add(1, Ordering::SeqCst);
    });
    (address.port(), hits)
}

#[test]
fn an_image_from_loopback_and_a_redirect_to_link_local_are_both_refused() {
    let (image, hits) = counted();
    let site = testing::listen(move |stream| answer(stream, image));
    let upstream = Proxy::http(site);
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let proxy = upstream.url(USER, PASSWORD);
    let port = Upstream::parse(&proxy).unwrap().port;
    let options = PageOptions {
        context: Context {
            proxy: Some(proxy),
            no_geo: true,
            ..Context::default()
        },
        filter: Filter {
            public_only: true,
            public_too: vec![
                SocketAddr::from(([127, 0, 0, 1], port)),
                SocketAddr::from(([10, 11, 12, 13], 80)),
            ],
            ..Filter::default()
        },
    };
    let (title, hop, shown) = pool
        .with_page(SECONDS, &options, |page| {
            page.goto("http://10.11.12.13/")?;
            let asked = Instant::now();
            while page.title()? != "refused" && asked.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let title = page.title()?;
            let hop = page
                .goto("http://10.11.12.13/hop")
                .err()
                .map(|failure| failure.code);
            Ok((title, hop, page.url()?))
        })
        .unwrap();
    assert_eq!(title, "refused", "the image loaded");
    assert_eq!(
        hop,
        Some(ErrorKind::Refused),
        "the redirect was followed to {shown}"
    );
    let targets = upstream.targets();
    let asked = |host: &str| targets.iter().any(|target| target.starts_with(host));
    assert!(asked("10.11.12.13:80"), "{targets:?}");
    assert!(
        !asked("127.0.0.1:") && !asked("169.254.169.254:"),
        "{targets:?}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let direct = PageOptions {
        filter: Filter {
            public_only: true,
            ..Filter::default()
        },
        ..PageOptions::default()
    };
    let loopback = pool.with_page(SECONDS, &direct, |page| {
        page.goto(&format!("http://127.0.0.1:{image}/"))
    });
    assert_eq!(
        loopback.err().map(|failure| failure.code),
        Some(ErrorKind::Refused)
    );
    let file = pool.with_page(SECONDS, &direct, |page| page.goto("file:///etc/passwd"));
    assert_eq!(
        file.err().map(|failure| failure.code),
        Some(ErrorKind::Usage)
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "a page reached this machine"
    );
}

#[test]
fn a_proxy_on_this_machine_or_its_cloud_is_refused_before_anything_connects() {
    let (port, hits) = counted();
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    for proxy in [
        format!("http://127.0.0.1:{port}"),
        "socks5://169.254.169.254:1080".to_owned(),
    ] {
        let options = PageOptions {
            context: Context {
                proxy: Some(proxy.clone()),
                ..Context::default()
            },
            filter: Filter {
                public_only: true,
                ..Filter::default()
            },
        };
        let refused = pool.with_page(SECONDS, &options, |page| page.goto("http://shop.test/"));
        assert_eq!(
            refused.err().map(|failure| failure.code),
            Some(ErrorKind::Proxy),
            "{proxy}"
        );
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "the proxy on this machine was reached"
    );
}

#[test]
fn a_caller_filter_that_refuses_the_exit_lookup_skips_it() {
    let site = testing::listen(move |stream| answer(stream, 9));
    let upstream = Proxy::http(site);
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let options = PageOptions {
        context: Context {
            proxy: Some(upstream.url(USER, PASSWORD)),
            ..Context::default()
        },
        filter: Filter {
            allow: Some(Arc::new(|host: &str, _| host != "get.geojs.io")),
            ..Filter::default()
        },
    };
    let read = pool.with_page(SECONDS, &options, |page| page.goto("http://shop.test/"));
    assert!(read.is_ok(), "{:?}", read.err());
    let targets = upstream.targets();
    assert!(
        !targets
            .iter()
            .any(|target| target.starts_with("get.geojs.io")),
        "{targets:?}"
    );
}

#[test]
fn a_caller_filter_alone_takes_only_web_addresses() {
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let options = PageOptions {
        filter: Filter {
            allow: Some(Arc::new(|_: &str, _| true)),
            ..Filter::default()
        },
        ..PageOptions::default()
    };
    let file = pool.with_page(SECONDS, &options, |page| page.goto("file:///etc/passwd"));
    assert_eq!(
        file.err().map(|failure| failure.code),
        Some(ErrorKind::Usage)
    );
}

#[test]
fn a_page_cannot_prefetch_or_prerender_what_the_filter_refuses() {
    let (other, hits) = counted();
    let site = testing::listen(move |mut stream| {
        let head = BufReader::new(&stream).lines().map_while(Result::ok);
        head.take_while(|line| !line.is_empty()).for_each(drop);
        let page = format!(
            "<script type=speculationrules>{{\"prefetch\":[{{\"urls\":[\"http://127.0.0.1:{other}/a\"],\
             \"eagerness\":\"immediate\"}}],\"prerender\":[{{\"urls\":[\"http://127.0.0.1:{other}/b\"],\
             \"eagerness\":\"immediate\"}}]}}</script>"
        );
        let length = page.len();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\
             Connection: close\r\n\r\n{page}"
        );
        stream.write_all(response.as_bytes()).ok();
    });
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let reached = |allowed: bool| {
        let options = PageOptions {
            filter: Filter {
                allow: Some(Arc::new(move |_: &str, port| {
                    allowed || port == site.port()
                })),
                ..Filter::default()
            },
            ..PageOptions::default()
        };
        pool.with_page(SECONDS, &options, |page| {
            page.goto(&format!("http://{site}/"))?;
            page.wait(Duration::from_secs(2))
        })
        .unwrap();
        hits.load(Ordering::SeqCst)
    };
    assert_eq!(reached(false), 0);
    assert!(reached(true) > 0, "the page never tried");
}

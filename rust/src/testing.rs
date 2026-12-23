//! What the tests share: a page server, pages as addresses, and proxies in `proxies`.

pub(crate) mod proxies;

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use crate::browser::Launch;
use crate::process::Options;

pub(crate) fn data_url(html: &str) -> String {
    let html = html.replace('%', "%25").replace('#', "%23");
    format!("data:text/html,{html}")
}

pub(crate) fn browser_options() -> Options {
    let chrome = std::env::var_os("STOPHWRIGHT_CHROME")
        .expect("set STOPHWRIGHT_CHROME to a browser to run browser tests");
    Options {
        launch: Launch {
            chrome: Some(chrome.into()),
            ..Launch::default()
        },
        ..Options::default()
    }
}

/// Answers each path with what `pages` makes of it and the server's own port. Chromium runs iframes from `localhost` in a process of their own, as another site than
/// 127.0.0.1.
pub(crate) fn serve(pages: impl Fn(&str, u16) -> String + Send + Sync + 'static) -> u16 {
    listen(move |stream| answer(&stream, &pages)).port()
}

/// Chromium opens some connections it never sends a request on, so each has a thread of its own.
pub(crate) fn listen(answer: impl Fn(TcpStream) + Send + Sync + 'static) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let answer = Arc::new(answer);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = Arc::clone(&answer);
            thread::spawn(move || answer(stream));
        }
    });
    address
}

fn answer(mut stream: &TcpStream, pages: &impl Fn(&str, u16) -> String) {
    let port = stream.local_addr().unwrap().port();
    let mut request = String::new();
    BufReader::new(stream).read_line(&mut request).ok();
    let page = pages(request.split(' ').nth(1).unwrap_or("/"), port);
    let status = if page.is_empty() {
        "404 Not Found"
    } else {
        "200 OK"
    };
    let (head, length) = (format!("HTTP/1.1 {status}"), page.len());
    let head = format!("{head}\r\nContent-Type: text/html\r\nConnection: close");
    let reply = if page.starts_with("HTTP/") {
        page
    } else {
        format!("{head}\r\nContent-Length: {length}\r\n\r\n{page}")
    };
    stream.write_all(reply.as_bytes()).ok();
}

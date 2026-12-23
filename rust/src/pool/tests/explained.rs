//! Errors that tell a caller what was being done, and a refused address from a site that is down.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::thread;
use std::time::Duration;

use crate::error::{Error, ErrorKind};
use crate::pool::{Filter, PageOptions, Pool, Read, Settings};
use crate::testing;

/// Sends `/hop` on to the cloud's metadata address, shows a page at `/`, and holds any other
/// request.
fn answer(mut stream: TcpStream) {
    let mut request = String::new();
    BufReader::new(&stream).read_line(&mut request).ok();
    let head = "Content-Length: 5\r\nConnection: close\r\n";
    match request.split(' ').nth(1).unwrap_or_default() {
        "/" => write!(stream, "HTTP/1.1 200 OK\r\n{head}\r\nhello").ok(),
        "/hop" => {
            let to = "Location: http://169.254.169.254/latest/";
            write!(stream, "HTTP/1.1 302 Found\r\n{to}\r\n{head}\r\nmoved").ok()
        }
        _ => {
            thread::sleep(Duration::from_secs(30));
            None
        }
    };
}

fn pool() -> Pool {
    Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    })
}

#[test]
fn a_refused_address_and_a_redirect_to_one_are_refused_and_a_dead_site_is_not() {
    let site = testing::listen(answer);
    let pool = pool();
    let filter = Filter {
        public_too: vec![site, ([127, 0, 0, 1], 9).into()],
        ..Filter::public()
    };
    let failed = |url: &str, checks: &Filter| -> Error {
        let read = Read {
            url: url.to_owned(),
            filter: checks.clone(),
            deadline: Duration::from_secs(20),
            ..Read::default()
        };
        pool.read(&read).unwrap_err()
    };
    let cases = [
        ("http://10.1.2.3/".to_owned(), "10.1.2.3:80"),
        (format!("http://{site}/hop"), "169.254.169.254:80"),
    ];
    for (url, address) in &cases {
        let refused = failed(url, &filter);
        assert_eq!(refused.kind(), ErrorKind::Refused, "{refused}");
        let message = refused.to_string();
        let rule = "the filter allows only public addresses";
        for part in [url, *address, rule] {
            assert!(message.contains(part), "{message}");
        }
    }
    let named = failed("http://other.test/", &Filter::default().only(["shop.test"]));
    assert_eq!(named.kind(), ErrorKind::Refused, "{named}");
    let dead = failed("http://127.0.0.1:9/", &filter);
    assert_eq!(dead.kind(), ErrorKind::Navigation, "{dead}");
    let unknown = failed("http://nowhere.invalid/", &Filter::public());
    assert_eq!(unknown.kind(), ErrorKind::Navigation, "{unknown}");
}

#[test]
fn a_deadline_says_what_it_cut_short_and_names_no_devtools_method() {
    let site = testing::listen(answer);
    let pool = pool();
    let url = format!("http://{site}/held");
    let deadline = Duration::from_secs(5);
    let read = Read {
        url: url.clone(),
        deadline,
        ..Read::default()
    };
    let late = pool.read(&read).unwrap_err();
    assert_eq!(late.kind(), ErrorKind::Timeout, "{late}");
    assert!(
        late.to_string().contains(&format!("loading {url}")),
        "{late}"
    );

    let options = PageOptions::default();
    let gone = pool.with_page(deadline, &options, |page| {
        page.goto(&format!("http://{site}/"))?;
        thread::sleep(deadline);
        page.screenshot()
    });
    let gone = gone.unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::Timeout, "{gone}");
    assert_eq!(
        gone.to_string(),
        "timeout: taking a screenshot: the deadline passed first"
    );
}

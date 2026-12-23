use std::io::{BufRead, BufReader, Write};
use std::thread;
use std::time::{Duration, Instant};

use crate::browser::Context;
use crate::error::ErrorKind;
use crate::pool::Filter;
use crate::pool::{Pool, Read, Settings};
use crate::session::Parked;
use crate::state::{Item, Origin};
use crate::testing;

const SECONDS: Duration = Duration::from_secs(20);

/// Shows the cookie and localStorage it found in its title, then sets both.
fn pages(_: &str, _: u16) -> String {
    "<title></title><script>document.title = (document.cookie || 'none') + ' ' + \
     (localStorage.getItem('k') || 'none'); document.cookie = 'sid=1'; \
     localStorage.setItem('k', 'v')</script>"
        .to_owned()
}

fn title(html: &str) -> &str {
    html.split("<title>")
        .nth(1)
        .and_then(|rest| rest.split("</title>").next())
        .unwrap_or_default()
}

#[test]
fn a_session_parked_on_one_pool_wakes_from_its_bytes_on_another() {
    let page = format!("http://127.0.0.1:{}/app", testing::serve(pages));
    let settings = || Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    };
    let a = Pool::new(settings());
    let fresh = Parked::new(Context::default());
    assert_eq!(
        a.resume(&fresh, None, SECONDS, &Filter::default())
            .err()
            .map(|failure| failure.code),
        Some(ErrorKind::Usage)
    );
    let (first, parked) = a
        .resume(&fresh, Some(&page), SECONDS, &Filter::default())
        .unwrap();
    assert_eq!(title(&first.html), "none none");
    let bytes = parked.to_bytes();
    drop(a);

    let b = Pool::new(settings());
    let arrived = Parked::from_bytes(&bytes).unwrap();
    assert_eq!(arrived.url.as_deref(), Some(page.as_str()));
    let (second, again) = b
        .resume(&arrived, None, SECONDS, &Filter::default())
        .unwrap();
    assert_eq!(title(&second.html), "sid=1 v");
    assert_eq!(again.state.cookies[0].name, "sid");
    Parked::from_bytes(b"not a session").unwrap_err();
}

#[test]
fn a_session_whose_storage_cannot_be_restored_does_not_wake_logged_out() {
    let page = format!("http://127.0.0.1:{}/app", testing::serve(pages));
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let mut parked = Parked::new(Context::default());
    parked.state.origins = vec![Origin {
        origin: "ftp://files.test".to_owned(),
        items: vec![Item {
            name: "token".to_owned(),
            value: "t1".to_owned(),
        }],
    }];
    let refused = pool
        .resume(&parked, Some(&page), SECONDS, &Filter::default())
        .err()
        .unwrap();
    assert_eq!(refused.code, ErrorKind::Protocol, "{refused}");
    assert!(
        refused.to_string().contains("ftp://files.test"),
        "{refused}"
    );
}

/// Shows the localStorage it found in its title, then keeps its host there.
fn hosts(_: &str, _: u16) -> String {
    "<title></title><script>document.title = localStorage.getItem('k') || 'none'; \
     localStorage.setItem('k', location.hostname);</script>"
        .to_owned()
}

#[test]
fn a_session_keeps_the_storage_of_origins_its_last_read_did_not_show() {
    let port = testing::serve(hosts);
    let (a, b) = (
        format!("http://127.0.0.1:{port}/"),
        format!("http://localhost:{port}/"),
    );
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let fresh = Parked::new(Context::default());
    let (first, on_a) = pool
        .resume(&fresh, Some(&a), SECONDS, &Filter::default())
        .unwrap();
    assert_eq!(title(&first.html), "none");
    let (second, on_b) = pool
        .resume(&on_a, Some(&b), SECONDS, &Filter::default())
        .unwrap();
    assert_eq!(title(&second.html), "none");
    assert_eq!(on_b.state.origins.len(), 2, "{:?}", on_b.state.origins);
    let (third, _) = pool
        .resume(&on_b, Some(&a), SECONDS, &Filter::default())
        .unwrap();
    assert_eq!(title(&third.html), "127.0.0.1");

    let sandboxed = testing::listen(|mut stream| {
        let lines = BufReader::new(&stream).lines().map_while(Result::ok);
        lines.take_while(|line| !line.is_empty()).for_each(drop);
        let page = "<title>sandboxed</title>";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Security-Policy: sandbox \
             allow-scripts\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        stream.write_all(response.as_bytes()).ok();
    });
    let blocked = format!("http://127.0.0.1:{}/", sandboxed.port());
    let blocked = pool.resume(&on_b, Some(&blocked), SECONDS, &Filter::default());
    let failed = blocked.err().unwrap();
    assert_eq!(failed.code, ErrorKind::Protocol, "{failed}");
    assert!(failed.to_string().contains("localStorage"), "{failed}");
}

fn never(_: &str, _: u16) -> String {
    thread::sleep(Duration::from_secs(60));
    String::new()
}

#[test]
fn a_restore_and_read_end_by_a_two_second_deadline_on_a_page_that_never_settles() {
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let up = Read {
        url: "data:text/html,<p>up".to_owned(),
        deadline: SECONDS,
        ..Read::default()
    };
    pool.read(&up).unwrap();
    let page = format!("http://127.0.0.1:{}/", testing::serve(never));
    let deadline = Duration::from_secs(2);
    for origins in [2, 200] {
        let mut parked = Parked::new(Context::default());
        parked.state.origins = (0..origins)
            .map(|n| Origin {
                origin: format!("http://127.0.0.1:{}", 20_000 + n),
                items: vec![Item {
                    name: "k".to_owned(),
                    value: "v".to_owned(),
                }],
            })
            .collect();
        let started = Instant::now();
        let failed = pool
            .resume(&parked, Some(&page), deadline, &Filter::default())
            .err()
            .unwrap();
        let took = started.elapsed();
        assert_eq!(failed.code, ErrorKind::Timeout, "{failed}");
        assert!(
            took < deadline + Duration::from_millis(250),
            "{origins} origins: {took:?}"
        );
    }
}

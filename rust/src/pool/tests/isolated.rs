//! Pages lent one caller at a time, each in a context of its own, and pages too large to
//! carry.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::browser::{Browser, Caps, Context, Page};
use crate::error::{ErrorKind, Result};
use crate::poll;
use crate::pool::PageOptions;
use crate::pool::{Pool, Read, Settings};
use crate::testing::proxies::{Origin, PASSWORD, Proxy, USER};
use crate::testing::{self, resident};

const SECONDS: Duration = Duration::from_secs(20);

fn pool() -> Pool {
    Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        spare: false,
        ..Settings::default()
    })
}

/// How many contexts the page's browser holds, its own included, once those of earlier calls
/// had two seconds to close.
fn contexts(page: &Page<'_>) -> usize {
    let mut connection = page.browser.connection.clone();
    let mut count = || {
        let listed = connection.call("Target.getBrowserContexts", json!({}), None);
        let listed = listed.unwrap()["browserContextIds"].clone();
        listed.as_array().map_or(0, Vec::len)
    };
    let every = Duration::from_millis(10);
    let alone = poll::until(Duration::from_secs(2), every, || {
        Some(count()).filter(|&open| open == 1)
    });
    alone.unwrap_or_else(count)
}

/// What the page found, then leaves behind: a cookie, localStorage, and typed text.
fn visit(page: &mut Page<'_>, site: &str) -> Result<(Value, Value, usize, usize)> {
    page.goto(site)?;
    let found = page.evaluate("[document.cookie, localStorage.getItem('k')]")?;
    page.evaluate("document.cookie = 'sid=1'; localStorage.setItem('k', 'v'); 1")?;
    page.click("#q")?;
    page.type_text("hello")?;
    let typed = page.evaluate("document.querySelector('#q').value")?;
    Ok((found, typed, page.screenshot()?.len(), contexts(page)))
}

#[test]
fn two_calls_never_see_each_others_cookies_or_storage_and_their_context_goes() {
    let shop = |_: &str, _: u16| "<title>Shop</title><input id=q>".to_owned();
    let site = format!("http://127.0.0.1:{}/", testing::serve(shop));
    let pool = pool();
    for _ in 0..2 {
        let (found, typed, png, open) = pool
            .with_page(SECONDS, &PageOptions::default(), |page| visit(page, &site))
            .unwrap();
        assert_eq!(found, json!(["", null]), "a call saw another's state");
        assert_eq!(typed, "hello");
        assert!(png > 0);
        assert_eq!(open, 1, "a context outlived its call");
    }
    let origin = Origin::start();
    let upstream = Proxy::http(origin.address);
    let proxied = PageOptions {
        context: Context {
            proxy: Some(upstream.url(USER, PASSWORD)),
            no_geo: true,
            ..Context::default()
        },
        ..PageOptions::default()
    };
    let read = pool.with_page(SECONDS, &proxied, |page| {
        page.goto("http://shop.test/")?;
        Ok((page.html()?, page.url()?))
    });
    let (html, url) = read.unwrap();
    assert!(
        html.starts_with("<html>") && html.contains("<script>"),
        "{html}"
    );
    assert_eq!(url, "http://shop.test/");
    assert!(
        upstream
            .targets()
            .iter()
            .any(|target| target == "shop.test:80")
    );
}

/// The most this process held resident while `reading`.
fn most_resident(reading: &AtomicBool) -> u64 {
    let mut most = resident();
    while reading.load(Ordering::SeqCst) {
        most = most.max(resident());
        thread::sleep(Duration::from_millis(2));
    }
    most
}

#[test]
fn a_page_with_a_hundred_megabyte_dom_is_too_large_and_never_crosses() {
    let huge = |path: &str, _: u16| {
        let (held, size) = match path {
            "/text" => ("p", 5 << 20),
            _ => ("p hidden", 100 << 20),
        };
        format!(
            "<title>Huge</title><body><{held}></p><script>\
             document.querySelector('p').append('x'.repeat({size}))</script>"
        )
    };
    let port = testing::serve(huge);
    let page = format!("http://127.0.0.1:{port}/");
    let pool = pool();
    let cap = u64::try_from(Caps::default().message).unwrap();
    let up = Read {
        url: "data:text/html,<p>up".to_owned(),
        deadline: SECONDS,
        ..Read::default()
    };
    pool.read(&up).unwrap();
    let before = resident();
    let reading = AtomicBool::new(true);
    let (read, text, most) = thread::scope(|scope| {
        let watch = scope.spawn(|| most_resident(&reading));
        let asked = Read {
            url: page.clone(),
            deadline: SECONDS,
            ..Read::default()
        };
        let read = pool.read(&asked).map(|outcome| outcome.page.html.len());
        let text = pool.with_page(SECONDS, &PageOptions::default(), |opened| {
            opened.goto(&format!("{page}text"))?;
            opened.text().map(|text| text.len())
        });
        reading.store(false, Ordering::SeqCst);
        (read, text, watch.join().unwrap())
    });
    assert_eq!(
        read.err().map(|failure| failure.code),
        Some(ErrorKind::TooLarge)
    );
    assert_eq!(
        text.err().map(|failure| failure.code),
        Some(ErrorKind::TooLarge)
    );
    let grew = most.saturating_sub(before);
    assert!(grew < cap, "grew {} MiB", grew >> 20);
}

#[test]
fn another_client_finds_a_lent_page_by_its_address_and_id() {
    let titled = "data:text/html,<title>lent</title>";
    let found = pool().with_page(SECONDS, &PageOptions::default(), |page| {
        page.goto(titled)?;
        let other = Browser::connect(page.cdp_url())?;
        let mut connection = other.connection.clone();
        let asked = json!({"targetId": page.id()});
        connection.call("Target.getTargetInfo", asked, None)
    });
    assert_eq!(found.unwrap()["targetInfo"]["title"], "lent");
}

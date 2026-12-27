//! Contexts made ahead: a read that takes one sees as little of the reads before it as a read
//! that makes its own, and an idle browser keeps none.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::browser::{Context, Page, Viewport};
use crate::error::Result;
use crate::net::proxy::Allow;
use crate::pool::PageOptions;
use crate::pool::spare::KEPT;
use crate::pool::{Filter, Pool, Read, Settings};
use crate::testing;
use crate::testing::proxies::{Origin, PASSWORD, Proxy, USER};

const SECONDS: Duration = Duration::from_secs(20);

/// Everything a page can find that another left: what it stored, what the browser cached, and
/// what its tab went through.
const FOUND: &str = "(async () => [document.cookie, localStorage.length, sessionStorage.length, \
    (await indexedDB.databases()).length, (await caches.keys()).length, \
    (await navigator.serviceWorker.getRegistrations()).length, name, opener, document.referrer, \
    history.length, typeof left, performance.getEntriesByType('navigation')[0].type])()";

/// Leaves something in each of those places, and a page that keeps running.
const LEAVE: &str = "(async () => { document.cookie = 'sid=1; max-age=999'; \
    localStorage.k = sessionStorage.k = name = 'v'; globalThis.left = 1; \
    await new Promise(done => { indexedDB.open('d').onsuccess = done; }); \
    await (await caches.open('c')).put('/kept', new Response('x')); \
    await navigator.serviceWorker.register('/worker.js'); \
    history.pushState(1, '', '/pushed'); setInterval(() => { document.cookie = 'late=1'; }, 1); \
    return 1; })()";

fn pool(spare: bool) -> Pool {
    Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        spare,
        ..Settings::default()
    })
}

static FETCHED: AtomicUsize = AtomicUsize::new(0);

fn shop(path: &str, _: u16) -> String {
    let answer = "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\n\
        Cache-Control: max-age=999\r\nConnection: close\r\n\r\n";
    if path == "/cached.js" {
        FETCHED.fetch_add(1, Ordering::SeqCst);
    }
    if matches!(path, "/cached.js" | "/worker.js") {
        return answer.to_owned();
    }
    let script = if path == "/plain" {
        ""
    } else {
        "<script src=/cached.js></script>"
    };
    format!("<title>Shop</title>{script}")
}

fn site() -> String {
    format!("http://127.0.0.1:{}/", testing::serve(shop))
}

fn visit(page: &mut Page<'_>, site: &str) -> Result<Value> {
    page.goto(site)?;
    let found = page.evaluate(FOUND)?;
    page.evaluate(LEAVE)?;
    Ok(found)
}

fn holds_a_spare(pool: &Pool, options: &PageOptions) -> bool {
    let options = PageOptions {
        context: options.context.clone(),
        filter: options.filter.clone(),
    };
    let browsers = pool.browsers().unwrap();
    let pooled = browsers.0.get().unwrap();
    pooled.browser.spares.holds(&options)
}

#[test]
fn a_read_in_a_context_made_ahead_finds_nothing_another_read_left() {
    let site = site();
    let options = PageOptions::default();
    let clean = json!(["", 0, 0, 0, 0, 0, "", null, "", 2, "undefined", "navigate"]);
    let alone = pool(false);
    let read = alone.with_page(SECONDS, &options, |page| visit(page, &site));
    assert_eq!(read.unwrap(), clean);
    assert!(!holds_a_spare(&alone, &options));

    let ahead = pool(true);
    for turn in 0..6 {
        let spared = holds_a_spare(&ahead, &options);
        assert_eq!(spared, turn > 1, "a spare before read {turn}");
        let next = ahead.with_page(SECONDS, &options, |page| visit(page, &site));
        assert_eq!(next.unwrap(), clean, "read {turn} saw another's state");
    }
    assert_eq!(
        FETCHED.load(Ordering::SeqCst),
        7,
        "a read used another's cache"
    );
}

#[test]
fn a_spare_serves_only_its_own_settings_and_an_idle_browser_keeps_none() {
    let zone = |zone: &str| PageOptions {
        context: Context {
            timezone: Some(zone.to_owned()),
            locale: Some("de-DE".to_owned()),
            ..Context::default()
        },
        ..PageOptions::default()
    };
    let shows = "[Intl.DateTimeFormat().resolvedOptions().timeZone, navigator.language]";
    let site = format!("{}plain", site());
    let ahead = pool(true);
    let (tokyo, lima) = (zone("Asia/Tokyo"), zone("America/Lima"));
    for (turn, asked) in [&tokyo, &tokyo, &tokyo, &lima, &tokyo]
        .into_iter()
        .enumerate()
    {
        let read = ahead.with_page(SECONDS, asked, |page| {
            page.goto(&site)?;
            page.evaluate(shows)
        });
        let expected = asked.context.timezone.as_deref();
        assert_eq!(read.unwrap(), json!([expected, "de-DE"]), "read {turn}");
        assert_eq!(
            holds_a_spare(&ahead, &tokyo),
            (1..4).contains(&turn),
            "{turn}"
        );
        assert!(!holds_a_spare(&ahead, &lima));
    }
    drop(ahead.with_page(SECONDS, &tokyo, |_| Ok(())));
    assert!(holds_a_spare(&ahead, &tokyo));
    let waited = Instant::now();
    while holds_a_spare(&ahead, &tokyo) && waited.elapsed() < KEPT * 2 {
        thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !holds_a_spare(&ahead, &tokyo),
        "an idle browser kept a spare"
    );
}

#[test]
fn reads_through_a_proxy_and_a_filter_keep_both_and_count_their_own_bytes_in_a_spare() {
    let origin = Origin::start();
    let upstream = Proxy::http(origin.address);
    let rule: Allow = Arc::new(|host: &str, _: u16| host != "refused.test");
    let read = |host: &str| Read {
        url: format!("http://{host}/"),
        proxy: Some(upstream.url(USER, PASSWORD)),
        no_geo: true,
        filter: Filter {
            allow: Some(Arc::clone(&rule)),
            ..Filter::default()
        },
        deadline: SECONDS,
        ..Read::default()
    };
    let ahead = pool(true);
    for turn in 0..4 {
        let shown = ahead.read(&read("shop.test")).unwrap();
        assert_eq!(shown.page.status, 200, "read {turn}");
        let html = u64::try_from(shown.page.html.len()).unwrap();
        assert!(
            shown.bytes.received > html,
            "read {turn}: {:?}",
            shown.bytes
        );
    }
    let unused = ahead.read(&Read {
        url: "about:blank".to_owned(),
        filter: Filter::default(),
        ..read("shop.test")
    });
    assert_eq!(
        unused.unwrap().bytes.received,
        0,
        "a read counted another's bytes"
    );
    for turn in 0..4 {
        let refused = ahead.read(&read("refused.test"));
        assert!(refused.is_err(), "read {turn} passed the filter");
    }
    let seen = upstream.targets();
    assert!(!seen.iter().any(|target| target.starts_with("refused")));
}

#[test]
fn a_read_never_gets_the_viewport_of_the_reads_before_it() {
    let shows = "<meta name=viewport content='width=device-width'><p></p><script>\
        document.querySelector('p').textContent = [innerWidth, screen.width, \
        navigator.maxTouchPoints, navigator.userAgent.includes('Mobile')]</script>";
    let port = testing::serve(move |_, _| shows.to_owned());
    let ahead = pool(true);
    let sized = |width, height, mobile| {
        let seen = if mobile {
            format!("<p>{width},{width},5,true</p>")
        } else {
            format!("<p>{width},1920,0,false</p>")
        };
        let viewport = Viewport {
            width,
            height,
            mobile,
        };
        (Some(viewport), seen)
    };
    let (phone, small) = (sized(412, 915, true), sized(412, 915, false));
    let plain = (None, "<p>1920,1920,0,false</p>".to_owned());
    for (turn, (viewport, expected)) in [
        &plain, &plain, &plain, &phone, &phone, &phone, &plain, &small, &small, &small, &phone,
        &plain,
    ]
    .into_iter()
    .enumerate()
    {
        let read = ahead.read(&Read {
            url: format!("http://127.0.0.1:{port}/"),
            viewport: *viewport,
            deadline: SECONDS,
            ..Read::default()
        });
        let html = read.unwrap().page.html;
        assert!(html.contains(expected), "read {turn}: {html}");
    }
}

/// The cookies `page` finds at `site`, and those it has once it set one of its own.
fn marked(page: &mut Page<'_>, site: &str, mine: &str) -> Result<(Value, Value)> {
    page.goto(site)?;
    let before = page.evaluate("document.cookie")?;
    page.evaluate(&format!("document.cookie = 'mine={mine}'"))?;
    Ok((before, page.evaluate("document.cookie")?))
}

#[test]
fn reads_at_once_each_get_a_context_of_their_own() {
    let site = format!("{}plain", site());
    let ahead = Pool::new(Settings {
        browsers: 1,
        contexts: 4,
        reserve: 0,
        ..Settings::default()
    });
    let options = PageOptions::default();
    let reads = |reader: usize| {
        for turn in 0..8 {
            let mine = format!("{reader}.{turn}");
            let kept = ahead.with_page(SECONDS, &options, |page| marked(page, &site, &mine));
            assert_eq!(kept.unwrap(), (json!(""), json!(format!("mine={mine}"))));
        }
    };
    thread::scope(|scope| {
        for reader in 0..4 {
            let reads = &reads;
            scope.spawn(move || reads(reader));
        }
    });
    assert_eq!(ahead.status().started, 1);
}

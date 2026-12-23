use std::time::Duration;

use serde_json::json;

use crate::testing;
use crate::testing::proxies::{Origin, PASSWORD, Proxy, USER};
use crate::{Browser, Context, Launch};

const SECONDS: Duration = Duration::from_secs(20);

fn pages(path: &str, _: u16) -> String {
    match path {
        "/turnstile" => {
            "HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\nConnection: close\r\n\
            Server: cloudflare\r\ncf-mitigated: challenge\r\n\r\n\
            <title>Just a moment...</title><div class=cf-turnstile></div>"
                .to_owned()
        }
        "/fills" => "<title>App</title><div id=app></div><script>fetch('/data')\
            .then(reply => reply.text()).then(text => { app.textContent = text; })</script>"
            .to_owned(),
        "/data" => {
            std::thread::sleep(Duration::from_millis(1500));
            "Filled in ".repeat(40)
        }
        "/leaving" => "<title>Leaving</title><script>onbeforeunload = () => 'stay'; \
            onpagehide = () => { for (const end = Date.now() + 100; Date.now() < end;); }</script>"
            .to_owned(),
        "/small" => "<title>Small</title><p>ok</p>".to_owned(),
        "/clears" => "<title>Just a moment...</title><script>setTimeout(() => \
            { document.title = 'Shop'; }, 400)</script>"
            .to_owned(),
        "/passes" => "HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\n\
            Connection: close\r\nServer: cloudflare\r\n\r\n<title>Just a moment...</title>\
            <div class=cf-turnstile></div><script>setTimeout(() => location.replace('/'), \
            300)</script>"
            .to_owned(),
        _ => "<p id=out></p><script>if (location.search) document.cookie = 'job=' + \
            location.search.slice(1); out.textContent = document.cookie || 'none'</script>"
            .to_owned(),
    }
}

#[test]
fn a_context_reads_through_its_own_logged_in_proxy_in_its_own_time_zone() {
    let origin = Origin::start();
    let upstream = Proxy::http(origin.address);
    let browser = Browser::launch(&Launch::default()).unwrap();
    let through = |password: &str| Context {
        proxy: Some(upstream.url(USER, password)),
        timezone: Some("Asia/Tokyo".to_owned()),
        ..Context::default()
    };
    let proxied = browser.context(through(PASSWORD)).unwrap();
    let page = proxied.read("http://shop.test/", SECONDS).unwrap();
    assert_eq!((page.status, page.url.as_str()), (200, "http://shop.test/"));
    assert!(page.html.contains("<title>Asia/Tokyo "), "{}", page.html);
    assert!(
        upstream
            .targets()
            .iter()
            .any(|target| target == "shop.test:80")
    );
    assert!(page.challenge.is_none());
    let bytes = proxied.bytes();
    let html = u64::try_from(page.html.len()).unwrap();
    assert!(bytes.sent > 0 && bytes.received > html, "{bytes:?}");

    let refused = browser.context(through("wrong")).unwrap();
    refused.read("http://shop.test/", SECONDS).unwrap_err();
    let direct = browser.context(Context::default()).unwrap();
    direct.read("http://shop.test/", SECONDS).unwrap_err();
    assert_eq!(direct.bytes().total(), 0);
}

#[test]
fn contexts_keep_their_own_cookies_and_report_challenges_instead_of_failing() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let [a, b] = [(); 2].map(|()| browser.context(Context::default()).unwrap());
    a.read(&format!("{site}/?a"), SECONDS).unwrap();
    let read = |context: &crate::BrowserContext<'_>| {
        let page = context.read(&format!("{site}/"), SECONDS).unwrap();
        page.html.contains("<p id=\"out\">job=a</p>")
    };
    assert_eq!([read(&a), read(&b)], [true, false]);
    let state = a.state().unwrap();
    let names: Vec<&str> = state
        .cookies
        .iter()
        .map(|cookie| cookie.name.as_str())
        .collect();
    assert_eq!(names, ["job"]);
    assert_eq!(b.state().unwrap().cookies, []);

    let waiting = browser
        .context(Context {
            challenge_wait: Some(Duration::from_millis(600)),
            ..Context::default()
        })
        .unwrap();
    let stayed = waiting.read(&format!("{site}/turnstile"), SECONDS).unwrap();
    let challenge = stayed.challenge.unwrap();
    assert_eq!(stayed.status, 403);
    assert_eq!(
        (challenge.vendor.as_str(), challenge.kind.as_str()),
        ("cloudflare", "turnstile")
    );
    assert!(!challenge.cleared && challenge.waited >= Duration::from_millis(600));
    let app = a.read(&format!("{site}/fills"), SECONDS).unwrap();
    assert!(app.html.contains("Filled in Filled in"), "{}", app.html);
    let started = std::time::Instant::now();
    let small = a.read(&format!("{site}/small"), SECONDS).unwrap();
    assert!(small.html.contains("<p>ok</p>"));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let passed = a.read(&format!("{site}/passes"), SECONDS).unwrap();
    assert!(passed.challenge.is_some_and(|shown| shown.cleared));
    assert_eq!(
        passed.status, 200,
        "the status of the page past the challenge"
    );
    let cleared = a.read(&format!("{site}/clears"), SECONDS).unwrap();
    assert!(cleared.challenge.is_some_and(|shown| shown.cleared));
    assert!(
        cleared.html.contains("<title>Shop</title>"),
        "{}",
        cleared.html
    );
}

#[test]
fn the_exit_lookup_spends_the_time_it_is_given() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = silent.local_addr().unwrap();
    let held = std::thread::spawn(move || {
        let accepted = silent.accept();
        std::thread::sleep(Duration::from_secs(30));
        drop(accepted);
    });
    let browser = Browser::launch(&Launch::default()).unwrap();
    let through = Context {
        proxy: Some(format!("http://{address}")),
        ..Context::default()
    };
    let started = std::time::Instant::now();
    let late = browser
        .context_within(through, Duration::from_secs(2))
        .err()
        .unwrap();
    assert_eq!(late.code, crate::error::ErrorKind::Timeout, "{late}");
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "{:?}",
        started.elapsed()
    );
    drop(held);
}

#[test]
fn a_page_and_a_context_closed_past_the_deadline_still_go() {
    let browser = crate::browser::launch().unwrap();
    let mut connection = browser.connection.clone();
    let contexts = |cdp: &mut crate::cdp::Connection| {
        let listed = cdp
            .call("Target.getBrowserContexts", json!({}), None)
            .unwrap();
        listed["browserContextIds"].as_array().map_or(0, Vec::len)
    };
    let before = contexts(&mut connection);
    let page = browser.new_page().unwrap();
    let context = browser.context(Context::default()).unwrap();
    let until = std::time::Instant::now() + Duration::from_millis(50);
    let spending = connection.spending(until);
    std::thread::sleep(Duration::from_millis(100));
    drop(page);
    let _carried = context.close();
    drop(spending);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        contexts(&mut connection),
        before,
        "a context outlived its close"
    );
}

#[test]
fn a_pinned_proxy_keeps_every_checked_address_ipv4_first() {
    let upstream = crate::net::proxy::Upstream::parse("http://proxy.test:8080").unwrap();
    let checked: Vec<std::net::SocketAddr> = ["[2001:db8::7]:8080", "192.0.2.7:8080"]
        .iter()
        .map(|address| address.parse().unwrap())
        .collect();
    let pinned = super::pin(upstream, &checked).unwrap();
    assert_eq!(pinned.host, "192.0.2.7");
    assert_eq!(pinned.pinned, [checked[1], checked[0]]);
}

#[test]
fn many_reads_in_one_context_each_get_their_own_page_and_leave_one_tab() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let context = browser.context(Context::default()).unwrap();
    for turn in 0..12 {
        let path = if turn % 2 == 0 { "small" } else { "leaving" };
        let read = context.read(&format!("{site}/{path}"), SECONDS);
        let page = read.unwrap_or_else(|failure| panic!("read {turn}: {failure}"));
        assert!(page.url.ends_with(path), "read {turn}: {}", page.url);
    }
    let mut connection = browser.connection.clone();
    let tabs = crate::browser::tab::list(&mut connection, Some(&context.id)).unwrap();
    assert_eq!(tabs.len(), 1, "{tabs:?}");
}

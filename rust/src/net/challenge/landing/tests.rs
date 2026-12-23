use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::browser::{Context, launch};
use crate::read::Loaded;
use crate::testing;

static CHECKED: AtomicU32 = AtomicU32::new(0);

fn page(head: &str, body: &str) -> String {
    let words = "stock ".repeat(150);
    let body = body.replace("WORDS", &words);
    format!("HTTP/1.1 {head}\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n{body}")
}

/// Block pages as their vendors send them, and ordinary pages that only load a vendor's
/// script or widget. `/reloads` checks the browser, then loads the page itself, whose advert
/// takes long.
fn pages(path: &str, _: u16) -> String {
    let first = || CHECKED.fetch_add(1, Ordering::SeqCst) == 0;
    match path {
        "/device" => page(
            "401 Unauthorized",
            "<iframe src='http://127.0.0.1:1/captcha-delivery.com/interstitial/?a'></iframe>",
        ),
        "/captcha" => page(
            "403 Forbidden",
            "<iframe src='http://127.0.0.1:1/captcha-delivery.com/captcha/?a'></iframe>",
        ),
        "/press" => page(
            "200 OK",
            "<h1>Robot or human?</h1><div id=px-captcha></div>",
        ),
        "/stage" => page(
            "200 OK",
            "<div id=challenge-stage><input type=hidden name=cf-turnstile-response></div>",
        ),
        "/waf" => page(
            "401 Unauthorized",
            "<script src='http://a.awswaf.com/b/challenge.js'></script>",
        ),
        "/refused" => page("403 Forbidden\r\nServer: cloudflare", "Access denied"),
        "/form" => page(
            "200 OK",
            "WORDS<form><input name=email><div class=cf-turnstile></div></form>\
             <script src='http://127.0.0.1:1/turnstile/v0/api.js'></script>",
        ),
        "/guarded" => page(
            "200 OK",
            "WORDS<script src='http://127.0.0.1:1/px/client/main.min.js'></script>\
             <script src='http://a.awswaf.com/b/challenge.js'></script>\
             <script src='http://127.0.0.1:1/captcha-delivery.com/tags.js'></script>",
        ),
        "/reloads" if first() => page(
            "403 Forbidden\r\ncf-mitigated: challenge",
            "<p>One moment</p><script>setTimeout(() => location.reload(), 60)</script>",
        ),
        "/reloads" => page(
            "200 OK",
            "<title>Shop</title>WORDS<script src=/advert.js async></script>",
        ),
        "/advert.js" => {
            std::thread::sleep(Duration::from_secs(5));
            String::new()
        }
        _ => String::new(),
    }
}

fn read(paths: &[&str]) -> Vec<Loaded> {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let browser = launch().unwrap();
    let context = Context {
        challenge_wait: Some(Duration::from_secs(2)),
        ..Context::default()
    };
    let context = browser.context(context).unwrap();
    let read = |path: &&str| context.read(&format!("{site}{path}"), Duration::from_secs(20));
    paths.iter().map(|path| read(path).unwrap()).collect()
}

#[test]
fn blocks_that_come_with_other_statuses_are_named_and_only_those_that_can_clear_waited_on() {
    let paths = [
        "/device", "/captcha", "/press", "/stage", "/waf", "/refused",
    ];
    let shown = read(&paths).into_iter().map(|page| {
        let shown = page.challenge.unwrap();
        assert!(!shown.cleared);
        let long = shown.waited >= Duration::from_secs(2);
        assert!(long || shown.waited < Duration::from_secs(1));
        format!("{} {} {long}", shown.vendor, shown.kind)
    });
    let shown: Vec<String> = shown.collect();
    let expected = [
        "datadome device-check true",
        "datadome captcha false",
        "perimeterx press-and-hold false",
        "cloudflare turnstile true",
        "aws-waf challenge true",
        "cloudflare block false",
    ];
    assert_eq!(shown, expected);
}

#[test]
fn a_page_that_only_loads_a_vendors_script_or_widget_shows_no_challenge() {
    for page in read(&["/form", "/guarded"]) {
        assert_eq!(page.challenge, None, "{}", page.url);
    }
}

#[test]
fn a_page_behind_a_challenge_is_reported_cleared_though_an_advert_still_loads() {
    let page = read(&["/reloads"]).remove(0);
    assert!(page.html.contains("<title>Shop</title>"), "{}", page.html);
    assert_eq!(page.status, 200);
    if let Some(shown) = page.challenge {
        assert!(
            shown.cleared && shown.waited < Duration::from_secs(2),
            "{shown:?}"
        );
    }
}

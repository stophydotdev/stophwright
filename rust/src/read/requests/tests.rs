use std::time::{Duration, Instant};

use serde_json::json;

use super::{AFTER_DATA, AFTER_SCRIPT, AGE, Seen};
use crate::cdp::Event;

fn parsed_page(now: Instant) -> Seen {
    let mut seen = Seen {
        session: "S".to_owned(),
        frame: "F".to_owned(),
        ..Seen::default()
    };
    let frame = json!({"frame": {"id": "F", "loaderId": "L", "url": "https://shop.test/"}});
    seen.page(&Event::made("Page.frameNavigated", "S", frame), now);
    let state = json!({"frameId": "F", "loaderId": "L", "name": "DOMContentLoaded"});
    seen.page(&Event::made("Page.lifecycleEvent", "S", state), now);
    seen
}

fn asks(seen: &mut Seen, (id, kind, url): (&str, &str, &str), now: Instant) {
    let asked = json!({"requestId": id, "frameId": "F", "type": kind, "request": {"url": url}});
    seen.network(&Event::made("Network.requestWillBeSent", "S", asked), now);
}

fn ends(seen: &mut Seen, id: &str, now: Instant) {
    let ended = json!({"requestId": id});
    seen.network(&Event::made("Network.loadingFinished", "S", ended), now);
}

#[test]
fn only_the_pages_own_data_and_scripts_give_it_reason_to_change() {
    let now = Instant::now();
    let mut seen = parsed_page(now);
    for (kind, url) in [
        ("Image", "https://shop.test/a.png"),
        ("Ping", "https://shop.test/beacon"),
        ("EventSource", "https://shop.test/live"),
        ("Fetch", "https://tracker.test/collect"),
        ("Script", "https://ads.test/tag.js"),
    ] {
        asks(&mut seen, (url, kind, url), now);
        assert_eq!(seen.rests(), None, "{kind} {url}");
    }
    asks(
        &mut seen,
        ("1", "Fetch", "https://api.shop.test/items"),
        now,
    );
    assert_eq!(seen.rests(), Some(now + AGE));
}

#[test]
fn a_page_gets_a_moment_to_use_what_came_unless_it_took_too_long() {
    let now = Instant::now();
    let later = now + Duration::from_millis(400);
    let mut seen = parsed_page(now);
    asks(&mut seen, ("1", "Script", "https://shop.test/a.js"), now);
    ends(&mut seen, "1", later);
    assert_eq!(seen.rests(), Some(later + AFTER_SCRIPT));
    asks(&mut seen, ("2", "XHR", "https://shop.test/items"), now);
    ends(&mut seen, "2", later);
    assert_eq!(seen.rests(), Some(later + AFTER_DATA));

    let mut polling = parsed_page(now);
    asks(&mut polling, ("3", "Fetch", "https://shop.test/poll"), now);
    ends(&mut polling, "3", now + AGE + AFTER_DATA);
    assert_eq!(polling.rests(), None);
}

#[test]
fn an_event_stream_read_with_fetch_does_not_hold_the_page() {
    let now = Instant::now();
    let mut seen = parsed_page(now);
    asks(&mut seen, ("1", "Fetch", "https://shop.test/live"), now);
    let came = json!({"requestId": "1", "frameId": "F", "type": "Fetch",
        "response": {"mimeType": "text/event-stream"}});
    assert!(seen.network(&Event::made("Network.responseReceived", "S", came), now));
    assert_eq!(seen.rests(), None);
}

#[test]
fn a_document_the_page_moves_on_to_drops_what_the_last_one_asked_for() {
    let now = Instant::now();
    let mut seen = parsed_page(now);
    asks(&mut seen, ("1", "Fetch", "https://shop.test/items"), now);
    asks(&mut seen, ("2", "Document", "https://shop.test/next"), now);
    let frame = json!({"frame": {"id": "F", "loaderId": "M", "url": "https://shop.test/next"}});
    seen.page(&Event::made("Page.frameNavigated", "S", frame), now);
    assert!(seen.parsing && !seen.out.contains_key("1"));
    ends(&mut seen, "2", now);
    assert_eq!(seen.rests(), None);
}

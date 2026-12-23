use std::collections::VecDeque;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{Connection, Event, KEPT_BYTES, KEPT_EVENTS, keep_within};
use crate::error::ErrorKind;

#[test]
fn a_browser_that_takes_the_connection_but_never_answers_fails_by_the_deadline() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = silent.local_addr().unwrap();
    let started = Instant::now();
    let until = started + Duration::from_millis(300);
    let refused = Connection::open_until(&format!("ws://{address}/devtools"), until);
    assert_eq!(
        refused.err().map(|failure| failure.code),
        Some(ErrorKind::Connection)
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn kept_events_stay_within_their_count_and_bytes() {
    let event = |size| Event {
        method: "Network.responseReceived".to_owned(),
        session: None,
        params: json!({}),
        size,
    };
    let mut kept = VecDeque::new();
    let mut bytes = 0;
    for _ in 0..3 {
        keep_within(&mut kept, &mut bytes, event(KEPT_BYTES / 2));
    }
    assert_eq!(kept.len(), 2);
    for _ in 0..KEPT_EVENTS + 5 {
        keep_within(&mut kept, &mut bytes, event(1));
    }
    assert_eq!(kept.len(), KEPT_EVENTS);
}

fn flood(listener: &TcpListener) {
    let (stream, _) = listener.accept().unwrap();
    let mut socket = tungstenite::accept(stream).unwrap();
    socket.read().ok();
    let event = r#"{"method":"Network.dataReceived","params":{}}"#;
    for _ in 0..KEPT_EVENTS + 50 {
        socket.send(tungstenite::Message::text(event)).ok();
    }
    socket
        .send(tungstenite::Message::text(r#"{"id":1,"result":{}}"#))
        .ok();
    socket.read().ok();
}

#[test]
fn events_read_before_an_answer_stay_within_their_count() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || flood(&listener));
    let address = format!("ws://127.0.0.1:{port}/");
    let soon = Instant::now() + Duration::from_secs(5);
    let mut connection = Connection::open_until(&address, soon).unwrap();
    let sent = connection
        .send("Target.getTargets", json!({}), None)
        .unwrap();
    connection
        .reply(sent, "Target.getTargets", Duration::from_secs(5))
        .unwrap();
    assert_eq!(connection.link.borrow().events.len(), KEPT_EVENTS);
}

#[test]
fn an_event_larger_than_the_whole_budget_is_not_kept() {
    let mut kept = VecDeque::new();
    let mut bytes = 0;
    keep_within(
        &mut kept,
        &mut bytes,
        Event {
            method: "Network.responseReceived".to_owned(),
            session: None,
            params: json!({}),
            size: KEPT_BYTES + 1,
        },
    );
    assert!(kept.is_empty(), "kept an event over the budget");
}

#[test]
fn a_command_is_written_as_chromium_reads_it() {
    let params = json!({"expression": "1", "returnByValue": true});
    let page = super::command(7, "Runtime.evaluate", params, Some("S1")).unwrap();
    let expected = r#"{"id":7,"method":"Runtime.evaluate","params":{"expression":"1","returnByValue":true},"sessionId":"S1"}"#;
    assert_eq!(page, expected);
    let browser = super::command(8, "Target.getTargets", json!({}), None).unwrap();
    assert_eq!(
        browser,
        r#"{"id":8,"method":"Target.getTargets","params":{}}"#
    );
}

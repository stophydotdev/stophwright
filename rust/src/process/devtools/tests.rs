use std::io::{Cursor, Read as _, Write as _};
use std::net::TcpStream;

use serde_json::json;

use super::message::{Read, last_session, read_within};
use crate::browser::tab;
use crate::error::ErrorKind;
use crate::{Browser, launch};

fn get(browser: &Browser, path: &str) -> String {
    let address = browser.cdp_url().strip_prefix("ws://").unwrap();
    let host = address.split('/').next().unwrap();
    let mut socket = TcpStream::connect(host).unwrap();
    write!(socket, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok();
    answer
}

#[test]
fn nobody_learns_or_guesses_the_address_from_the_port() {
    let browser = launch().unwrap();
    let (server, secret) = browser.cdp_url().rsplit_once('/').unwrap();
    assert_eq!(secret.len(), 32, "{secret}");
    for path in ["/json/version", "/json/list", "/"] {
        let answer = get(&browser, path);
        assert!(!answer.contains(secret), "{path}: {answer}");
        assert!(!answer.contains("200 OK"), "{path}: {answer}");
    }
    for guess in ["", "0", &format!("{secret}0")] {
        let refused = Browser::connect(&format!("{server}/{guess}")).err();
        let code = refused.map(|error| error.code);
        assert_eq!(code, Some(ErrorKind::Connection), "{guess}");
    }
    drop(Browser::connect(browser.cdp_url()).unwrap());
}

#[test]
fn each_client_gets_only_its_own_answers_and_events_and_takes_its_contexts_with_it() {
    let browser = launch().unwrap();
    let mut first = browser.connection.clone();
    let contexts = |connection: &mut crate::cdp::Connection| {
        let listed = connection.call("Target.getBrowserContexts", json!({}), None);
        listed.unwrap()["browserContextIds"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = contexts(&mut first);
    let second = Browser::connect(browser.cdp_url()).unwrap();
    let mut other = second.connection.clone();
    let made = json!({"disposeOnDetach": true});
    other
        .call("Target.createBrowserContext", made, None)
        .unwrap();
    let discover = json!({"discover": true});
    other
        .call("Target.setDiscoverTargets", discover, None)
        .unwrap();
    let tab = tab::create(&mut other, "about:blank", None, false).unwrap();
    let created = |event: &crate::cdp::Event| event.method == "Target.targetCreated";
    let soon = std::time::Duration::from_millis(300);
    other.wait_for(created, soon, "a tab").unwrap();
    first.wait_for(created, soon, "a tab").unwrap_err();
    let session = other.attach(&tab.id).unwrap();
    let asked = json!({"expression": "6 * 7"});
    let answer = other.call("Runtime.evaluate", asked.clone(), Some(&session));
    assert_eq!(answer.unwrap()["result"]["value"], 42);
    let gone = other.call("Runtime.evaluate", asked, Some("nobody"));
    assert_eq!(gone.err().unwrap().code, ErrorKind::Protocol);
    assert_eq!(contexts(&mut first), before + 1);
    drop(other);
    drop(second);
    let every = std::time::Duration::from_millis(20);
    let left = crate::poll::until(std::time::Duration::from_secs(5), every, || {
        (contexts(&mut first) == before).then_some(())
    });
    assert!(left.is_some(), "the client's context outlived it");
}

#[test]
fn a_message_too_large_to_hold_is_read_past_and_names_its_session() {
    let large = format!("{{\"x\":\"{}\",\"sessionId\":\"AB\"}}", "x".repeat(5000));
    let mut pipe = Cursor::new(format!("{{}}\0{large}\0{{\"id\":1}}\0cut").into_bytes());
    let mut next = || read_within(&mut pipe, 1000);
    assert!(matches!(next(), Some(Read::Whole(text)) if text == b"{}"));
    let Some(Read::TooLarge { length, end }) = next() else {
        panic!("not too large");
    };
    assert_eq!(length, u64::try_from(large.len() + 1).unwrap());
    assert_eq!(last_session(&end).as_deref(), Some("AB"));
    assert!(matches!(next(), Some(Read::Whole(text)) if text == b"{\"id\":1}"));
    assert!(next().is_none());
}

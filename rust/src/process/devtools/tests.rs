use std::io::{Cursor, Read as _, Write as _};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tungstenite::Message as Frame;

use super::message::{Read, last_session, read_within};
use super::{Devtools, relay};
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
    let soon = Duration::from_millis(300);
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
    let every = Duration::from_millis(20);
    let left = crate::poll::until(Duration::from_secs(5), every, || {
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

/// The relay of a shell `script` in place of a browser.
fn relayed(script: &str) -> (Child, Arc<Devtools>) {
    let mut command = Command::new("sh");
    command.args(["-c", script]).stderr(Stdio::piped());
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let pipe = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let (devtools, _) = relay(pipe.0, pipe.1).unwrap();
    (child, devtools)
}

#[test]
fn a_browser_that_stops_reading_holds_up_nobody_who_asks() {
    let (mut browser, devtools) = relayed("exec sleep 60");
    let (done, asked) = channel();
    thread::spawn(move || {
        let more_than_a_pipe_holds = format!("{{\"x\":\"{}\"}}", "x".repeat(1 << 20));
        drop(devtools.ask("Browser.getVersion", &more_than_a_pipe_holds));
        drop(devtools.ask("Browser.getVersion", "{}"));
        done.send(()).ok();
    });
    let asked = asked.recv_timeout(Duration::from_secs(5));
    browser.kill().unwrap();
    browser.wait().unwrap();
    asked.unwrap();
}

#[test]
fn a_session_that_comes_after_its_client_gave_up_is_ended() {
    let late = r#"head -c 1 >/dev/null
        printf '{"id":1,"result":{"sessionId":"late"}}\0'
        exec cat >&2"#;
    let (mut browser, devtools) = relayed(late);
    drop(devtools.ask("Target.attachToBrowserTarget", "{}"));
    let mut told = browser.stderr.take().unwrap();
    let (said, heard) = channel();
    thread::spawn(move || {
        let mut bytes = [0; 512];
        while let Ok(read @ 1..) = told.read(&mut bytes) {
            let bytes = bytes.iter().take(read).copied();
            said.send(bytes.collect::<Vec<_>>()).ok();
        }
    });
    let mut all = Vec::new();
    while let Ok(bytes) = heard.recv_timeout(Duration::from_secs(2)) {
        all.extend(bytes);
    }
    browser.kill().unwrap();
    browser.wait().unwrap();
    let all = String::from_utf8(all).unwrap();
    let detach = r#""method":"Target.detachFromTarget","params":{"sessionId":"late"}"#;
    assert!(all.contains(detach), "{all}");
}

#[test]
fn a_client_may_use_any_id_chromium_takes_and_outlives_one_it_does_not() {
    let browser = launch().unwrap();
    let address = browser.cdp_url().strip_prefix("ws://").unwrap();
    let socket = TcpStream::connect(address.split('/').next().unwrap()).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let (mut client, _) = tungstenite::client(browser.cdp_url(), socket).unwrap();
    let mut ask = |id: Value| {
        let asked = json!({"id": id, "method": "Browser.getVersion"});
        client.send(Frame::text(asked.to_string())).unwrap();
        let answer = client.read().unwrap();
        serde_json::from_str::<Value>(answer.to_text().unwrap()).unwrap()
    };
    for id in [-1, 0, i32::MIN, i32::MAX] {
        let answer = ask(json!(id));
        assert_eq!(answer["id"], id);
        assert!(answer["result"]["product"].is_string(), "{answer}");
    }
    for id in [json!(1_u32 << 31), json!("a"), Value::Null] {
        assert_eq!(ask(id)["error"]["code"], -32600);
    }
    assert_eq!(ask(json!(1))["id"], 1);
}

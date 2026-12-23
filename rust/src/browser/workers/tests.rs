use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::browser::Page;
use crate::{Blocked, Browser, Context, Launch, PageOptions, Pool, Settings, testing};

const STEP: Duration = Duration::from_millis(20);
const STEPS: u32 = 1000;
const COUNTRIES: [[&str; 4]; 2] = [
    ["de-DE", "de-DE,de", "Europe/Berlin", "1,5"],
    ["ja-JP", "ja-JP,ja", "Asia/Tokyo", "1.5"],
];

/// What a page or worker sees, and whether its request to `/data` got an answer.
const LOOK: &str = "const look = async () => {
    const hints = await navigator.userAgentData.getHighEntropyValues(['architecture', 'fullVersionList']);
    const answered = await fetch('/data').then(() => 'answered', () => 'blocked');
    return [navigator.userAgent.includes('Headless'), hints.architecture !== '', hints.fullVersionList.length > 0,
        navigator.languages.join(), Intl.DateTimeFormat().resolvedOptions().timeZone, (1.5).toLocaleString(), answered];
};";

const KINDS: &str = "const show = (kind, sees) => top.postMessage([location.hostname, kind, sees], '*');
    onmessage = ({data: [host, kind, sees]}) => {
        seen[host + ' ' + kind] = sees;
        document.title = JSON.stringify(seen);
    };
    window.seen = {};
    const shared = new SharedWorker('/shared.js').port;
    const service = navigator.serviceWorker;
    shared.onmessage = event => show('shared', event.data);
    service.onmessage = event => show('service', event.data);
    look().then(sees => show('page', sees));
    new Worker('/dedicated.js').onmessage = event => show('dedicated', event.data);
    service.register('/service.js').then(() => service.ready).then(({active}) => active.postMessage(0));
    shared.postMessage(0);";

/// A page and a cross-site iframe in it, each with a worker of every kind, whose title gathers what
/// all eight see.
fn site(path: &str, port: u16) -> String {
    let script = |code: &str| {
        let (kind, length) = ("Content-Type: text/javascript", LOOK.len() + code.len());
        format!(
            "HTTP/1.1 200 OK\r\n{kind}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{LOOK}{code}"
        )
    };
    match path {
        "/dedicated.js" => script("look().then(postMessage)"),
        "/shared.js" => script(
            "onconnect = ({ports: [port]}) =>
                port.onmessage = () => look().then(sees => port.postMessage(sees))",
        ),
        "/service.js" => script(
            "oninstall = () => skipWaiting(); onactivate = event => event.waitUntil(clients.claim());
            onmessage = event => event.waitUntil(look().then(sees => event.source.postMessage(sees)))",
        ),
        "/data" => "data".to_owned(),
        "/frame" => format!("<script>{LOOK}{KINDS}</script>"),
        _ => format!(
            "<title></title><script>{LOOK}{KINDS}</script><iframe src=http://localhost:{port}/frame></iframe>"
        ),
    }
}

fn context([locale, _, zone, _]: [&str; 4]) -> Context {
    Context {
        locale: Some(locale.to_owned()),
        timezone: Some(zone.to_owned()),
        ..Context::default()
    }
}

/// What the page and its workers saw since `seen` was last emptied, once `count` of them told.
fn seen(page: &Page<'_>, count: usize) -> Map<String, Value> {
    for _ in 0..STEPS {
        let seen = page.evaluate("seen").unwrap();
        let seen = seen.as_object().unwrap();
        if seen.len() == count {
            return seen.clone();
        }
        page.wait(STEP).unwrap();
    }
    panic!("only {} of {count} told", page.evaluate("seen").unwrap());
}

fn assert_all(seen: &Map<String, Value>, [_, languages, zone, number]: [&str; 4], data: &str) {
    let expected = json!([false, true, true, languages, zone, number, data]);
    for (kind, sees) in seen {
        assert_eq!(sees, &expected, "{kind}");
    }
}

#[test]
fn every_kind_of_worker_sees_what_the_page_sees_and_is_blocked_with_it() {
    let site = format!("http://127.0.0.1:{}/", testing::serve(site));
    for (block, data) in [(vec![], "answered"), (vec![Blocked::Xhr], "blocked")] {
        let browser = Browser::launch(&Launch {
            block,
            ..Launch::default()
        });
        let browser = browser.unwrap();
        let contexts = COUNTRIES.map(|country| browser.context(context(country)).unwrap());
        let pages = contexts.each_ref().map(|context| {
            let mut page = context.new_page().unwrap();
            page.goto(&site).unwrap();
            page
        });
        for (page, country) in pages.iter().zip(COUNTRIES) {
            assert_all(&seen(page, 8), country, data);
        }
        let mut plain = browser.new_page().unwrap();
        plain.goto(&site).unwrap();
        let plain = seen(&plain, 8);
        assert!(plain.values().all(|sees| sees[1] == true), "{plain:?}");
    }
}

#[test]
fn closing_a_tab_leaves_the_other_tabs_and_their_workers_as_they_were() {
    let site = format!("http://127.0.0.1:{}/", testing::serve(site));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let country = COUNTRIES[0];
    let german = browser.context(context(country)).unwrap();
    let tabs = [(); 3].map(|()| {
        let mut page = german.new_page().unwrap();
        page.goto(&site).unwrap();
        assert_all(&seen(&page, 8), country, "answered");
        page
    });
    let [first, rest @ ..] = tabs;
    drop(first);
    let again = "seen = {}; look().then(sees => show('page', sees)); shared.postMessage(0);
        service.ready.then(({active}) => active.postMessage(0));
        document.querySelector('iframe').src += '?'";
    for _ in 0..2 {
        for page in &rest {
            page.evaluate(again).unwrap();
            assert_all(&seen(page, 7), country, "answered");
        }
    }
}

#[test]
fn many_contexts_of_a_pools_browser_each_keep_their_own_country_in_every_worker() {
    let site = format!("http://127.0.0.1:{}/", testing::serve(site));
    let pool = Pool::new(Settings {
        warm: false,
        browsers: 1,
        contexts: 6,
        per_core: 6,
        reserve: 0,
        ..Settings::default()
    });
    let look = |country: [&str; 4]| {
        let options = PageOptions {
            context: context(country),
            ..PageOptions::default()
        };
        pool.with_page(Duration::from_secs(60), &options, |page| {
            page.goto(&site)?;
            assert_all(&seen(page, 8), country, "answered");
            Ok(())
        })
    };
    thread::scope(|scope| {
        let readers = [0, 1, 0, 1, 0, 1].map(|at| {
            let look = &look;
            scope.spawn(move || (0..3).for_each(|_| look(COUNTRIES[at]).unwrap()))
        });
        for reader in readers {
            reader.join().unwrap();
        }
    });
    assert_eq!(pool.status().started, 1);
}

/// A worker tells the site what it sees twenty times a second.
#[test]
fn a_worker_that_outlives_its_tab_never_shows_the_browsers_own_language() {
    let (tell, told) = mpsc::channel();
    let port = testing::serve(move |path, _| {
        let worker =
            "setInterval(() => fetch('/told?' + [self.constructor.name, navigator.language,
            Intl.DateTimeFormat().resolvedOptions().timeZone]), 50)";
        if let Some((_, sees)) = path.split_once("/told?") {
            tell.send(sees.to_owned()).ok();
        }
        if path == "/worker.js" {
            let length = worker.len();
            return format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: {length}\r\n\r\n{worker}"
            );
        }
        "<script>new SharedWorker('/worker.js'); navigator.serviceWorker.register('/worker.js')</script>"
            .to_owned()
    });
    let browser = Browser::launch(&Launch::default()).unwrap();
    let german = browser.context(context(COUNTRIES[0])).unwrap();
    let mut page = german.new_page().unwrap();
    page.goto(&format!("http://127.0.0.1:{port}/")).unwrap();
    page.wait(Duration::from_secs(1)).unwrap();
    drop(page);
    thread::sleep(Duration::from_secs(1));
    let told: Vec<String> = told.try_iter().collect();
    for kind in ["Shared", "Service"] {
        let expected = format!("{kind}WorkerGlobalScope,de-DE,Europe/Berlin");
        assert!(told.contains(&expected), "{told:?}");
    }
    assert!(
        told.iter()
            .all(|sees| sees.ends_with(",de-DE,Europe/Berlin")),
        "{told:?}"
    );
}

#[test]
fn a_popup_and_its_iframe_see_what_the_page_sees_from_their_first_script() {
    let pages = |path: &str, port: u16| match path {
        "/data" => String::new(),
        "/frame" => format!("<script>{LOOK}look().then(sees => top.told(sees))</script>"),
        "/popup" => format!(
            "<script>{LOOK}const all = []; window.told = sees => {{
                if (all.push(sees) === 2) opener.told = all;
            }};
            look().then(told);</script><iframe src=/frame></iframe>"
        ),
        _ => format!("<button onclick=\"window.open('http://127.0.0.1:{port}/popup')\"></button>"),
    };
    let site = format!("http://127.0.0.1:{}/", testing::serve(pages));
    let browser = Browser::launch(&Launch::default()).unwrap();
    for country in COUNTRIES {
        let context = browser.context(context(country)).unwrap();
        let mut page = context.new_page().unwrap();
        page.goto(&site).unwrap();
        page.click("button").unwrap();
        let told = told(&page);
        let [_, languages, zone, number] = country;
        let expected = json!([false, true, true, languages, zone, number, "answered"]);
        assert_eq!(told, json!([expected, expected]));
    }
}

/// What a popup of `page` told it.
fn told(page: &Page<'_>) -> Value {
    for _ in 0..STEPS {
        let told = page.evaluate("window.told ?? null").unwrap();
        if !told.is_null() {
            return told;
        }
        page.wait(STEP).unwrap();
    }
    panic!("the popup told nothing");
}

use std::thread;
use std::time::{Duration, Instant};

use crate::pool::{Pool, Read, Settings};
use crate::read::{Loaded, Until};
use crate::testing;

/// `/list` shows its menu at once and its goods from a `fetch` that takes a while; `/chain`
/// asks again for what the first answer names; `/bundle` runs an async script that asks. The
/// rest never stop asking, or ask for nothing: `/polls`, `/streams` and `/plain`.
fn pages(path: &str, _: u16) -> String {
    let menu = "menu ".repeat(200);
    let show = ".then(r => r.text()).then(t => { goods.textContent = t; })";
    let page = |script: &str| format!("<p>{menu}</p><div id=goods></div><script>{script}</script>");
    let after = |ms, body: &str| {
        thread::sleep(Duration::from_millis(ms));
        body.to_owned()
    };
    match path {
        "/list" => page(&format!("fetch('/goods'){show}")),
        "/chain" => page(&format!(
            "fetch('/next').then(r => r.text()).then(n => fetch(n){show})"
        )),
        "/bundle" => format!("{}<script async src=/app.js></script>", page("")),
        "/app.js" => after(300, &format!("setTimeout(() => fetch('/goods'){show}, 60)")),
        "/polls" => page("fetch('/poll'); fetch('/poll?2')"),
        "/streams" => page("fetch('/stream').then(r => r.body.getReader().read())"),
        "/stream" => "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
                      Content-Length: 900\r\n\r\ndata: 1\n\n"
            .to_owned(),
        "/plain" => page("window.ready = 1"),
        "/goods" => after(500, "fresh goods"),
        "/next" => after(300, "/goods"),
        poll if poll.starts_with("/poll") => after(9_000, "none"),
        "/file.txt" => "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nwords".to_owned(),
        "/busy" => "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n".to_owned(),
        "/cf" => {
            "HTTP/1.1 403 Forbidden\r\nServer: cloudflare\r\nContent-Length: 0\r\n\r\n".to_owned()
        }
        other => app(other),
    }
}

/// An app's shell, `/app/HOW`, shaped like Excalidraw's: a page of text no one sees, a visible
/// "Loading", and a script that shows the app about 2 seconds later. Until then it `idles` on a
/// timer, `works` without a pause to speak of, or `asks` for data.
fn app(path: &str) -> String {
    let show = "root.textContent = 'drawn '.repeat(60)";
    match path.trim_start_matches("/app/") {
        "idles.js" => format!("setTimeout(() => {{ {show} }}, 2000)"),
        "works.js" => format!(
            "const began = performance.now(); const work = () => {{ const now = performance.now(); \
             while (performance.now() < now + 90); \
             if (now < began + 2000) setTimeout(work, 1); else {show}; }}; work()"
        ),
        "asks.js" => format!("fetch('/app/scene').then(r => r.text()).then(() => {{ {show} }})"),
        "scene" => {
            thread::sleep(Duration::from_secs(2));
            "scene".to_owned()
        }
        how if path.starts_with("/app/") => format!(
            "<style>.sr {{ position: absolute; width: 1px; height: 1px; overflow: hidden }}</style>\
             <noscript>{text}</noscript><h1 class=sr>{text}</h1><div hidden>{text}</div>\
             <div style='visibility: hidden'>{text}</div><div id=root>Loading scene...</div>\
             <script>/* {text} */</script><script defer src=/app/{how}.js></script>",
            text = "unseen ".repeat(150)
        ),
        _ => String::new(),
    }
}

fn reader() -> impl Fn(&str, Until) -> (Loaded, Duration) {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    pool.read(&Read {
        url: format!("{site}/plain"),
        ..Read::default()
    })
    .unwrap();
    move |path, until| {
        let started = Instant::now();
        let asked = Read {
            url: format!("{site}{path}"),
            deadline: Duration::from_secs(30),
            until,
            ..Read::default()
        };
        let page = pool.read(&asked).unwrap().page;
        (page, started.elapsed())
    }
}

#[test]
fn a_page_is_taken_once_the_data_it_asked_its_own_site_for_shows() {
    let read = reader();
    for path in ["/list", "/chain", "/bundle"] {
        let (page, took) = read(path, Until::Load);
        assert!(page.html.contains("fresh goods"), "{path} {}", page.html);
        assert!(took < Duration::from_secs(3), "{path} {took:?}");
    }
    let (parsed, _) = read("/list", Until::Parsed);
    assert!(!parsed.html.contains("fresh goods"));
}

#[test]
fn a_page_that_never_stops_asking_is_taken_within_the_limit() {
    let read = reader();
    let (_, polled) = read("/polls", Until::Load);
    assert!(polled < Duration::from_secs(4), "{polled:?}");
    let (_, plain) = read("/plain", Until::Load);
    let (_, streamed) = read("/streams", Until::Load);
    assert!(plain < Duration::from_secs(1), "{plain:?}");
    assert!(streamed < Duration::from_millis(1_800), "{streamed:?}");
}

#[test]
fn an_error_without_a_body_keeps_its_status_and_a_file_its_type() {
    let read = reader();
    let (busy, _) = read("/busy", Until::Load);
    assert_eq!((busy.status, busy.html.as_str()), (429, ""));
    assert!(busy.url.ends_with("/busy") && busy.challenge.is_none());
    let (refused, _) = read("/cf", Until::Parsed);
    let challenge = refused.challenge.unwrap();
    assert_eq!((refused.status, challenge.kind.as_str()), (403, "block"));
    let (file, _) = read("/file.txt", Until::Load);
    assert_eq!(file.content_type, "text/plain");
    let kind = |(name, _): &&(String, String)| name == "content-type";
    let sent = file.headers.iter().find(kind).unwrap();
    assert!(sent.1.starts_with("text/plain"), "{sent:?}");
    assert_eq!(read("/plain", Until::Load).0.content_type, "text/html");
}

#[test]
fn an_app_that_shows_only_loading_is_not_ready_however_much_text_it_hides() {
    let read = reader();
    for how in ["idles", "works", "asks"] {
        for until in [Until::Load, Until::Parsed] {
            let (page, took) = read(&format!("/app/{how}"), until);
            let html = &page.html;
            assert!(
                html.contains("drawn drawn"),
                "{how} {until:?} {took:?} {html}"
            );
            assert!(took < Duration::from_secs(4), "{how} {until:?} {took:?}");
        }
    }
}

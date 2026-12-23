use std::thread;
use std::time::{Duration, Instant};

use super::{Loaded, Until};
use crate::pool::{Pool, Read, Settings};
use crate::testing;

/// `/pictured` marks its body once loaded, after an image that takes a while. `/shell` is an
/// empty app whose inline script, long enough to pass for text, fills it from a slow fetch, and
/// `/indented` one whose layout is.
fn pages(path: &str, _: u16) -> String {
    match path {
        "/pictured" => format!(
            "<title>Shop</title><body onload=\"document.body.dataset.done = 1\"><p>{}</p>\
             <img src=/picture>",
            "stock ".repeat(60)
        ),
        "/picture" => {
            thread::sleep(Duration::from_millis(700));
            String::new()
        }
        "/shell" => format!(
            "<title>App</title><div id=root></div><script>/* {} */ fetch('/data')\
             .then(r => r.text()).then(t => root.textContent = t)</script>",
            "bundle ".repeat(60)
        ),
        "/indented" => format!(
            "<title>Quotes</title><div id=root>{}Loading...</div><script>fetch('/data')\
             .then(r => r.text()).then(t => root.textContent = t)</script>",
            " \n".repeat(200)
        ),
        "/asks" => "<title>Asks</title><script>alert('hello'); const sure = confirm('sure?'); \
                    const name = prompt('name?'); onbeforeunload = e => e.preventDefault(); \
                    document.write('<p>answered ' + sure + ' ' + name + '</p>')</script>"
            .to_owned(),
        "/data" => {
            thread::sleep(Duration::from_millis(600));
            "filled ".repeat(60)
        }
        "/clears" => "<title>Just a moment...</title><script>setTimeout(() => \
                      { document.title = 'Shop'; }, 400)</script>"
            .to_owned(),
        "/hop" => {
            "<script>setTimeout(() => location.replace('/later'), 30)</script><img src=/stuck>"
                .to_owned()
        }
        "/stuck" => {
            thread::sleep(Duration::from_secs(6));
            String::new()
        }
        "/later" => {
            thread::sleep(Duration::from_millis(1300));
            format!("<title>Later</title><p>{}</p>", "arrived ".repeat(60))
        }
        "/moved" => "<script>setTimeout(() => location.replace('/halves'), 30)</script>".to_owned(),
        "/halves" => format!(
            "<title>Halves</title><p>{}</p><script src=/held></script><p>the tail</p>",
            "first half ".repeat(60)
        ),
        "/held" => {
            thread::sleep(Duration::from_millis(900));
            "1;".to_owned()
        }
        "/nested" => format!(
            "<title>Icons</title><p>short</p><svg><style><script>/* {} */</script></style></svg>",
            "rule ".repeat(60)
        ),
        "/sends" => "<script>location.replace('/gone')</script><p>on the way</p>".to_owned(),
        "/gone" => format!(
            "HTTP/1.1 410 Gone\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
             <title>Gone</title><p>{}</p>",
            "no more ".repeat(60)
        ),
        "/again" => {
            "<p>again</p><script>setTimeout(() => location.reload(), 150)</script>".to_owned()
        }
        hop if hop.starts_with("/spin/") => match hop.trim_start_matches("/spin/").parse() {
            Ok(60_u32..) => format!("<title>Still</title><p>{}</p>", "at last ".repeat(60)),
            Ok(turn) => format!(
                "<script>setTimeout(() => location.replace('/spin/{}'), 1)</script>",
                turn + 1
            ),
            Err(_) => String::new(),
        },
        other => slow(other),
    }
}

/// `/slow/N` takes a second to come, then moves on to the next, and stays at `/slow/6`.
fn slow(path: &str) -> String {
    let Some(turn) = path.strip_prefix("/slow/") else {
        return String::new();
    };
    thread::sleep(Duration::from_millis(1_000));
    match turn.parse() {
        Ok(6_u32..) => format!("<title>Still</title><p>{}</p>", "at last ".repeat(60)),
        turn => format!(
            "<script>setTimeout(() => location.replace('/slow/{}'), 1)</script>",
            turn.map_or(6, |turn| turn + 1)
        ),
    }
}

#[test]
fn a_parsed_read_skips_slow_images_but_still_waits_on_challenges() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        warm: false,
        browsers: 1,
        block_heavy: false,
        reserve: 0,
        ..Settings::default()
    });
    let read = |path: &str, until: Until| -> Loaded {
        let asked = Read {
            url: format!("{site}{path}"),
            deadline: Duration::from_secs(30),
            until,
            ..Read::default()
        };
        pool.read(&asked).unwrap().page
    };
    let done = "data-done=\"1\"";
    let started = Instant::now();
    assert!(read("/pictured", Until::Load).html.contains(done));
    assert!(started.elapsed() >= Duration::from_millis(700));
    let parsed = read("/pictured", Until::Parsed);
    assert!(parsed.html.contains("stock") && !parsed.html.contains(done));

    let cleared = read("/clears", Until::Parsed);
    let challenge = cleared.challenge.unwrap();
    assert_eq!(
        (challenge.vendor.as_str(), challenge.cleared),
        ("cloudflare", true)
    );
}

fn one_browser() -> Pool {
    Pool::new(Settings {
        warm: false,
        browsers: 1,
        block_heavy: false,
        reserve: 0,
        ..Settings::default()
    })
}

fn read(pool: &Pool, path: &str, until: Until) -> crate::error::Result<Loaded> {
    let asked = Read {
        url: format!("http://127.0.0.1:{}{path}", testing::serve(pages)),
        deadline: Duration::from_secs(30),
        until,
        ..Read::default()
    };
    pool.read(&asked).map(|outcome| outcome.page)
}

#[test]
fn an_app_still_empty_but_for_its_script_or_its_layout_is_read_once_filled() {
    let pool = one_browser();
    for path in ["/shell", "/indented"] {
        for until in [Until::Load, Until::Parsed] {
            let page = read(&pool, path, until).unwrap();
            assert!(page.html.contains("filled filled"), "{path} {until:?}");
        }
    }
}

#[test]
fn dialogs_a_page_opens_are_dismissed_and_never_hold_a_read() {
    let pool = one_browser();
    read(&pool, "/pictured", Until::Parsed).unwrap();
    for until in [Until::Load, Until::Parsed] {
        let started = Instant::now();
        let page = read(&pool, "/asks", until).unwrap();
        assert!(page.html.contains("answered false null"), "{}", page.html);
        assert!(started.elapsed() < Duration::from_secs(5), "{until:?}");
    }
}

#[test]
fn a_page_that_moves_on_before_it_loads_is_read_once_the_next_one_did() {
    let pool = one_browser();
    read(&pool, "/pictured", Until::Parsed).unwrap();
    for until in [Until::Load, Until::Parsed] {
        let started = Instant::now();
        let page = read(&pool, "/hop", until).unwrap();
        assert!(page.html.contains("arrived"), "{until:?} {}", page.html);
        let took = started.elapsed();
        assert!(took < Duration::from_secs(3), "{until:?} {took:?}");
    }
}

#[test]
fn a_page_a_parsed_read_was_sent_on_to_is_never_taken_half_parsed() {
    let page = read(&one_browser(), "/moved", Until::Parsed).unwrap();
    assert!(page.html.contains("the tail"), "{}", page.html);
}

#[test]
fn a_script_inside_a_style_counts_once_and_never_fails_a_parsed_read() {
    let page = read(&one_browser(), "/nested", Until::Parsed).unwrap();
    assert!(page.html.contains("short"), "{}", page.html);
}

#[test]
fn a_page_that_keeps_moving_on_never_fails_the_look_it_cuts_short() {
    let pool = one_browser();
    for until in [Until::Parsed, Until::Load, Until::Parsed] {
        let page = read(&pool, "/spin/0", until).unwrap();
        assert!(page.html.contains("at last"), "{until:?} {}", page.html);
    }
}

#[test]
fn a_page_whose_script_moves_it_on_while_it_is_parsed_is_read_where_it_lands() {
    let pool = one_browser();
    for until in [Until::Load, Until::Parsed] {
        let page = read(&pool, "/sends", until).unwrap();
        assert!(page.html.contains("no more"), "{until:?} {}", page.html);
        assert_eq!((page.status, page.challenge), (410, None), "{until:?}");
    }
}

#[test]
fn a_slow_chain_of_pages_is_followed_to_its_end_and_a_page_that_loads_itself_again_is_not() {
    let pool = one_browser();
    for until in [Until::Load, Until::Parsed] {
        let page = read(&pool, "/slow/0", until).unwrap();
        assert!(page.html.contains("at last"), "{until:?} {}", page.html);
    }
    let started = Instant::now();
    let page = read(&pool, "/again", Until::Load).unwrap();
    assert!(page.html.contains("again"), "{}", page.html);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(9), "{took:?}");
}

//! A renderer past the pool's memory cap, beside a read that keeps within it.

use std::thread;
use std::time::Duration;

use crate::Launch;
use crate::browser::Caps;
use crate::error::ErrorKind;
use crate::pool::PageOptions;
use crate::pool::{Pool, Settings};
use crate::testing;

fn pages(path: &str, _: u16) -> String {
    match path {
        "/hog" => {
            "<script>const kept = []; while (true) kept.push(new Array(1 << 20).fill(7))</script>"
        }
        _ => "<title>Calm</title><script>setTimeout(() => document.title = 'done', 1500)</script>",
    }
    .to_owned()
}

#[test]
fn a_renderer_past_the_cap_fails_only_its_own_read() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        launch: Launch {
            memory: Some(256 << 20),
            ..Launch::default()
        },
        browsers: 1,
        reserve: 0,
        caps: Caps::default(),
        ..Settings::default()
    });
    let deadline = Duration::from_secs(20);
    let read = |path: &str| {
        pool.with_page(deadline, &PageOptions::default(), |page| {
            page.goto(&format!("{site}{path}"))?;
            let waited = page.evaluate(
                "new Promise((done) => { const check = () => document.title === 'done' ? \
                 done(true) : setTimeout(check, 50); check(); })",
            );
            waited.and_then(|_| page.html())
        })
    };
    let (hog, calm) = thread::scope(|scope| {
        let hog = scope.spawn(|| read("/hog"));
        thread::sleep(Duration::from_millis(200));
        let calm = scope.spawn(|| read("/calm"));
        (hog.join().unwrap(), calm.join().unwrap())
    });
    let hog = hog.unwrap_err();
    assert_eq!(hog.code, ErrorKind::Limit);
    let named = hog.message.contains("of memory, past the cap of 256 MB");
    assert!(named, "{}", hog.message);
    assert!(calm.is_ok(), "{:?}", calm.err());
    assert_eq!(pool.status().started, 1, "the browser retired");
}

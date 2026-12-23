//! A renderer that dies the moment its page is lent.

use std::time::{Duration, Instant};

use crate::error::ErrorKind;
use crate::pool::PageOptions;
use crate::pool::{Pool, Settings};
use crate::testing::kill_renderers;

#[test]
fn a_renderer_killed_as_its_page_is_lent_fails_the_work_at_once() {
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let deadline = Duration::from_secs(20);
    for pause in [0, 200].map(Duration::from_millis) {
        let started = Instant::now();
        let ended = pool.with_page(deadline, &PageOptions::default(), |page| {
            kill_renderers(page.browser.group);
            std::thread::sleep(pause);
            page.evaluate("new Promise(() => {})").map(drop)
        });
        let code = ended.err().map(|failure| failure.code);
        assert_eq!(code, Some(ErrorKind::Crashed));
        let took = started.elapsed();
        assert!(took < Duration::from_secs(8), "{took:?}");
    }
    let next = pool.with_page(deadline, &PageOptions::default(), |page| page.evaluate("1"));
    assert_eq!(next.unwrap(), 1);
}

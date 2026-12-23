//! A renderer that dies the moment its page is lent.

use std::fs;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use crate::browser::Page;
use crate::error::ErrorKind;
use crate::pool::PageOptions;
use crate::pool::{Pool, Settings};
use crate::process::{runs_with, stat};

fn kill_renderers(page: &Page<'_>) {
    let group = page.browser.group.to_string();
    let pids = fs::read_dir("/proc").unwrap().flatten();
    let pids = pids.filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok());
    let members = pids.filter(|pid| stat(*pid, 2).as_deref() == Some(group.as_str()));
    let renderers = members.filter(|pid| runs_with(*pid, "--type=renderer"));
    for pid in renderers.filter_map(Pid::from_raw) {
        kill_process(pid, Signal::KILL).ok();
    }
}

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
            kill_renderers(page);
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

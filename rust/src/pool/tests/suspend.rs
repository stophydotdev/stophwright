//! Browsers that stop answering: suspended and resumed, as a host suspends an idle machine, or
//! hung between reads or during one.

use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use super::{marked_browsers_of_this_process, pages};
use crate::Launch;
use crate::error::ErrorKind;
use crate::pool::manager::Lease;
use crate::pool::{Pool, Read, Settings};
use crate::testing;

const HANG: &str = "--stophwright-pool-test-hangs-this";

#[test]
fn a_hung_idle_browser_is_replaced_before_a_read_takes_it() {
    let (pool, read) = marked_pool(HANG);
    pool.read(&read).unwrap();
    wait_until_idle(&pool);
    let hung = stop(HANG);
    let started = Instant::now();
    let replaced = pool.read(&read);
    let took = started.elapsed();
    resume(&hung);
    assert!(replaced.is_ok(), "{:?}", replaced.err());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(pool.status().started, 2);
}

const SUSPEND: &str = "--stophwright-pool-test-suspends-this";

#[test]
fn a_browser_suspended_and_resumed_serves_the_next_read() {
    let (pool, read) = marked_pool(SUSPEND);
    pool.read(&read).unwrap();
    let suspended = stop(SUSPEND);
    thread::sleep(Duration::from_secs(3));
    resume(&suspended);
    pool.read(&read).unwrap();
    assert_eq!((pool.status().started, pool.status().open), (1, 1));
}

const STARTS: &str = "--stophwright-pool-test-starts-slowly";

#[test]
fn a_browser_slow_to_answer_as_it_starts_is_waited_for_and_not_replaced() {
    let (pool, read) = marked_pool(STARTS);
    drop(pool.browsers().unwrap().0.get().unwrap());
    let starting = stop(STARTS);
    let served = thread::scope(|scope| {
        let reading = scope.spawn(|| pool.read(&read));
        thread::sleep(Duration::from_millis(1200));
        resume(&starting);
        reading.join().unwrap()
    });
    assert!(served.is_ok(), "{:?}", served.err());
    assert_eq!(pool.status().started, 1);
}

fn marked_pool(mark: &str) -> (Pool, Read) {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        warm: false,
        launch: Launch {
            args: vec![mark.to_owned()],
            ..Launch::default()
        },
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let read = Read {
        url: format!("{site}/"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    (pool, read)
}

/// A read returns before the browser closed its context, and until then the browser is not idle.
fn wait_until_idle(pool: &Pool) {
    let browsers = pool.browsers().unwrap();
    let (limit, every) = (Duration::from_secs(5), Duration::from_millis(5));
    let idle = crate::poll::until(limit, every, || {
        let pooled = browsers.0.get().unwrap();
        let _only = Lease::try_new(&pooled.browser)?;
        (!pooled.browser.shared()).then_some(())
    });
    assert!(idle.is_some(), "a read's context never closed");
}

fn stop(mark: &str) -> Vec<Pid> {
    let stopped: Vec<Pid> = marked_browsers_of_this_process(mark)
        .into_iter()
        .filter_map(Pid::from_raw)
        .collect();
    assert_eq!(
        stopped.len(),
        1,
        "stopped {} browsers, not one",
        stopped.len()
    );
    for pid in &stopped {
        kill_process(*pid, Signal::STOP).unwrap();
    }
    stopped
}

fn resume(stopped: &[Pid]) {
    for pid in stopped {
        kill_process(*pid, Signal::CONT).ok();
    }
}

const MID_READ: &str = "--stophwright-pool-test-hangs-mid-read";

#[test]
fn a_browser_hung_mid_read_fails_the_read_by_its_deadline_and_retires() {
    let (pool, read) = marked_pool(MID_READ);
    pool.read(&read).unwrap();
    let held = Read {
        url: format!("{}hangs", read.url),
        deadline: Duration::from_secs(4),
        ..read.clone()
    };
    let started = Instant::now();
    let (failed, took) = thread::scope(|scope| {
        let reading = scope.spawn(|| pool.read(&held));
        thread::sleep(Duration::from_millis(1500));
        let hung = stop(MID_READ);
        let failed = reading.join().unwrap();
        let took = started.elapsed();
        thread::sleep(Duration::from_secs(3));
        resume(&hung);
        (failed, took)
    });
    assert_eq!(
        failed.err().map(|failure| failure.code),
        Some(ErrorKind::Timeout)
    );
    assert!(took < Duration::from_millis(4700), "{took:?}");
    pool.read(&read).unwrap();
    assert_eq!(pool.status().started, 2);
}

const SHORT: &str = "--stophwright-pool-test-hangs-briefly";

#[test]
fn a_deadline_that_ends_during_the_probe_is_a_timeout_and_blames_no_browser() {
    let (pool, read) = marked_pool(SHORT);
    pool.read(&read).unwrap();
    let hung = stop(SHORT);
    let brief = Read {
        deadline: Duration::from_millis(300),
        ..read.clone()
    };
    let started = Instant::now();
    let late = pool.read(&brief).err().unwrap();
    resume(&hung);
    assert_eq!(late.code, ErrorKind::Timeout, "{late}");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    pool.read(&read).unwrap();
    assert_eq!(pool.status().started, 1);
}

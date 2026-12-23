use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use r2d2::ManageConnection;
use rustix::process::{Pid, Signal, kill_process};

use super::usable;
use crate::Launch;
use crate::browser::Caps;
use crate::pool::PageOptions;
use crate::pool::Read;
use crate::pool::manager::{Lease, Manager, Pooled};

fn manager() -> Manager {
    Manager {
        options: Launch::default().options().unwrap(),
        contexts: 3,
        retire_after: 150,
        retire_above: u64::MAX,
        started: Arc::default(),
        running: Arc::default(),
        taking: Mutex::default(),
        launching: Mutex::default(),
        failed: Arc::default(),
        fleet: Arc::default(),
    }
}

#[test]
fn a_retiring_browser_is_passed_over_before_its_probe_waits_on_it() {
    let manager = manager();
    let pooled = manager.connect().unwrap();
    let reading = Lease::try_new(&pooled.browser).unwrap();
    let group = Pid::from_raw(pooled.browser.group).unwrap();
    kill_process(group, Signal::STOP).unwrap();
    pooled.browser.retire();
    let started = Instant::now();
    let lent = usable(
        &pooled,
        (Caps::default(), &PageOptions::of(&Read::default())),
        Instant::now() + Duration::from_secs(5),
    );
    let took = started.elapsed();
    kill_process(group, Signal::CONT).ok();
    assert!(matches!(lent, Ok(None)), "a retiring browser was lent");
    assert!(took < Duration::from_millis(200), "{took:?}");
    drop(reading);
}

/// Whether a browser that answers nothing for a second is still lent.
fn is_lent_after_a_second(pooled: &Pooled) -> bool {
    let group = Pid::from_raw(pooled.browser.group).unwrap();
    kill_process(group, Signal::STOP).unwrap();
    let resumed = thread::spawn(move || {
        thread::sleep(Duration::from_secs(1));
        kill_process(group, Signal::CONT).unwrap();
    });
    let options = PageOptions::of(&Read::default());
    let until = Instant::now() + Duration::from_secs(20);
    let lent = usable(pooled, (Caps::default(), &options), until).unwrap();
    resumed.join().unwrap();
    lent.is_some()
}

#[test]
fn a_browser_other_reads_are_on_has_longer_to_answer_than_an_idle_one() {
    let manager = manager();
    let pooled = manager.connect().unwrap();
    pooled.browser.served.store(1, Ordering::SeqCst);
    assert!(!is_lent_after_a_second(&pooled), "an idle one was lent");
    let reading = Lease::try_new(&pooled.browser).unwrap();
    assert!(is_lent_after_a_second(&pooled), "a busy one was given up");
    drop(reading);
}

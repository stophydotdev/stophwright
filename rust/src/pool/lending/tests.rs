use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use r2d2::ManageConnection;
use rustix::process::{Pid, Signal, kill_process};

use super::usable;
use crate::Launch;
use crate::browser::Caps;
use crate::pool::PageOptions;
use crate::pool::Read;
use crate::pool::manager::{Lease, Manager};

#[test]
fn a_retiring_browser_is_passed_over_before_its_probe_waits_on_it() {
    let manager = Manager {
        options: Launch::default().options().unwrap(),
        contexts: 3,
        retire_after: 150,
        retire_above: u64::MAX,
        started: Arc::default(),
        running: Arc::default(),
        taking: Mutex::default(),
        launched: Condvar::new(),
        failed: Arc::default(),
        fleet: Arc::default(),
    };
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

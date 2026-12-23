use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use r2d2::ManageConnection;
use rustix::process::{Pid, Signal, kill_process, kill_process_group};

use super::{Lease, Manager};
use crate::Launch;
use crate::poll;
use crate::process::stat;

fn manager() -> Manager {
    Manager {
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
    }
}

#[test]
fn a_retiring_browser_lends_no_new_slot_and_stops_once_its_last_lease_returns() {
    let manager = manager();
    let pooled = manager.connect().unwrap();
    let browser = Arc::clone(&pooled.browser);
    let lease = Lease::try_new(&browser).unwrap();
    browser.retire();
    assert!(browser.alive(), "a browser stopped while a read held it");
    assert!(
        Lease::try_new(&browser).is_none(),
        "a retiring browser lent a slot"
    );
    drop(lease);
    assert!(!browser.alive(), "the browser outlived its last lease");
}

/// The pids whose process group is `group` and that have not exited, zombies left out.
fn live_members(group: i32) -> Vec<i32> {
    let entries = std::fs::read_dir("/proc").unwrap().flatten();
    let pids = entries.filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok());
    let member = |pid: &i32| stat(*pid, 2).and_then(|g| g.parse().ok()) == Some(group);
    pids.filter(member)
        .filter(|pid| stat(*pid, 0).as_deref() != Some("Z"))
        .collect()
}

#[test]
fn a_browser_whose_leader_was_killed_leaves_no_process_once_it_retires() {
    let manager = manager();
    let mut pooled = manager.connect().unwrap();
    let group = pooled.browser.group;
    let own = std::fs::read_to_string(format!("/proc/{group}/cgroup")).unwrap();
    let cgroup = own
        .trim()
        .strip_prefix("0::")
        .map(|path| std::path::Path::new("/sys/fs/cgroup").join(path.trim_start_matches('/')));
    let mut orphan = Command::new("sleep")
        .arg("60")
        .process_group(group)
        .spawn()
        .unwrap();
    assert!(live_members(group).len() > 2, "{:?}", live_members(group));
    kill_process(Pid::from_raw(group).unwrap(), Signal::KILL).unwrap();
    poll::until(Duration::from_secs(5), Duration::from_millis(10), || {
        manager.is_valid(&mut pooled).is_err().then_some(())
    })
    .unwrap();
    drop(pooled);
    let ours = |path: &PathBuf| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.starts_with("stophwright-"))
    };
    let cgroup = cgroup.filter(ours);
    let stopped =
        || live_members(group).is_empty() && cgroup.as_ref().is_none_or(|made| !made.exists());
    let gone = poll::until(Duration::from_secs(10), Duration::from_millis(20), || {
        stopped().then_some(())
    });
    let left = live_members(group);
    let orphan_ended = orphan.try_wait().map_or(true, |status| status.is_some());
    orphan.kill().ok();
    assert!(gone.is_some(), "left running: {left:?}, cgroup {cgroup:?}");
    assert!(orphan_ended, "a process of its group outlived it");
}

#[test]
fn a_retired_browser_stops_its_renderer_watch_and_leaves_the_count_though_a_slot_remains() {
    let mut manager = manager();
    manager.options.launch.memory = Some(1 << 30);
    let pooled = manager.connect().unwrap();
    assert_eq!(manager.running.load(Ordering::SeqCst), 1);
    let watching = |held: &Option<(crate::process::Browser, super::Capped)>| {
        held.as_ref().is_some_and(|(_, capped)| capped.watching())
    };
    assert!(
        watching(&pooled.browser.process.lock().unwrap()),
        "no renderer watch ran"
    );
    pooled.browser.retire();
    let held = pooled.browser.process.lock().unwrap().is_some();
    assert!(!held, "the watch and the browser outlived the retirement");
    assert_eq!(manager.running.load(Ordering::SeqCst), 0);
    drop(pooled);
    assert_eq!(manager.running.load(Ordering::SeqCst), 0, "counted twice");
}

#[test]
fn a_hung_browser_a_read_lost_is_killed_without_waiting_out_the_grace() {
    let manager = manager();
    let mut pooled = manager.connect().unwrap();
    let group = pooled.browser.group;
    kill_process_group(Pid::from_raw(group).unwrap(), Signal::STOP).unwrap();
    pooled.lost = true;
    let started = Instant::now();
    assert!(manager.has_broken(&mut pooled));
    drop(pooled);
    let gone = poll::until(Duration::from_secs(10), Duration::from_millis(10), || {
        live_members(group).is_empty().then_some(())
    });
    let took = started.elapsed();
    kill_process_group(Pid::from_raw(group).unwrap(), Signal::KILL).ok();
    assert!(gone.is_some(), "{:?} left", live_members(group));
    assert!(took < Duration::from_secs(2), "{took:?}");
}

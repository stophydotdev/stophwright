//! One pool's browsers from launch until their processes stopped, so a pool that drops waits
//! for its own browsers, and for no other pool's.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

use super::reaper;
use crate::process::{self, Options, Started};

/// The longest [`Fleet::close`] waits for launches and stops before it kills what is left.
const CLOSE_FOR: Duration = Duration::from_secs(30);

/// The longest a launch waits for the reaper to catch up before it gives up.
const BACKLOG_WAIT: Duration = Duration::from_secs(5);

const BACKLOG_RECHECK: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(crate) struct Fleet {
    /// Set once the pool drops: a launch in flight gives up, and no new one starts.
    closed: AtomicBool,
    counts: Mutex<Counts>,
    changed: Condvar,
}

#[derive(Default)]
struct Counts {
    launching: u32,
    /// The leader of each browser's process group, started and not stopped yet, with its
    /// start time, so a group whose number names another by now is never killed.
    groups: Vec<Started>,
}

impl Fleet {
    /// Starts a browser, unless the pool closes before it is up, or the reaper has more browsers to
    /// stop than it may queue: more launches would only add memory while old browsers still hold
    /// theirs.
    pub(crate) fn launch(self: &Arc<Self>, options: &Options) -> Result<process::Browser, String> {
        self.wait_for_reaper()?;
        let open = self.counted(|counts| {
            let open = !self.closed.load(Ordering::SeqCst);
            counts.launching += u32::from(open);
            open
        });
        if !open {
            return Err("the pool closed".to_owned());
        }
        let started = process::start(options, &self.closed);
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        counts.launching = counts.launching.saturating_sub(1);
        let browser = started.inspect_err(|_| self.changed.notify_all())?;
        counts.groups.push(browser.started());
        self.changed.notify_all();
        let closed = self.closed.load(Ordering::SeqCst);
        drop(counts);
        if closed {
            reaper::reap(browser, Arc::clone(self));
            return Err("the pool closed while the browser started".to_owned());
        }
        Ok(browser)
    }

    fn wait_for_reaper(&self) -> Result<(), String> {
        let until = Instant::now() + BACKLOG_WAIT;
        let behind = || reaper::backlog() >= reaper::QUEUE && !self.closed.load(Ordering::SeqCst);
        while behind() && Instant::now() < until {
            std::thread::sleep(BACKLOG_RECHECK);
        }
        if behind() {
            let left = reaper::backlog();
            return Err(format!("{left} retired browsers are still stopping"));
        }
        Ok(())
    }

    /// A leader names its group by its pid and start time together, as its pid alone may name
    /// another browser's by the time it is counted.
    pub(crate) fn stopped(&self, leader: Started) {
        self.counted(|counts| counts.groups.retain(|kept| *kept != leader));
        self.changed.notify_all();
    }

    fn counted<T>(&self, change: impl FnOnce(&mut Counts) -> T) -> T {
        change(&mut self.counts.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn close(&self) {
        self.counted(|_| self.closed.store(true, Ordering::SeqCst));
    }

    /// Waits for every launch and browser to end, for at most [`CLOSE_FOR`], then kills the process
    /// group of each browser left. Call it once the pool let go of its browsers.
    pub(crate) fn wait_closed(&self) {
        let until = Instant::now() + CLOSE_FOR;
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let left =
            || Some(until.saturating_duration_since(Instant::now())).filter(|left| !left.is_zero());
        while let Some(left) = left().filter(|_| counts.launching > 0 || !counts.groups.is_empty())
        {
            let waited = self.changed.wait_timeout(counts, left);
            counts = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        let ours = counts.groups.drain(..).filter(|leader| leader.still_ours());
        for group in ours.filter_map(|leader| Pid::from_raw(leader.pid)) {
            kill_process_group(group, Signal::KILL).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Fleet;
    use crate::process::Started;

    #[test]
    fn a_stopped_browser_whose_pid_now_names_another_leaves_the_other_counted() {
        let fleet = Fleet::default();
        let live = Started {
            pid: 4242,
            start_time: Some(2),
        };
        fleet.counted(|counts| counts.groups.push(live));
        fleet.stopped(Started {
            start_time: Some(1),
            ..live
        });
        assert!(fleet.counted(|counts| counts.groups.contains(&live)));
        fleet.stopped(live);
        assert!(fleet.counted(|counts| counts.groups.is_empty()));
    }
}

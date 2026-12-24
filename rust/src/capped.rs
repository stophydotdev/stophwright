//! A watch that kills any renderer of one browser past the memory cap, blaming no read: the read
//! whose tab the renderer ran fails with `limit`, naming the cap, and the reads beside it on the
//! same browser go on.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use crate::error::{Error, ErrorKind};
use crate::process::{self, processes_of};

/// How often the memory watch reads the renderers' memory. A page that allocates 1 GB a second
/// passes the cap by at most a tenth of that before it is stopped.
const POLL: Duration = Duration::from_millis(100);

/// How a renderer's command line names it. The zygote forks renderers and rewrites their
/// command line into one string, so the switch is not an argument of its own.
const RENDERER: &str = "--type=renderer";

/// The watch, which ends when this drops.
pub(crate) struct Capped(Option<(Sender<()>, JoinHandle<()>)>);

/// The last renderer the watch killed: when, what it held, and the cap it passed.
#[derive(Clone, Default)]
pub(crate) struct Killed(Arc<Mutex<Option<(Instant, u64, u64)>>>);

impl Killed {
    fn note(&self, held: u64, cap: u64) {
        let gone = Some((Instant::now(), held, cap));
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = gone;
    }

    /// Says so in `failure` when it is a crash and the watch killed a renderer since `began`.
    pub(crate) fn explain(&self, failure: Error, began: Instant) -> Error {
        let last = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let last = last.filter(|(at, ..)| failure.code == ErrorKind::Crashed && *at >= began);
        let Some((_, held, cap)) = last else {
            return failure;
        };
        let (held, cap) = (held >> 20, cap >> 20);
        let message = format!(
            "the page's renderer held {held} MB of memory, past the cap of {cap} MB \
             (`Launch::memory`), so stophwright killed it"
        );
        Error {
            code: ErrorKind::Limit,
            message,
            ..failure
        }
    }
}

impl Capped {
    /// Watches the renderers of the browser `group`, in its `cgroup` if it has one, when there is a
    /// `cap`.
    pub(crate) fn start(
        (group, cgroup): (i32, Option<PathBuf>),
        cap: Option<u64>,
        killed: &Killed,
    ) -> Self {
        let killed = killed.clone();
        Self(cap.and_then(|cap| {
            let (stop, stopped) = mpsc::channel();
            let note = move |(_, held)| killed.note(held, cap);
            let processes = move || processes_of(group, cgroup.as_deref());
            let watching = thread::Builder::new()
                .name("stophwright-renderers".to_owned())
                .spawn(move || watch(processes, cap, &stopped, note));
            watching.ok().map(|thread| (stop, thread))
        }))
    }

    #[cfg(test)]
    pub(crate) fn watching(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|(_, thread)| !thread.is_finished())
    }
}

impl Drop for Capped {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.0.take() {
            drop(stop);
            thread.join().ok();
        }
    }
}

/// Kills each renderer among a browser's `processes` that holds more than `cap`, until `stopped`,
/// and gives `killed` the pid of each and what it held.
fn watch(
    processes: impl Fn() -> Vec<i32>,
    cap: u64,
    stopped: &Receiver<()>,
    killed: impl Fn((i32, u64)),
) {
    while stopped.recv_timeout(POLL) == Err(RecvTimeoutError::Timeout) {
        let kill =
            |pid| Pid::from_raw(pid).is_some_and(|id| kill_process(id, Signal::KILL).is_ok());
        let over = renderers(processes()).filter(|(_, held)| *held > cap);
        over.filter(|(pid, _)| kill(*pid)).for_each(&killed);
    }
}

/// Each renderer among a browser's processes, and the memory it holds: resident, plus what the
/// kernel swapped out of it.
fn renderers(processes: Vec<i32>) -> impl Iterator<Item = (i32, u64)> {
    let renderers = processes
        .into_iter()
        .filter(|pid| process::runs_with(*pid, RENDERER));
    renderers.filter_map(|pid| {
        let held = |name| process::kilobytes(&format!("/proc/{pid}/status"), name);
        let swapped = held("VmSwap:").unwrap_or(0);
        Some((pid, held("VmRSS:")?.saturating_add(swapped)))
    })
}

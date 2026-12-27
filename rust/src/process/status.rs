//! What the system says about a process: whether it exited, without reaping it, and what
//! `/proc` shows of it.

use std::fs;
use std::path::Path;

use rustix::process::{Pid, WaitId, WaitIdOptions, test_kill_process, waitid};

use super::cgroup::listed;
use super::{POLL, SHUTDOWN_GRACE};
use crate::poll;

pub(crate) fn wait_for_exit(pid: Pid) {
    poll::until(SHUTDOWN_GRACE, POLL, || exited(pid).then_some(()));
}

/// A child of this process stays unreaped, so its pid still names its process group.
pub(crate) fn exited(pid: Pid) -> bool {
    exit_of(pid).is_some()
}

/// How the process ended, or `None` while it lives. `waitid` on macOS can report a stopped process,
/// which nobody asked for, and which still lives.
pub(super) fn exit_of(pid: Pid) -> Option<String> {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(pid), options) {
        Ok(status) => {
            let status = status?;
            let code = status
                .exit_status()
                .map(|code| format!("exit status: {code}"));
            let signal = status.terminating_signal();
            code.or_else(|| signal.map(|signal| format!("signal: {signal}")))
        }
        Err(_) => (!alive(pid)).then(|| "gone".to_owned()),
    }
}

/// A process that exited but was not yet reaped by its parent counts as gone.
pub(crate) fn alive(pid: Pid) -> bool {
    test_kill_process(pid).is_ok() && stat(pid.as_raw_nonzero().get(), 0).as_deref() != Some("Z")
}

pub(crate) fn pids() -> impl Iterator<Item = i32> {
    let entries = fs::read_dir("/proc").into_iter().flatten().flatten();
    entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok())
}

/// Every process in the process group `group`, zombies included.
pub(crate) fn members(group: i32) -> impl Iterator<Item = i32> {
    let group = group.to_string();
    pids().filter(move |pid| stat(*pid, 2).as_deref() == Some(group.as_str()))
}

/// Every process of a browser: those its `cgroup` lists or, without one that lists its leader, those
/// of its process group, which takes a look at every process on the machine. Google Chrome has
/// systemd move it to another cgroup soon after it starts, and leaves its crash handlers behind.
pub(crate) fn processes_of(group: i32, cgroup: Option<&Path>) -> Vec<i32> {
    let listed = cgroup.and_then(listed).filter(|pids| pids.contains(&group));
    listed.unwrap_or_else(|| members(group).collect())
}

/// Field `index` of `/proc/<pid>/stat` after the process's name, which may hold spaces: 0 is its
/// state, 2 its process group, 19 when it started, in clock ticks after boot.
pub(crate) fn stat(pid: i32, index: usize) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().nth(index).map(str::to_owned)
}

/// Whether the command line of the process `pid` holds `text`, in one argument or across them.
pub(crate) fn runs_with(pid: i32, text: &str) -> bool {
    let words = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    words
        .windows(text.len())
        .any(|part| part == text.as_bytes())
}

/// How many bytes the `/proc` file at `path` gives on the line that starts with `name`, where it
/// counts them in kB.
pub(crate) fn kilobytes(path: &str, name: &str) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().find_map(|line| line.strip_prefix(name))?;
    let kilobytes: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kilobytes.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    use rustix::process::{Pid, Signal, kill_process};

    use super::{exit_of, wait_for_exit};

    #[test]
    fn a_stopped_process_lives_and_a_killed_one_does_not() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = Pid::from_child(&child);
        let running = exit_of(pid);
        kill_process(pid, Signal::STOP).unwrap();
        thread::sleep(Duration::from_millis(200));
        let stopped = exit_of(pid);
        child.kill().unwrap();
        wait_for_exit(pid);
        let killed = exit_of(pid);
        child.wait().unwrap();
        assert_eq!((running, stopped), (None, None));
        assert_eq!(killed.as_deref(), Some("signal: 9"));
    }
}

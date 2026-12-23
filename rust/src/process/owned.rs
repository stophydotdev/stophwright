//! Signals reach only processes stophwright started, since a pid outlives the process it named.

use rustix::process::{Pid, Signal, WaitOptions, kill_process_group, waitpgid};

use super::{POLL, SHUTDOWN_GRACE, members, stat, wait_for_exit};
use crate::poll;

/// A process that leads its own process group, named by its pid and the moment it started.
///
/// The start time is `None` where the system does not report one, as outside Linux, and then only
/// the pid names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Started {
    pub pid: i32,
    /// Clock ticks after boot, field 22 of `/proc/<pid>/stat`.
    pub start_time: Option<u64>,
}

impl Started {
    pub(crate) fn of(pid: i32) -> Self {
        Self {
            pid,
            start_time: start_time(pid),
        }
    }

    /// A pid no process holds proves nothing about its group: once the group empties, its number
    /// can lead a new one.
    pub(crate) fn still_ours(self) -> bool {
        ours(start_time(self.pid), self.start_time)
    }
}

const fn ours(now: Option<u64>, recorded: Option<u64>) -> bool {
    match (now, recorded) {
        (Some(now), Some(then)) => now == then,
        (None, None) => cfg!(not(target_os = "linux")),
        _ => false,
    }
}

fn start_time(pid: i32) -> Option<u64> {
    stat(pid, 19)?.parse().ok()
}

/// Ends the process group of `leader`, a child of this process not reaped yet, so its pid names its
/// group whatever `/proc` says. It gets no grace to exit when `hung`.
pub(super) fn end_child(leader: Pid, hung: bool) {
    if !hung {
        kill_process_group(leader, Signal::TERM).ok();
        wait_for_exit(leader);
    }
    poll::until(SHUTDOWN_GRACE, POLL, || {
        kill_process_group(leader, Signal::KILL).ok();
        none_left(leader.as_raw_nonzero().get()).then_some(())
    });
    poll::until(SHUTDOWN_GRACE, POLL, || {
        let reaped = waitpgid(leader, WaitOptions::NOHANG);
        matches!(reaped, Err(rustix::io::Errno::CHILD)).then_some(())
    });
}

/// Whether no process of the group `group` lives, zombies left out.
fn none_left(group: i32) -> bool {
    members(group).all(|pid| stat(pid, 0).is_none_or(|state| state == "Z"))
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use std::io;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    use rustix::process::Pid;

    use super::{Started, end_child, none_left, ours};

    fn spawn(program: &str, args: &[&str]) -> io::Result<(Child, i32)> {
        let child = Command::new(program).args(args).process_group(0).spawn()?;
        let pid = Pid::from_child(&child).as_raw_nonzero().get();
        Ok((child, pid))
    }

    fn running(child: &mut Child) -> bool {
        matches!(child.try_wait(), Ok(None))
    }

    #[test]
    fn an_owned_group_ends_without_a_start_time_its_leader_and_children_alike() {
        let (mut child, pid) = spawn("sh", &["-c", "sleep 60 & sleep 60"]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!none_left(pid));
        end_child(Pid::from_raw(pid).unwrap(), false);
        assert!(none_left(pid), "a process of the group lives on");
        assert!(child.try_wait().is_err() || !running(&mut child));
    }

    #[test]
    fn a_process_is_ours_while_it_runs_and_another_with_its_pid_is_not() {
        let (mut child, pid) = spawn("sleep", &["60"]).unwrap();
        let started = Started::of(pid);
        let later = started.start_time.map(|ticks| ticks + 1);
        let another = Started {
            start_time: later,
            ..started
        };
        let ours = (started.still_ours(), another.still_ours());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(ours, (true, false));
        assert!(
            !started.still_ours(),
            "a pid no process holds counts as ours"
        );
    }

    #[test]
    fn only_a_start_time_read_now_that_matches_the_recorded_one_counts_as_ours() {
        assert!(ours(Some(5), Some(5)));
        let refused = [
            (Some(6), Some(5)),
            (None, Some(5)),
            (Some(5), None),
            (None, None),
        ];
        for (now, recorded) in refused {
            assert!(!ours(now, recorded), "{now:?} {recorded:?}");
        }
    }
}

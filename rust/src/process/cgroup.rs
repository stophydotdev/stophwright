//! A cgroup of its own for each browser this process supervises, where cgroup v2 lets this
//! process make one: retiring the browser kills everything in it, even a process that left
//! the browser's process group or outlived its leader.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};

use super::{POLL, SHUTDOWN_GRACE, members};
use crate::browser::identity::random_seed;
use crate::poll;

/// Every process of a browser: those its `cgroup` lists or, without one that answers, those of its
/// process group, which takes a look at every process on the machine.
pub(crate) fn processes_of(group: i32, cgroup: Option<&Path>) -> Vec<i32> {
    let listed = cgroup.and_then(listed).filter(|pids| !pids.is_empty());
    listed.unwrap_or_else(|| members(group).collect())
}

/// `None` when the cgroup cannot be read, as once it is gone.
fn listed(cgroup: &Path) -> Option<Vec<i32>> {
    let pids = fs::read_to_string(cgroup.join("cgroup.procs")).ok()?;
    Some(pids.lines().filter_map(|pid| pid.parse().ok()).collect())
}

pub(crate) const CGROUPS: &str = "/sys/fs/cgroup";

/// This process's cgroup v2 folder.
pub(crate) fn own_cgroup() -> Option<PathBuf> {
    let groups = fs::read_to_string("/proc/self/cgroup").ok()?;
    let path = groups.lines().find_map(|line| line.strip_prefix("0::"))?;
    Some(Path::new(CGROUPS).join(path.trim().trim_start_matches('/')))
}

/// One browser's cgroup, made under this process's own. Dropping it kills every process left in it.
#[derive(Debug)]
pub(crate) struct Cgroup {
    path: PathBuf,
}

impl Cgroup {
    /// `None` where there is no cgroup v2 or it does not let this process make one, as in most
    /// containers: the browser's process group is then all that holds it.
    pub(crate) fn make() -> Option<Self> {
        Self::make_in(&own_cgroup()?)
    }

    /// `None`, leaving nothing behind, where a folder there is no cgroup: on a host that mounts
    /// cgroup v1 and v2 side by side, [`CGROUPS`] is a plain `tmpfs`.
    fn make_in(parent: &Path) -> Option<Self> {
        let path = parent.join(format!("stophwright-{:016x}", random_seed()));
        fs::create_dir(&path).ok()?;
        if !path.join("cgroup.procs").is_file() {
            fs::remove_dir(&path).ok();
            return None;
        }
        Some(Self { path })
    }

    /// Writes `value` to the control file `name`, never creating it: a kernel without the
    /// file must not get a plain one, which would keep the folder from being removed.
    fn control(&self, name: &str, value: &str) -> bool {
        let file = OpenOptions::new().write(true).open(self.path.join(name));
        file.and_then(|mut file| file.write_all(value.as_bytes()))
            .is_ok()
    }

    /// Moves `pid` into the cgroup. Its children forked from now on start in it.
    pub(crate) fn adopt(&self, pid: i32) -> bool {
        self.control("cgroup.procs", &pid.to_string())
    }

    /// Moves in every process of the process group `group`, for those its leader forked before it
    /// was adopted.
    pub(crate) fn adopt_group(&self, group: i32) {
        for pid in members(group) {
            self.adopt(pid);
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn processes(&self) -> Vec<i32> {
        listed(&self.path).unwrap_or_default()
    }

    /// Kills every process in the cgroup and waits until none is left, for at most
    /// [`SHUTDOWN_GRACE`].
    pub(crate) fn kill(&self) {
        let at_once = self.control("cgroup.kill", "1");
        self.kill_until_empty(at_once);
    }

    /// Unless `cgroup.kill` ended it at once, kills what it lists on every look, as a process may
    /// fork between one look and its kill.
    fn kill_until_empty(&self, at_once: bool) {
        poll::until(SHUTDOWN_GRACE, POLL, || {
            let left = self.processes();
            let pids = left
                .iter()
                .filter(|_| !at_once)
                .filter_map(|pid| Pid::from_raw(*pid));
            pids.map(|pid| kill_process(pid, Signal::KILL))
                .for_each(drop);
            left.is_empty().then_some(())
        });
    }
}

impl Drop for Cgroup {
    fn drop(&mut self) {
        self.kill();
        let every = Duration::from_millis(20);
        poll::until(SHUTDOWN_GRACE, every, || fs::remove_dir(&self.path).ok());
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    use super::{Cgroup, processes_of};

    #[test]
    fn a_folder_that_is_no_cgroup_is_removed_and_never_gets_a_control_file() {
        let seed = crate::browser::identity::random_seed();
        let parent = std::env::temp_dir().join(format!("stophwright-cgroup-{seed:016x}"));
        std::fs::create_dir(&parent).unwrap();
        assert!(Cgroup::make_in(&parent).is_none());
        assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
        let plain = Cgroup {
            path: parent.clone(),
        };
        plain.kill();
        assert!(!plain.adopt(1));
        assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
        drop(plain);
        assert!(!parent.exists(), "an empty folder is removed");
    }

    #[test]
    fn a_cgroup_that_does_not_answer_leaves_the_process_group_to_list() {
        let mut leader = Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let group = i32::try_from(leader.id()).unwrap();
        let empty = std::env::temp_dir().join(format!("stophwright-empty-{group}"));
        std::fs::create_dir(&empty).unwrap();
        let unread = processes_of(group, Some(&empty));
        std::fs::write(empty.join("cgroup.procs"), "").unwrap();
        let nobody = processes_of(group, Some(&empty));
        std::fs::write(empty.join("cgroup.procs"), "1\n2\n").unwrap();
        let two = processes_of(group, Some(&empty));
        let without = processes_of(group, None);
        std::fs::remove_dir_all(&empty).unwrap();
        leader.kill().unwrap();
        leader.wait().unwrap();
        assert_eq!([unread, nobody, without], [[group], [group], [group]]);
        assert_eq!(two, [1, 2]);
    }

    #[test]
    fn without_cgroup_kill_a_process_that_keeps_forking_still_ends() {
        let Some(cgroup) = Cgroup::make() else {
            return;
        };
        let mut forking = Command::new("sh")
            .args(["-c", "while true; do sleep 5 & sleep 0.01; done"])
            .spawn()
            .unwrap();
        assert!(cgroup.adopt(i32::try_from(forking.id()).unwrap()));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(cgroup.processes().len() > 2);
        cgroup.kill_until_empty(false);
        let left = cgroup.processes();
        forking.wait().ok();
        assert!(left.is_empty(), "{left:?}");
    }
}

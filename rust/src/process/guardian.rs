//! What stops a browser whose program died without dropping it, as one killed outright does:
//! a small shell waits on a pipe only this process holds, which closes when it dies.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use super::environment::confine;

/// Waits until its input closes, then ends the process group `$1`. With `$2`, a throwaway
/// profile, at once, and removes that folder; without, the browser first gets 5 seconds to
/// write its profile out.
const SCRIPT: &str = r#"
read -r _
tries=0
if [ -z "$2" ]; then
  kill -s TERM -- "-$1"
  while [ "$tries" -lt 50 ] && kill -s 0 -- "-$1"; do sleep 0.1; tries=$((tries + 1)); done
fi
kill -s KILL -- "-$1"
[ -z "$2" ] && exit
tries=0
until rm -rf -- "$2" || [ "$tries" -ge 50 ]; do sleep 0.1; tries=$((tries + 1)); done
"#;

/// Holds the pipe to the shell, so dropping it calls the shell off before the pipe closes.
pub(super) struct Guardian(Child);

impl Guardian {
    /// Watches over the browser that leads the process group `group`, and removes its throwaway
    /// `profile` after it. `None` where no shell starts: the browser then outlives a killed
    /// program.
    pub(super) fn over(group: i32, profile: Option<&Path>) -> Option<Self> {
        let mut shell = Command::new("/bin/sh");
        let shell = confine(&mut shell)
            .args(["-c", SCRIPT, "stophwright-guardian", &group.to_string()])
            .args(profile)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        shell.ok().map(Self)
    }
}

impl Drop for Guardian {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::Guardian;
    use crate::process::profile::fresh_profile;

    fn sleeper() -> (std::process::Child, i32) {
        let child = Command::new("sleep").arg("30").process_group(0).spawn();
        let child = child.unwrap();
        let group = i32::try_from(child.id()).unwrap();
        (child, group)
    }

    #[test]
    fn a_program_that_dies_takes_its_browser_and_throwaway_profile_with_it() {
        let started = Instant::now();
        for throwaway in [true, false] {
            let (mut browser, group) = sleeper();
            let profile = fresh_profile().unwrap();
            let owned = throwaway.then_some(profile.as_path());
            let mut guardian = Guardian::over(group, owned).unwrap();
            drop(guardian.0.stdin.take());
            let ended = browser.wait().unwrap().signal();
            assert_eq!(ended, Some(if throwaway { 9 } else { 15 }));
            guardian.0.wait().unwrap();
            assert_eq!(profile.exists(), !throwaway);
            std::fs::remove_dir_all(profile).ok();
        }
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_guardian_called_off_leaves_the_browser_alone() {
        let (mut browser, group) = sleeper();
        drop(Guardian::over(group, None).unwrap());
        std::thread::sleep(Duration::from_millis(300));
        assert!(browser.try_wait().unwrap().is_none());
        browser.kill().unwrap();
        browser.wait().unwrap();
    }
}

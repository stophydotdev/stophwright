//! Which browser a file starts, in the browser's own words.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use crate::net::lists::write_atomically;
use crate::{home, poll};

const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
const RECHECK: Duration = Duration::from_millis(2);
const SMALLEST_BROWSER: u64 = 50_000_000;

/// The brand a page sees, and a version such as `159.0.8154.112`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Version {
    pub(super) brand: &'static str,
    pub(super) full: String,
}

/// Which build a file is: its inode, size, and time of change in nanoseconds. An update changes it.
type Build = (u64, u64, String);

/// Looks once for each build while this process runs, and others can be looked up at the same time.
/// `None` when the browser does not say, as when a busy machine starts it too slowly: the next
/// launch asks again.
pub(super) fn of(chrome: &Path) -> Option<Version> {
    type Known = HashMap<(PathBuf, Build), Arc<OnceLock<Option<Version>>>>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    let build = build(chrome)?;
    let kept = kept(&build);
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let file = (chrome.to_owned(), build);
    let asked = Arc::clone(known().entry(file.clone()).or_default());
    let version = asked.get_or_init(|| remembered(chrome, kept)).clone();
    if version.is_none() {
        known().remove(&file);
    }
    version
}

/// Asking starts a process, so the answer is kept for the next one, in a file the Python and Node.js
/// packages share.
fn remembered(chrome: &Path, kept: Option<PathBuf>) -> Option<Version> {
    let known = kept.as_ref().and_then(|kept| fs::read_to_string(kept).ok());
    let known = known.filter(|known| known.ends_with('\n'));
    if let Some(version) = known.as_deref().and_then(parsed) {
        return Some(version);
    }
    let said = answer(chrome)?;
    let version = parsed(&said)?;
    if let Some(kept) = kept {
        write_atomically(&kept, said.as_bytes()).ok();
    }
    Some(version)
}

fn build(chrome: &Path) -> Option<Build> {
    let file = fs::metadata(chrome).ok()?;
    if file.size() < SMALLEST_BROWSER
        && let Some(target) = wrapper_target(chrome)
    {
        return Some(target);
    }
    let changed = format!("{}{:09}", file.mtime(), file.mtime_nsec());
    Some((file.ino(), file.size(), changed))
}

/// Resolves the real binary behind a shell wrapper (`exec /path/to/chromium ...`) so system
/// wrappers share the disk version cache while still invalidating when the browser updates.
fn wrapper_target(script: &Path) -> Option<Build> {
    let text = fs::read_to_string(script).ok()?;
    let target = text.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("exec ")?.trim_start();
        let path = rest
            .strip_prefix('"')
            .and_then(|s| s.split('"').next())
            .or_else(|| rest.strip_prefix('\'').and_then(|s| s.split('\'').next()))
            .or_else(|| rest.split_whitespace().next())?;
        path.starts_with('/').then_some(path)
    })?;
    let file = fs::metadata(target).ok()?;
    if file.size() < SMALLEST_BROWSER {
        return None;
    }
    let changed = format!("{}{:09}", file.mtime(), file.mtime_nsec());
    Some((file.ino(), file.size(), changed))
}

/// A small file may be a script, which stays the same when the browser behind it is updated.
fn kept((inode, size, changed): &Build) -> Option<PathBuf> {
    let versions = home::cache_dir().ok()?.join("versions");
    (*size >= SMALLEST_BROWSER).then(|| versions.join(format!("{inode}-{size}-{changed}")))
}

fn answer(chrome: &Path) -> Option<String> {
    let mut child = Command::new(chrome)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let done = poll::until(ANSWERS_WITHIN, RECHECK, || child.try_wait().ok().flatten());
    if done.is_none() {
        child.kill().ok();
        child.wait().ok();
    }
    let mut said = String::new();
    let answered = done.is_some_and(|status| status.success());
    let mut output = child.stdout.take().filter(|_| answered)?;
    output.read_to_string(&mut said).ok()?;
    Some(said)
}

/// Google's test builds say `Google Chrome for Testing` here and `Chromium` to a page.
fn parsed(said: &str) -> Option<Version> {
    let full = said.split_whitespace().find(|word| {
        let parts = word.split('.');
        parts.clone().count() == 4 && parts.into_iter().all(|part| part.parse::<u32>().is_ok())
    })?;
    let chrome = said.contains("Google Chrome") && !said.contains("for Testing");
    let known = chrome || said.contains("Chrom");
    known.then(|| Version {
        brand: if chrome { "Google Chrome" } else { "Chromium" },
        full: full.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::os::unix::fs::PermissionsExt;

    use super::{SMALLEST_BROWSER, Version, build, kept, of, parsed, remembered};
    use crate::browser::identity::random_seed;

    #[test]
    fn a_browser_is_named_as_its_pages_see_it() {
        for (said, brand) in [
            ("Google Chrome for Testing 159.0.8154.112 \n", "Chromium"),
            ("Chromium 159.0.8154.112 built on Debian", "Chromium"),
            ("Google Chrome 159.0.8154.112", "Google Chrome"),
        ] {
            let full = "159.0.8154.112".to_owned();
            assert_eq!(parsed(said), Some(Version { brand, full }), "{said}");
        }
        assert_eq!(parsed("Mozilla Firefox 150.0"), None);
        assert_eq!(of("/bin/false".as_ref()), None);
    }

    #[test]
    fn an_answer_is_kept_for_one_build_and_never_for_a_script() {
        let chrome = std::env::temp_dir().join(format!("stophwright-build-{:016x}", random_seed()));
        let file = File::create(&chrome).unwrap();
        let sized = |size| {
            file.set_len(size).unwrap();
            kept(&build(&chrome).unwrap())
        };
        let builds = [0, SMALLEST_BROWSER, SMALLEST_BROWSER + 1].map(sized);
        fs::remove_file(&chrome).unwrap();
        assert_eq!(builds[0], None);
        assert!(builds[1].is_some() && builds[2].is_some());
        assert_ne!(builds[1], builds[2]);
    }

    #[test]
    fn a_kept_answer_that_names_no_version_is_asked_for_again() {
        let kept = std::env::temp_dir().join(format!("stophwright-kept-{:016x}", random_seed()));
        let known = |text: &str| {
            fs::write(&kept, text).unwrap();
            remembered("/bin/false".as_ref(), Some(kept.clone()))
        };
        assert!(known("Chromium 159.0.8154.112\n").is_some());
        assert_eq!(known("Chromium 159.0.81"), None, "cut short");
        assert_eq!(known("\n"), None);
        fs::remove_file(&kept).unwrap();
    }

    #[test]
    fn a_browser_that_did_not_answer_is_asked_again() {
        let chrome = std::env::temp_dir().join(format!("stophwright-late-{:016x}", random_seed()));
        let ready = chrome.with_extension("ready");
        let script = format!(
            "#!/bin/sh\n[ -e {} ] && echo Chromium 1.2.3.4\n",
            ready.display()
        );
        fs::write(&chrome, script).unwrap();
        fs::set_permissions(&chrome, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(of(&chrome), None);
        fs::write(&ready, "").unwrap();
        assert!(of(&chrome).is_some());
        fs::remove_file(&ready).unwrap();
        fs::remove_file(&chrome).unwrap();
    }
}

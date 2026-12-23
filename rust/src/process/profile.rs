//! A browser's profile folder: made fresh for each browser, and removed once it stops.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use rustix::process::Pid;

use super::{POLL, SHUTDOWN_GRACE};
use crate::browser::identity::random_seed;
use crate::poll;

/// What a fresh profile starts with: no warning about leaked passwords, and no spelling dictionary,
/// which Chromium otherwise downloads into every new profile.
const PREFERENCES: &str =
    r#"{"profile":{"password_manager_leak_detection":false},"spellcheck":{"dictionaries":[]}}"#;

/// Only this user can read it, as it will hold cookies and saved logins.
pub(super) fn fresh_profile() -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("stophwright-{:016x}", random_seed()));
    DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

/// The longest path a Unix socket takes, less its closing zero: 104 bytes on macOS, 108 on
/// Linux.
const SOCKET_PATH: usize = if cfg!(target_os = "linux") { 107 } else { 103 };

/// Where Chromium puts its socket under its temporary directory.
const SOCKET: &str = "/org.chromium.Chromium.XXXXXX/SingletonSocket";

/// `TMPDIR` for a browser on `profile`. One that is `throwaway` is its own, so what a killed
/// browser leaves there, such as the folder of a download cut off, goes with it. Any other, or one
/// so deep that Chromium's socket would get too long a path, gets [`user_folder`].
pub(super) fn temporary(profile: &Path, throwaway: bool) -> Option<(&'static str, PathBuf)> {
    let fits = profile.as_os_str().len() + SOCKET.len() <= SOCKET_PATH;
    let own = (throwaway && fits).then(|| profile.to_owned());
    own.or_else(user_folder).map(|folder| ("TMPDIR", folder))
}

/// A temporary folder of this user's own, unless `TMPDIR` names one or it cannot be made.
///
/// The browser keeps its font settings there under a name that is the same for every user, so in
/// a shared folder only the first user's browser starts.
fn user_folder() -> Option<PathBuf> {
    if std::env::var_os("TMPDIR").is_some_and(|set| !set.is_empty()) {
        return None;
    }
    let uid = rustix::process::getuid().as_raw();
    let folder = std::env::temp_dir().join(format!("stophwright-{uid}"));
    DirBuilder::new().mode(0o700).create(&folder).ok();
    let found = fs::symlink_metadata(&folder).ok()?;
    (found.is_dir() && found.uid() == uid).then_some(folder)
}

/// The profile folder, with its preferences set, and whether this launch made it, and so removes
/// it.
pub(super) fn prepared(named: Option<&Path>) -> Result<(PathBuf, bool), String> {
    if let Some(named) = named {
        return Ok((named.to_owned(), false));
    }
    let profile = fresh_profile().map_err(|error| format!("profile: {error}"))?;
    if let Err(error) = seed(&profile) {
        remove_profile(&profile);
        return Err(format!("profile preferences: {error}"));
    }
    Ok((profile, true))
}

fn seed(profile: &Path) -> io::Result<()> {
    let dir = profile.join("Default");
    DirBuilder::new().mode(0o700).create(&dir)?;
    fs::write(dir.join("Preferences"), PREFERENCES)
}

/// Chromium's helper processes can still write to the profile for a moment after the
/// browser process exits, so removal retries until the folder is gone.
pub(crate) fn remove_profile(profile: &Path) {
    poll::until(SHUTDOWN_GRACE, POLL, || {
        fs::remove_dir_all(profile).ok();
        (!profile.exists()).then_some(())
    });
}

/// Removes the folder under the temporary directory that holds a profile's socket, which only a
/// Chromium that exits on its own removes itself. Call once the browser `leader` led is dead.
///
/// The profile's `SingletonLock` link, `<host>-<pid>`, must name that browser, and the folder's
/// cookie must be the profile's, so nothing another browser holds is touched.
pub(super) fn remove_singleton(profile: &Path, leader: Pid) {
    let ours = format!("-{}", leader.as_raw_nonzero());
    let lock = fs::read_link(profile.join("SingletonLock"));
    if !lock.is_ok_and(|lock| lock.to_string_lossy().ends_with(&ours)) {
        return;
    }
    let Ok(socket) = fs::read_link(profile.join("SingletonSocket")) else {
        return;
    };
    let shared = [Some(std::env::temp_dir()), user_folder()];
    let Some(folder) = socket.parent().filter(|folder| {
        let parent = folder.parent().map(Path::to_owned);
        parent.is_some() && shared.contains(&parent)
    }) else {
        return;
    };
    let cookie = |dir: &Path| fs::read_link(dir.join("SingletonCookie")).ok();
    if cookie(profile).is_none() || cookie(profile) != cookie(folder) {
        return;
    }
    fs::remove_file(&socket).ok();
    fs::remove_file(folder.join("SingletonCookie")).ok();
    fs::remove_dir(folder).ok();
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use rustix::process::Pid;
    use serde_json::{Value, json};

    use super::{SOCKET, SOCKET_PATH, fresh_profile, prepared, remove_singleton, temporary};
    use crate::browser::identity::random_seed;

    #[test]
    fn only_the_socket_folder_the_dead_browser_held_is_removed() {
        let profile = fresh_profile().unwrap();
        let folder =
            std::env::temp_dir().join(format!("stophwright-singleton-{:016x}", random_seed()));
        fs::create_dir(&folder).unwrap();
        symlink("host-name-4321", profile.join("SingletonLock")).unwrap();
        symlink(
            folder.join("SingletonSocket"),
            profile.join("SingletonSocket"),
        )
        .unwrap();
        symlink("77", profile.join("SingletonCookie")).unwrap();
        fs::write(folder.join("SingletonSocket"), "").unwrap();
        symlink("78", folder.join("SingletonCookie")).unwrap();
        let (leader, other) = (Pid::from_raw(4321).unwrap(), Pid::from_raw(321).unwrap());
        remove_singleton(&profile, leader);
        assert!(folder.join("SingletonSocket").exists(), "another cookie");
        fs::remove_file(folder.join("SingletonCookie")).unwrap();
        symlink("77", folder.join("SingletonCookie")).unwrap();
        remove_singleton(&profile, other);
        assert!(folder.join("SingletonSocket").exists(), "another browser");
        remove_singleton(&profile, leader);
        assert!(!folder.exists());
        fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn only_a_throwaway_profile_that_chromiums_socket_fits_in_is_its_temporary_folder() {
        let most = SOCKET_PATH - SOCKET.len();
        let deep = |length: usize| std::path::PathBuf::from(format!("/{}", "p".repeat(length - 1)));
        assert_eq!(temporary(&deep(most), true), Some(("TMPDIR", deep(most))));
        let of_the_user = super::user_folder().map(|folder| ("TMPDIR", folder));
        assert_eq!(temporary(&deep(most + 1), true), of_the_user);
        assert_eq!(temporary(&deep(most), false), of_the_user);
    }

    #[test]
    fn a_fresh_profile_is_private_and_shows_no_warning_over_the_page() {
        let (profile, fresh) = prepared(None).unwrap();
        let mode = fs::metadata(&profile).unwrap().permissions().mode();
        let preferences = fs::read(profile.join("Default/Preferences")).unwrap();
        fs::remove_dir_all(&profile).unwrap();
        assert!(fresh);
        assert_eq!(mode & 0o777, 0o700);
        let preferences: Value = serde_json::from_slice(&preferences).unwrap();
        assert_eq!(
            preferences,
            json!({
                "profile": {"password_manager_leak_detection": false},
                "spellcheck": {"dictionaries": []},
            })
        );
    }
}

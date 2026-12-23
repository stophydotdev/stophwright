//! Why Chromium's sandbox could not start, in words that say what to change.

use std::fs;

const FAILURES: [&str; 5] = [
    "Running as root without --no-sandbox is not supported",
    "No usable sandbox!",
    "The SUID sandbox helper binary was found, but is not configured correctly",
    "The SUID sandbox helper binary is missing",
    "Failed to move to new namespace",
];

/// Kernel settings that stop it, each with the value that does.
const SETTINGS: [(&str, &str); 3] = [
    ("kernel/unprivileged_userns_clone", "0"),
    ("user/max_user_namespaces", "0"),
    ("kernel/apparmor_restrict_unprivileged_userns", "1"),
];

pub(super) fn advice(stderr: &str) -> Option<String> {
    if !FAILURES.iter().any(|failure| stderr.contains(failure)) {
        return None;
    }
    if stderr.contains(FAILURES[0]) {
        return Some(
            "Chromium's sandbox does not run as root: run this process as another user".to_owned(),
        );
    }
    let set = SETTINGS.iter().find(|(name, value)| {
        let read = fs::read_to_string(format!("/proc/sys/{name}"));
        read.is_ok_and(|read| read.trim() == *value)
    });
    Some(set.map_or_else(
        || {
            "Chromium's sandbox needs user namespaces, which something here blocks: in Docker, \
             run the container with a seccomp profile that allows them"
                .to_owned()
        },
        |(name, value)| {
            let name = name.replace('/', ".");
            format!("Chromium's sandbox needs user namespaces, which {name} = {value} blocks")
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::advice;

    #[test]
    fn only_a_sandbox_failure_gets_advice_and_root_is_named() {
        let root = "[1:1:ERROR] Running as root without --no-sandbox is not supported. See x";
        assert!(advice(root).unwrap().contains("another user"));
        let blocked = advice("[1:1:FATAL] No usable sandbox! If you are running on").unwrap();
        assert!(blocked.contains("user namespaces"), "{blocked}");
        assert_eq!(advice("cannot open display"), None);
    }
}

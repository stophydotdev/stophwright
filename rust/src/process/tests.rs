use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::endpoint::endpoint_from;
use super::{Options, arguments, start};
use crate::browser::identity::WEBRTC_PROXY_ONLY;
use crate::net::proxy::Upstream;
use crate::testing::proxies::{Origin, PASSWORD, Proxy, USER};
use crate::{Browser, Launch};

#[test]
fn endpoint_needs_a_port_and_a_browser_path() {
    let browser = endpoint_from("9222\n/devtools/browser/abc\n");
    assert_eq!(
        browser.as_deref(),
        Some("ws://127.0.0.1:9222/devtools/browser/abc")
    );
    for text in ["9222\n", "x\n/devtools/browser/abc", "9222\n/json/version"] {
        assert_eq!(endpoint_from(text), None, "{text}");
    }
}

#[test]
fn a_launch_names_its_profile_window_and_proxy_and_keeps_the_login_off_the_command_line() {
    let proxy = Upstream::parse("http://user:pass@127.0.0.1:8080").unwrap();
    let switches = arguments(Path::new("/tmp/profile"), Some(&proxy));
    for expected in [
        "--remote-debugging-port=0",
        "--user-data-dir=/tmp/profile",
        "--headless",
        "--proxy-server=http://127.0.0.1:8080",
    ] {
        assert!(
            switches.iter().any(|switch| switch == expected),
            "missing {expected}"
        );
    }
}

/// Options that start `script` as the browser, in a folder of its own named for `name`.
fn scripted(name: &str, script: &str) -> (std::path::PathBuf, Options) {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("stophwright-{name}-{}", std::process::id()));
    fs::create_dir_all(dir.join("profile")).unwrap();
    let chrome = dir.join("chrome");
    fs::write(&chrome, script).unwrap();
    fs::set_permissions(&chrome, fs::Permissions::from_mode(0o755)).unwrap();
    let options = Options {
        launch: Launch {
            chrome: Some(chrome),
            profile: Some(dir.join("profile")),
            args: vec!["--lang=de".to_owned()],
            ..Launch::default()
        },
        ..Options::default()
    };
    (dir, options)
}

#[test]
fn a_browser_that_exits_early_reports_its_last_stderr_lines() {
    let script = "#!/bin/sh\n[ $1 = --version ] && exit 1\nseq 1 50 >&2\necho 'No usable sandbox!' >&2\nexit 1\n";
    let (dir, options) = scripted("stderr-early", script);
    let error = start(&options, &AtomicBool::new(false)).err().unwrap();
    let exited = "chromium exited before it was ready: exit status: 1\nChromium's sandbox needs";
    assert!(error.starts_with(exited), "{error}");
    assert!(error.contains("\nchromium stderr:\n32\n"), "{error}");
    assert!(error.ends_with("\n50\nNo usable sandbox!"), "{error}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_noisy_browser_neither_blocks_nor_fills_a_file() {
    let script = "#!/bin/sh\n\
        [ $1 = --version ] && exit 1\n\
        for arg; do case $arg in --user-data-dir=*) dir=${arg#*=};; esac; done\n\
        printf '%s\\n' \"$@\" > \"$dir/switches\"\n\
        seq 1 1000 >&2\n\
        printf '9222\\n/devtools/browser/x\\n' > \"$dir/DevToolsActivePort\"\n\
        yes noise | head -c 4000000 >&2\n\
        touch \"$dir/written\"\n\
        exec sleep 60\n";
    let (dir, options) = scripted("stderr-noisy", script);
    let browser = start(&options, &AtomicBool::new(false)).unwrap();
    let written = dir.join("profile/written");
    let wrote = crate::poll::until(std::time::Duration::from_secs(20), super::POLL, || {
        written.exists().then_some(())
    });
    let pid = browser.started().pid;
    let stderr = fs::metadata(format!("/proc/{pid}/fd/2")).unwrap();
    let switches = fs::read_to_string(dir.join("profile/switches")).unwrap();
    let switches: Vec<&str> = switches.lines().collect();
    drop(browser);
    let state = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let running = state
        .rsplit_once(')')
        .is_some_and(|(_, rest)| !rest.trim_start().starts_with('Z'));
    assert!(!running, "the scripted browser was left running");
    assert!(wrote.is_some(), "the browser blocked writing to stderr");
    assert!(
        stderr.len() < 1_000_000,
        "stderr grew to {} bytes",
        stderr.len()
    );
    assert!(switches.contains(&"--lang=de"));
    assert!(
        WEBRTC_PROXY_ONLY
            .iter()
            .all(|given| switches.contains(given))
    );
    assert_eq!(switches.last(), Some(&"--no-startup-window"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_throwaway_browser_leaves_neither_its_profile_nor_its_socket_folder() {
    let stop = AtomicBool::new(false);
    let browser = start(&crate::testing::browser_options(), &stop).unwrap();
    let profile = browser.profile.clone();
    let socket = fs::read_link(profile.join("SingletonSocket")).unwrap();
    let folder = socket.parent().unwrap().to_owned();
    assert!(folder.is_dir());
    drop(browser);
    assert!(!profile.exists(), "{}", profile.display());
    assert!(!folder.exists(), "{}", folder.display());
}

#[test]
fn what_a_throwaway_browser_leaves_in_its_temporary_directory_goes_with_its_profile() {
    use std::os::unix::fs::PermissionsExt;

    let seed = crate::browser::identity::random_seed();
    let dir = std::env::temp_dir().join(format!("stophwright-{seed:016x}"));
    if super::temporary(&dir, true).is_none_or(|(_, own)| own != dir) {
        return;
    }
    fs::create_dir(&dir).unwrap();
    let (fake, said) = (dir.join("chrome"), dir.join("said"));
    let script = format!(
        "#!/bin/sh\nmkdir \"$TMPDIR/cut-off\"; echo \"$TMPDIR\" > {}\nexit 1\n",
        said.display()
    );
    fs::write(&fake, script).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    let mut options = crate::testing::browser_options();
    options.launch.chrome = Some(fake);
    let stop = AtomicBool::new(false);
    assert!(start(&options, &stop).is_err_and(|why| !why.is_empty()));
    let own = fs::read_to_string(&said).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_ne!(Path::new(own.trim()), std::env::temp_dir());
    assert!(!Path::new(own.trim()).exists(), "{own}");
}

#[test]
fn a_program_that_uses_the_library_gets_a_browser_through_a_proxy_with_a_login() {
    let origin = Origin::start();
    for upstream in [Proxy::http(origin.address), Proxy::socks5(origin.address)] {
        let launch = Launch {
            proxy: Some(upstream.url(USER, PASSWORD)),
            ..Launch::default()
        };
        let browser = Browser::launch(&launch).unwrap();
        let mut page = browser.new_page().unwrap();
        page.goto("http://shop.test/").unwrap();
        let html = page.html().unwrap();
        assert!(html.contains("<script>"), "{html}");
        assert!(upstream.targets().iter().any(|to| to == "shop.test:80"));
    }
}

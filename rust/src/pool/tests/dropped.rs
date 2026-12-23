//! A pool dropped while a browser still starts for it on r2d2's thread.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::thread;
use std::time::Duration;

use super::marked_browsers_of_this_process;
use crate::Launch;
use crate::pool::{Pool, Read, Settings};

const SLOW: &str = "--stophwright-pool-test-starts-slowly";

#[test]
fn a_pool_dropped_while_its_browser_starts_leaves_no_browser_behind() {
    let chrome = Launch::default().browser().unwrap();
    let dir = std::env::temp_dir().join(format!("stophwright-slow-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let slow = dir.join("chrome");
    let script = format!(
        "#!/bin/sh\n[ $1 = --version ] && exit 1\nsleep 4\nexec '{}' \"$@\"\n",
        chrome.display()
    );
    fs::write(&slow, script).unwrap();
    fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();
    let pool = Pool::new(Settings {
        launch: Launch {
            chrome: Some(slow),
            args: vec![SLOW.to_owned()],
            ..Launch::default()
        },
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let read = Read {
        url: "http://127.0.0.1:9/".to_owned(),
        deadline: Duration::from_millis(1500),
        ..Read::default()
    };
    let refused = pool.read(&read).unwrap_err();
    assert_eq!(marked_browsers_of_this_process(SLOW).len(), 1, "{refused}");
    drop(pool);
    assert_eq!(marked_browsers_of_this_process(SLOW), Vec::<i32>::new());
    thread::sleep(Duration::from_secs(4));
    assert_eq!(marked_browsers_of_this_process(SLOW), Vec::<i32>::new());
    fs::remove_dir_all(dir).ok();
}

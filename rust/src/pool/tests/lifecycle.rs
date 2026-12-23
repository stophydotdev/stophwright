//! When browsers stop: once retired and done with their last read, and when the pool drops.

use std::thread;
use std::time::{Duration, Instant};

use super::{marked_browsers_of_this_process, pages};
use crate::Launch;
use crate::error::ErrorKind;
use crate::pool::{Pool, Read, Settings};
use crate::testing;

const DROPS: &str = "--stophwright-pool-test-drops-this";

const RETIRES: &str = "--stophwright-pool-test-retires-this";

#[test]
fn a_retired_browser_stops_when_its_last_read_returns_though_idle_slots_remain() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        warm: false,
        launch: Launch {
            args: vec![RETIRES.to_owned()],
            ..Launch::default()
        },
        browsers: 1,
        contexts: 3,
        retire_after: 3,
        reserve: 0,
        ..Settings::default()
    });
    let read = |path: &str| Read {
        url: format!("{site}{path}"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    thread::scope(|scope| {
        let both = [
            scope.spawn(|| pool.read(&read("/slow"))),
            scope.spawn(|| pool.read(&read("/slow"))),
        ];
        for slow in both {
            slow.join().unwrap().unwrap();
        }
    });
    let marked = || marked_browsers_of_this_process(RETIRES).len();
    assert_eq!(marked(), 1);
    pool.read(&read("/")).unwrap();
    let waited = Instant::now();
    while marked() > 0 && waited.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(marked(), 0, "the retired browser outlived its last read");
}

#[test]
fn a_browser_serves_at_least_one_read_before_it_retires() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        warm: false,
        browsers: 1,
        retire_after: 0,
        reserve: 0,
        ..Settings::default()
    });
    let read = Read {
        url: format!("{site}/"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    pool.read(&read).unwrap();
}

#[test]
fn a_dropped_pool_leaves_no_browser_behind() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        warm: false,
        launch: Launch {
            args: vec![DROPS.to_owned()],
            ..Launch::default()
        },
        browsers: 1,
        retire_after: 1,
        reserve: 0,
        ..Settings::default()
    });
    let read = Read {
        url: format!("{site}/"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    pool.read(&read).unwrap();
    pool.read(&read).unwrap();
    drop(pool);
    assert_eq!(marked_browsers_of_this_process(DROPS), Vec::<i32>::new());
}

#[test]
fn a_pool_refuses_one_profile_or_one_proxy_for_all_its_reads() {
    for launch in [
        Launch {
            profile: Some("/tmp/stophwright-one-profile".into()),
            ..Launch::default()
        },
        Launch {
            proxy: Some("http://127.0.0.1:9".to_owned()),
            ..Launch::default()
        },
    ] {
        let pool = Pool::new(Settings {
            launch,
            warm: false,
            ..Settings::default()
        });
        let refused = pool.read(&Read {
            url: "about:blank".to_owned(),
            ..Read::default()
        });
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::Usage);
        assert_eq!(pool.status().started, 0);
    }
}

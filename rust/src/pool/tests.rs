use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, getpid, kill_process};

use super::{Pool, Read, Settings};
use crate::Launch;
use crate::testing;

#[cfg(target_os = "linux")]
mod capped;
mod crashing;
mod dropped;
mod explained;
mod filtered;
mod guarded;
mod hung;
mod isolated;
mod lifecycle;
mod spared;
mod suspend;

fn pages(path: &str, _: u16) -> String {
    if path == "/slow" {
        thread::sleep(Duration::from_secs(4));
    }
    if path == "/hangs" {
        return "<title>Wait</title><script>fetch('/slow')</script>".to_owned();
    }
    "<title>Shop</title><script>document.cookie = 'sid=1'</script>".to_owned()
}

/// A switch Chromium ignores, which marks the browsers one test may kill, as tests share
/// this process with browsers of their own.
const MARK: &str = "--stophwright-pool-test-kills-this";

fn marked_browsers_of_this_process(mark: &str) -> Vec<i32> {
    let me = getpid().as_raw_nonzero().get();
    let marked = |one: &testing::Process| one.parent == me && one.command.contains(mark);
    let found = testing::processes().into_iter().filter(marked);
    found.map(|one| one.pid).collect()
}

#[test]
fn a_browser_retires_after_its_reads_and_one_killed_mid_read_is_replaced() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        warm: false,
        launch: Launch {
            args: vec![MARK.to_owned()],
            ..Launch::default()
        },
        browsers: 1,
        retire_after: 2,
        reserve: 0,
        ..Settings::default()
    });
    let read = |path: &str| Read {
        url: format!("{site}{path}"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    for _ in 0..3 {
        let asked = Read {
            state: true,
            ..read("/")
        };
        let outcome = pool.read(&asked).unwrap();
        assert!(outcome.page.html.contains("<title>Shop</title>"));
        assert_eq!(outcome.state.unwrap().cookies[0].name, "sid");
    }
    assert_eq!(pool.status().started, 2);

    thread::scope(|scope| {
        let slow = scope.spawn(|| pool.read(&read("/slow")));
        thread::sleep(Duration::from_secs(1));
        for pid in marked_browsers_of_this_process(MARK) {
            kill_process(Pid::from_raw(pid).unwrap(), Signal::KILL).ok();
        }
        slow.join().unwrap().unwrap_err();
    });
    pool.read(&read("/")).unwrap();
    assert_eq!((pool.status().started, pool.status().reading), (3, 0));
}

#[test]
fn one_browser_runs_many_reads_at_once() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let read = |path: &str| Read {
        url: format!("{site}{path}"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    let shared = Pool::new(Settings {
        warm: false,
        browsers: 1,
        contexts: 3,
        reserve: 0,
        ..Settings::default()
    });
    thread::scope(|scope| {
        let slow: Vec<_> = (0..3)
            .map(|_| scope.spawn(|| shared.read(&read("/slow"))))
            .collect();
        thread::sleep(Duration::from_secs(2));
        assert_eq!(shared.status().reading, 3);
        for running in slow {
            let outcome = running.join().unwrap();
            assert!(outcome.is_ok(), "{:?}", outcome.err());
        }
    });
    assert_eq!((shared.status().started, shared.status().open), (1, 1));
}

#[cfg(target_os = "linux")]
#[test]
fn a_browser_that_grew_too_big_retires() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let read = Read {
        url: format!("{site}/"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    let small = Pool::new(Settings {
        warm: false,
        retire_above: Some(1),
        reserve: 0,
        ..Settings::default()
    });
    for _ in 0..2 {
        small.read(&read).unwrap();
    }
    let every = Duration::from_millis(10);
    let stopped = crate::poll::until(Duration::from_secs(5), every, || {
        (small.status().open == 0).then_some(())
    });
    assert_eq!((small.status().started, stopped), (2, Some(())));
}

const CRASH: &str = "--stophwright-pool-test-crashes-this";

#[test]
fn a_crashed_renderer_fails_its_read_at_once_and_keeps_the_browser() {
    let site = format!("http://127.0.0.1:{}", testing::serve(pages));
    let pool = Pool::new(Settings {
        warm: false,
        launch: Launch {
            args: vec![CRASH.to_owned()],
            ..Launch::default()
        },
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let read = |path: &str| Read {
        url: format!("{site}{path}"),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    pool.read(&read("/")).unwrap();
    let browser = marked_browsers_of_this_process(CRASH)[0];
    let started = Instant::now();
    let failed = thread::scope(|scope| {
        let slow = scope.spawn(|| pool.read(&read("/hangs")));
        thread::sleep(Duration::from_millis(1500));
        testing::kill_renderers(browser);
        slow.join().unwrap()
    });
    let failure = failed.err().unwrap();
    assert_eq!(failure.code, crate::error::ErrorKind::Crashed, "{failure}");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    pool.read(&read("/")).unwrap();
    assert_eq!(pool.status().started, 1);
}

#[test]
fn a_browser_that_cannot_start_fails_the_read_fast_with_launch() {
    let pool = Pool::new(Settings {
        warm: false,
        launch: Launch {
            chrome: Some("/bin/false".into()),
            block: Vec::new(),
            ..Launch::default()
        },
        reserve: 0,
        ..Settings::default()
    });
    let started = Instant::now();
    let read = Read {
        url: "http://127.0.0.1:9/".to_owned(),
        deadline: Duration::from_secs(20),
        ..Read::default()
    };
    let failure = pool.read(&read).err().unwrap();
    assert_eq!(failure.code, crate::error::ErrorKind::Launch, "{failure}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_deadline_too_far_off_to_name_fails_as_usage_instead_of_panicking() {
    let pool = Pool::new(Settings {
        warm: false,
        ..Settings::default()
    });
    let read = Read {
        url: "http://127.0.0.1:9/".to_owned(),
        deadline: Duration::MAX,
        ..Read::default()
    };
    let failure = pool.read(&read).err().unwrap();
    assert_eq!(failure.code, crate::error::ErrorKind::Usage, "{failure}");
}

#[test]
fn a_warm_pool_launches_its_browser_before_the_first_read() {
    let pool = Pool::new(Settings {
        browsers: 1,
        reserve: 0,
        ..Settings::default()
    });
    let started = Instant::now();
    while pool.status().open == 0 && started.elapsed() < Duration::from_secs(20) {
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!((pool.status().started, pool.status().reading), (1, 0));
}

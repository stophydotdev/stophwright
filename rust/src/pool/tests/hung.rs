//! A pool of one browser whose browser hangs between reads.

use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

use super::marked_browsers_of_this_process;
use crate::Launch;
use crate::pool::{Pool, Read, Settings};
use crate::testing;

const HUNG: &str = "--stophwright-pool-test-hangs-this";

#[test]
fn a_one_browser_pool_replaces_a_hung_browser_well_inside_the_next_reads_deadline() {
    let page = format!(
        "http://127.0.0.1:{}/",
        testing::serve(|_, _| "<title>Up</title>".to_owned())
    );
    let pool = Pool::new(Settings {
        launch: Launch {
            args: vec![HUNG.to_owned()],
            ..Launch::default()
        },
        browsers: 1,
        contexts: 1,
        reserve: 0,
        warm: false,
        ..Settings::default()
    });
    let read = Read {
        url: page,
        deadline: Duration::from_secs(10),
        ..Read::default()
    };
    pool.read(&read).unwrap();
    let hung = marked_browsers_of_this_process(HUNG);
    assert_eq!(hung.len(), 1);
    let group = Pid::from_raw(hung[0]).unwrap();
    kill_process_group(group, Signal::STOP).unwrap();
    let started = Instant::now();
    let next = pool.read(&read);
    let took = started.elapsed();
    kill_process_group(group, Signal::KILL).ok();
    assert!(next.is_ok(), "{:?}", next.err());
    assert!(took < read.deadline / 2, "{took:?}");
    assert_eq!(pool.status().started, 2);
}

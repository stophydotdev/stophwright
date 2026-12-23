//! Stopping retired browsers on a few threads of their own: stopping one waits for its
//! processes to exit and removes its profile, seconds a read must not spend holding its slot,
//! and one slow browser must not hold up the others.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread;

use super::fleet::Fleet;
use crate::process;

/// The most browsers waiting to be stopped before pools hold back new launches, so hung
/// browsers cannot pile up behind a slow one while new ones take their memory.
pub(super) const QUEUE: usize = 4;

const REAPERS: usize = 4;

/// Browsers handed to [`reap`] and not stopped yet, across pools.
static BACKLOG: AtomicUsize = AtomicUsize::new(0);

type Retired = (process::Browser, Arc<Fleet>);

static REAPER: LazyLock<Option<Sender<Retired>>> = LazyLock::new(|| {
    let (send, receive) = mpsc::channel::<Retired>();
    let receive = Arc::new(Mutex::new(receive));
    let started = (0..REAPERS).filter(|_| {
        let shared = Arc::clone(&receive);
        let reaping = thread::Builder::new().name("stophwright-reaper".to_owned());
        reaping.spawn(move || reap_from(&shared)).is_ok()
    });
    (started.count() > 0).then_some(send)
});

fn reap_from(queue: &Mutex<Receiver<Retired>>) {
    loop {
        let next = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok((browser, fleet)) = next else {
            return;
        };
        stopped(browser, &fleet);
    }
}

/// Stops `browser` on a reaper's thread, or here when none could start.
pub(crate) fn reap(browser: process::Browser, fleet: Arc<Fleet>) {
    BACKLOG.fetch_add(1, Ordering::SeqCst);
    let unsent = match REAPER.as_ref() {
        Some(reaper) => reaper.send((browser, fleet)).err().map(|unsent| unsent.0),
        None => Some((browser, fleet)),
    };
    if let Some((unsent, counting)) = unsent {
        stopped(unsent, &counting);
    }
}

pub(super) fn backlog() -> usize {
    BACKLOG.load(Ordering::SeqCst)
}

fn stopped(browser: process::Browser, fleet: &Fleet) {
    let leader = browser.started();
    drop(browser);
    BACKLOG.fetch_sub(1, Ordering::SeqCst);
    fleet.stopped(leader);
}

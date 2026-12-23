//! Getting a read onto a pooled browser: admission, a slot on a browser, a connection that
//! spends the read's deadline, and retiring a browser the read lost.

#[cfg(test)]
mod tests;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::PageOptions;
use super::manager::{Lease, Manager, Pooled, Running};
use super::probe;
use super::spare::{Order, Spare};
use super::{Browsers, Pool};
use crate::browser::context::{DISPOSE_TIMEOUT, Made};
use crate::browser::{Browser, BrowserContext, Caps};
use crate::cdp::Connection;
use crate::error::deadline_after;
use crate::error::{Error, ErrorKind, Result};
use crate::net::proxy::Local;
use crate::pool::Read;

/// How long a browser may take to answer before a read uses a slot on it. A machine that was
/// suspended and resumed may hold a browser whose connection did not come back: it is replaced at
/// once rather than failing the read.
const CHECKOUT_PROBE: Duration = Duration::from_millis(500);

/// How long after its launch a browser that served no read yet may take to answer instead: on
/// a busy machine it still starts up once DevTools listens, and replacing it would only add
/// the load of another start.
const STARTING: Duration = Duration::from_secs(5);

/// A connection to the browser at `ws_url`, for messages of at most `most` bytes, or `None` when it
/// does not answer within `probe`. Fails with `timeout` when `until` came first, so a browser is
/// only blamed, and replaced, when it had the whole probe to answer.
fn answers_in_time(
    ws_url: &str,
    most: usize,
    (probe, until): (Duration, Instant),
) -> Result<Option<Connection>> {
    let asked = Instant::now();
    let limit = until.saturating_duration_since(asked).min(probe);
    if limit.is_zero() {
        return Err(late());
    }
    let by = asked + limit;
    let answering = probe::answering(Connection::open_capped(ws_url, by, most), by);
    if answering.is_none() && limit < probe {
        return Err(late());
    }
    Ok(answering)
}

type Lent = (Lease, Browser, Option<Made>);

fn spare(running: &Running, options: &PageOptions, until: Instant) -> Option<(Connection, Made)> {
    let Spare { made, connection } = running.spares.take(options, until)?;
    let mut connection = connection.here();
    let left = until.saturating_duration_since(Instant::now());
    let answers = made.answers(&mut connection, left.min(CHECKOUT_PROBE));
    answers.then_some((connection, made))
}

/// `None` when another slot must be tried: the browser retires or did not answer.
fn usable(
    pooled: &Pooled,
    (caps, options): (Caps, &PageOptions),
    until: Instant,
) -> Result<Option<Lent>> {
    let Some(lease) = Lease::try_new(&pooled.browser) else {
        return Ok(None);
    };
    let running = &pooled.browser;
    let (connection, made) = if let Some((connection, made)) = spare(running, options, until) {
        (connection, Some(made))
    } else {
        let probe = if running.served.load(Ordering::SeqCst) == 0 {
            STARTING
                .saturating_sub(running.launched.elapsed())
                .max(CHECKOUT_PROBE)
        } else {
            CHECKOUT_PROBE
        };
        match answers_in_time(&running.ws_url, caps.message, (probe, until))? {
            Some(connection) => (connection, None),
            None => return Ok(None),
        }
    };
    let browser = Browser::over(
        connection,
        &running.ws_url,
        running.group,
        (caps, running.stock.clone()),
    );
    Ok(Some((lease, browser, made)))
}

fn late() -> Error {
    Error::new(
        ErrorKind::Timeout,
        "waiting for a browser to answer: the deadline passed first",
    )
}

/// How long a read waits on r2d2 for a browser before it looks for a failed launch.
const LEND_STEP: Duration = Duration::from_secs(1);

impl Pool {
    /// Runs `work` in a fresh context made from `options`, its calls spending `read`'s deadline. A
    /// `wake` on a full machine fails with `busy` within a second rather than waiting for admission.
    ///
    /// A browser lost on the way retires. `work` closes the context without waiting for the
    /// browser, and returns the relay to keep until the context went.
    pub(super) fn on_browser<T>(
        &self,
        read: &Read,
        (wake, options): (bool, &PageOptions),
        work: impl FnOnce(BrowserContext<'_>, Instant) -> (Result<T>, Option<Local>),
    ) -> Result<T> {
        let until = deadline_after(read.deadline)?;
        let _admitted = if wake {
            self.room.enter_or_busy(until)?
        } else {
            self.room.enter(until)?
        };
        let browsers = self.browsers()?;
        let asked = (self.settings.caps, options);
        let (mut pooled, (lease, browser, made)) = Self::leased(&browsers, asked, until)?;
        pooled.browser.served.fetch_add(1, Ordering::SeqCst);
        let began = Instant::now();
        let mut connection = browser.connection.clone();
        connection.spend(until);
        connection.doing("making the page's context");
        self.refill(&pooled.browser);
        let (done, relay) = match made {
            Some(made) => work(made.on(&browser), until),
            None => match options.open(&browser, until) {
                Ok(context) => work(context, until),
                Err(failure) => (Err(failure), None),
            },
        };
        drop(browser);
        let done = done.map_err(|failure| pooled.browser.killed.explain(failure, began));
        let failed = done.as_ref().err().map(|failure| failure.code);
        if failed == Some(ErrorKind::Timeout) {
            probe::judge_later(pooled, lease);
        } else {
            pooled.lost = failed == Some(ErrorKind::Connection);
            finish_later((pooled, lease), connection, relay);
        }
        done
    }

    fn refill(&self, running: &Running) {
        if self.settings.spare && self.room.reading() < self.room.capacity() {
            running.spares.refill(Order {
                ws_url: running.ws_url.clone(),
                group: running.group,
                caps: self.settings.caps,
                stock: running.stock.clone(),
                needs: self.settings.reserve.saturating_add(self.settings.per_read),
            });
        }
    }

    /// A slot on a browser that answers, leased to this read.
    ///
    /// The lease comes first, so a browser cannot retire and stop between the probe and the read. A
    /// slot whose browser retired, or did not answer, goes back to r2d2 as lost before the next is
    /// asked for: held, it would fill a pool of one slot, and the read would wait out its deadline
    /// for a slot only it holds.
    fn leased(
        browsers: &Browsers,
        asked: (Caps, &PageOptions),
        until: Instant,
    ) -> Result<(r2d2::PooledConnection<Manager>, Lent)> {
        loop {
            let mut pooled = lend(browsers, until)?;
            match usable(&pooled, asked, until)? {
                Some(lent) => return Ok((pooled, lent)),
                None => pooled.lost = true,
            }
        }
    }
}

/// A slot on one of the browsers. Fails with `launch` as soon as one of them failed to
/// start during the wait: r2d2 keeps retrying with its own backoff, and a read that waits on it
/// would only report a timeout.
fn lend((browsers, failed): &Browsers, until: Instant) -> Result<r2d2::PooledConnection<Manager>> {
    let asked = Instant::now();
    let step = || {
        until
            .saturating_duration_since(Instant::now())
            .min(LEND_STEP)
    };
    loop {
        match browsers.get_timeout(step()) {
            Ok(pooled) => return Ok(pooled),
            Err(_) => give_up(failed, (asked, until))?,
        }
    }
}

fn give_up(
    failed: &Mutex<Option<(Instant, String)>>,
    (asked, until): (Instant, Instant),
) -> Result<()> {
    let failed = failed.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, why)) = failed.as_ref().filter(|(at, _)| *at >= asked) {
        return Err(Error::new(ErrorKind::Launch, why.clone()));
    }
    if until.saturating_duration_since(Instant::now()).is_zero() {
        let message = "waiting for a free browser: the deadline passed first";
        return Err(Error::new(ErrorKind::Timeout, message));
    }
    Ok(())
}

const CLOSER_WORKERS: usize = 4;

type CloseJob = Box<dyn FnOnce() + Send>;

fn run_closer(rx: &Arc<Mutex<mpsc::Receiver<CloseJob>>>) {
    loop {
        let next = rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = next else {
            return;
        };
        job();
    }
}

static CLOSERS: LazyLock<Sender<CloseJob>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel::<CloseJob>();
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..CLOSER_WORKERS {
        let rx = Arc::clone(&rx);
        let builder = thread::Builder::new().name("stophwright-close".to_owned());
        builder.spawn(move || run_closer(&rx)).ok();
    }
    tx
});

/// Holds the read's slot, lease and `relay` on a shared closer worker until the browser says the
/// read's context is gone: the caller has its page already, and the next read gets a place only
/// when one is really free.
///
/// Lets go at once when nothing is closing: the connection then closes, and the context goes with
/// it.
fn finish_later(
    held: (r2d2::PooledConnection<Manager>, Lease),
    connection: Connection,
    relay: Option<Local>,
) {
    if !connection.is_closing() {
        return;
    }
    let Some(moved) = connection.into_moved() else {
        return;
    };
    let finish = Box::new(move || {
        moved.here().closed(DISPOSE_TIMEOUT);
        drop(relay);
        drop(held);
    });
    CLOSERS.send(finish).ok();
}

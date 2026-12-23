//! What the pool keeps: browsers that each run many contexts at once, and r2d2's slots on them. A
//! slot is one context's place on a browser.
//!
//! A browser takes new slots until it is full or retiring, and stops once its last slot drops, or
//! once it retires and its last read returned: r2d2 may hold idle slots on a retired browser for
//! long, and its process must not live on beside the browser that replaces it.

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use super::fleet::Fleet;
use super::spare::Spares;
use super::{memory, reaper};
use crate::browser::stock::Stock;
use crate::capped::{Capped, Killed};
use crate::error::{Error, ErrorKind};
use crate::process::{self, Options};

/// How long a browser's measured memory is trusted before it is read again.
const MEMORY_FOR: Duration = Duration::from_secs(2);

/// Tracks running browsers that can still accept slots, plus slots promised by in-flight
/// launches so bursts needing multiple browsers launch them in parallel while smaller bursts
/// coalesce onto one browser.
#[derive(Default)]
pub(crate) struct Taking {
    browsers: Vec<Weak<Running>>,
    in_flight_slots: u32,
    waiters: u32,
}

pub(crate) struct Manager {
    pub(crate) options: Options,
    pub(crate) contexts: u32,
    pub(crate) retire_after: u64,
    pub(crate) retire_above: u64,
    pub(crate) started: Arc<AtomicU64>,
    pub(crate) running: Arc<AtomicU32>,
    /// The browsers that may still take new slots, plus pending launch capacity.
    pub(crate) taking: Mutex<Taking>,
    /// Notified whenever an in-flight browser launch finishes or fails.
    pub(crate) launched: Condvar,
    pub(crate) failed: Arc<Mutex<Option<(Instant, String)>>>,
    pub(crate) fleet: Arc<Fleet>,
}

pub(crate) struct Running {
    /// Taken when it stops, for [`reaper::reap`], with the watch on its renderers, which
    /// stops first: the group's number may name another browser once it is reaped.
    process: Mutex<Option<(process::Browser, Capped)>>,
    pub(super) killed: Killed,
    pub(crate) ws_url: String,
    pub(crate) stock: Stock,
    pub(crate) group: i32,
    cgroup: Option<PathBuf>,
    slots: AtomicU32,
    pub(crate) launched: Instant,
    pub(crate) served: AtomicU64,
    retiring: AtomicBool,
    /// Its slots lent to a read now, as [`Lease`]s; idle slots in r2d2 are not. Retiring and
    /// leasing both hold this lock, so a browser that retires with no lease stops, and one
    /// that stopped lends no more.
    leases: Mutex<u32>,
    /// Its PSS in bytes, and when that was read.
    memory: Mutex<Option<(Instant, u64)>>,
    open: Arc<AtomicU32>,
    fleet: Arc<Fleet>,
    /// Set once a read lost it: it stops without the grace to exit on its own.
    hung: AtomicBool,
    pub(super) spares: Arc<Spares>,
}

/// One context's place on a browser, lent to one read at a time.
pub(crate) struct Pooled {
    pub(crate) browser: Arc<Running>,
    /// Set when a read lost the browser's connection, so the browser retires even if its
    /// process lives.
    pub(crate) lost: bool,
}

impl Running {
    fn alive(&self) -> bool {
        let mut process = self.process.lock().unwrap_or_else(PoisonError::into_inner);
        process
            .as_mut()
            .is_some_and(|(browser, _)| browser.running())
    }

    /// Stops the browser now, though idle slots on it remain.
    fn stop(&self) {
        let process = self
            .process
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.end(process);
    }

    /// Hands the browser to the reaper, once.
    fn end(&self, process: Option<(process::Browser, Capped)>) {
        let Some((mut browser, capped)) = process else {
            return;
        };
        self.spares.close();
        drop(capped);
        self.open.fetch_sub(1, Ordering::SeqCst);
        if self.hung.load(Ordering::SeqCst) {
            browser.hung();
        }
        reaper::reap(browser, Arc::clone(&self.fleet));
    }

    /// Takes no new reads, and stops now if no read holds a slot on it.
    pub(super) fn retire(&self) {
        let leases = self.leases.lock().unwrap_or_else(PoisonError::into_inner);
        self.retiring.store(true, Ordering::SeqCst);
        if *leases == 0 {
            self.stop();
        }
    }

    /// Read at most every [`MEMORY_FOR`], without the lock held, so a slow read of `/proc` holds up
    /// no other.
    fn memory(&self) -> u64 {
        let kept = *self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((read, bytes)) = kept
            && read.elapsed() < MEMORY_FOR
        {
            return bytes;
        }
        let bytes = memory::group_pss(self.group, self.cgroup.as_deref());
        *self.memory.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), bytes));
        bytes
    }

    fn takes(&self, contexts: u32) -> bool {
        !self.retiring.load(Ordering::SeqCst) && self.slots.load(Ordering::SeqCst) < contexts
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let process = self
            .process
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.end(process);
    }
}

pub(crate) struct Lease(Arc<Running>);

impl Lease {
    /// A lease on `browser`, unless it retires: the read then takes another slot.
    pub(crate) fn try_new(browser: &Arc<Running>) -> Option<Self> {
        let mut leases = browser
            .leases
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if browser.retiring.load(Ordering::SeqCst) {
            return None;
        }
        *leases += 1;
        Some(Self(Arc::clone(browser)))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let browser = &self.0;
        let mut leases = browser
            .leases
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *leases = leases.saturating_sub(1);
        if *leases == 0 && browser.retiring.load(Ordering::SeqCst) {
            browser.stop();
        }
    }
}

impl Drop for Pooled {
    fn drop(&mut self) {
        self.browser.slots.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Manager {
    /// Takes the fullest browser that still has room, so contexts pack into few browsers.
    fn place(&self, taking: &mut Vec<Weak<Running>>) -> Option<Pooled> {
        taking.retain(|browser| {
            browser
                .upgrade()
                .is_some_and(|browser| !browser.retiring.load(Ordering::SeqCst))
        });
        let room = taking
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|browser| browser.takes(self.contexts))
            .max_by_key(|browser| browser.slots.load(Ordering::SeqCst))?;
        room.slots.fetch_add(1, Ordering::SeqCst);
        Some(Pooled {
            browser: room,
            lost: false,
        })
    }

    fn start(&self) -> Result<Pooled, Error> {
        let started = self.fleet.launch(&self.options);
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        *failed = started
            .as_ref()
            .err()
            .map(|why| (Instant::now(), why.clone()));
        drop(failed);
        let process = started.map_err(|message| Error::new(ErrorKind::Launch, message))?;
        self.started.fetch_add(1, Ordering::SeqCst);
        self.running.fetch_add(1, Ordering::SeqCst);
        let group = process.pid().as_raw_nonzero().get();
        let cgroup = process.cgroup_path();
        let killed = Killed::default();
        let browser = Arc::new(Running {
            ws_url: process.ws_url.clone(),
            stock: process.stock.clone(),
            group,
            cgroup: cgroup.clone(),
            process: Mutex::new(Some((
                process,
                Capped::start(group, cgroup, self.options.launch.memory, &killed),
            ))),
            killed,
            slots: AtomicU32::new(1),
            launched: Instant::now(),
            served: AtomicU64::new(0),
            retiring: AtomicBool::new(false),
            leases: Mutex::new(0),
            memory: Mutex::new(None),
            open: Arc::clone(&self.running),
            fleet: Arc::clone(&self.fleet),
            hung: AtomicBool::new(false),
            spares: Arc::default(),
        });
        let mut taking = self.taking.lock().unwrap_or_else(PoisonError::into_inner);
        taking.browsers.push(Arc::downgrade(&browser));
        Ok(Pooled {
            browser,
            lost: false,
        })
    }

    /// Whether the slot's browser takes no more contexts. Once spent it stays spent.
    ///
    /// A browser serves one read before its memory counts, as r2d2 checks a new slot too and a
    /// fresh browser over the limit would start one browser after another.
    fn spent(&self, pooled: &Pooled) -> bool {
        let browser = &pooled.browser;
        let served = browser.served.load(Ordering::SeqCst);
        let spent = pooled.lost
            || browser.retiring.load(Ordering::SeqCst)
            || served >= self.retire_after
            || (served > 0 && browser.memory() > self.retire_above)
            || !browser.alive();
        if pooled.lost {
            browser.hung.store(true, Ordering::SeqCst);
        }
        if spent {
            browser.retire();
        }
        spent
    }
    fn try_claim(&self, state: &mut Taking, promised: u32) -> Claim {
        if let Some(pooled) = self.place(&mut state.browsers) {
            return Claim::Placed(pooled);
        }
        if state.waiters >= state.in_flight_slots {
            state.in_flight_slots = state.in_flight_slots.saturating_add(promised);
            return Claim::Launch;
        }
        state.waiters += 1;
        Claim::Wait
    }

    fn wait_once<'a>(
        &self,
        taking: std::sync::MutexGuard<'a, Taking>,
    ) -> std::sync::MutexGuard<'a, Taking> {
        let mut taking = self
            .launched
            .wait(taking)
            .unwrap_or_else(PoisonError::into_inner);
        taking.waiters = taking.waiters.saturating_sub(1);
        taking
    }

    fn claim_or_wait(&self, promised: u32) -> Option<Pooled> {
        let mut taking = self.taking.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match self.try_claim(&mut taking, promised) {
                Claim::Placed(pooled) => return Some(pooled),
                Claim::Launch => return None,
                Claim::Wait => taking = self.wait_once(taking),
            }
        }
    }
}

enum Claim {
    Placed(Pooled),
    Launch,
    Wait,
}

impl r2d2::ManageConnection for Manager {
    type Connection = Pooled;
    type Error = Error;

    fn connect(&self) -> Result<Pooled, Error> {
        let promised = self.contexts.saturating_sub(1);
        if let Some(pooled) = self.claim_or_wait(promised) {
            return Ok(pooled);
        }
        let started = self.start();
        let mut taking = self.taking.lock().unwrap_or_else(PoisonError::into_inner);
        taking.in_flight_slots = taking.in_flight_slots.saturating_sub(promised);
        self.launched.notify_all();
        started
    }

    fn is_valid(&self, conn: &mut Pooled) -> Result<(), Error> {
        if self.spent(conn) {
            return Err(Error::new(
                ErrorKind::Connection,
                "the pooled browser is spent",
            ));
        }
        Ok(())
    }

    fn has_broken(&self, conn: &mut Pooled) -> bool {
        self.spent(conn)
    }
}

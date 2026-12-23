//! Admission: a read starts only once the machine has a CPU slot and the memory for it.

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::memory::available;
use crate::error::{Error, ErrorKind, Result};

/// How often a waiting read looks at free memory again.
const RECHECK: Duration = Duration::from_millis(100);

/// The longest a waking session waits for room before it answers `busy`.
const BUSY_WAIT: Duration = Duration::from_secs(1);

/// How long a new read is counted at `per_read` before free memory is trusted to show it.
const WARM_UP: Duration = Duration::from_secs(5);

/// How many reads and session commands may run at once on this machine: a few per core, as a page
/// renders on the CPU, and only while memory is free beyond a reserve.
///
/// A pool has one; sessions on the same machine share it with
/// [`Session::admitted_by`](crate::Session).
pub struct Admission {
    slots: u64,
    /// What one read is counted to need until its browser shows it.
    per_read: u64,
    /// What stays free for the rest of the machine.
    reserve: u64,
    reads: Mutex<Reads>,
    /// Signals that a read started, finished or gave up.
    changed: Condvar,
}

#[derive(Default)]
struct Reads {
    reading: u64,
    warming: Vec<Instant>,
    /// The tickets of the reads that wait, in the order they came.
    waiting: VecDeque<u64>,
    next_ticket: u64,
}

impl Reads {
    fn queue(&mut self) -> u64 {
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.waiting.push_back(ticket);
        ticket
    }
}

/// A place for one read, given back when it drops.
pub struct Admitted<'admission> {
    admission: &'admission Admission,
    /// Names its reservation among the warming reads.
    started: Instant,
}

impl Admission {
    /// Admission for `per_core` reads on each core this process may use, each counted to need
    /// `per_read` bytes while it starts, with `reserve` bytes kept free.
    #[must_use]
    pub fn new(per_core: u32, per_read: u64, reserve: u64) -> Self {
        Self::with_slots(u64::from(per_core.max(1)) * cores(), per_read, reserve)
    }

    pub(crate) fn with_slots(slots: u64, per_read: u64, reserve: u64) -> Self {
        Self {
            slots: slots.max(1),
            per_read,
            reserve,
            reads: Mutex::new(Reads::default()),
            changed: Condvar::new(),
        }
    }

    /// Waits for a CPU slot and memory until `until`. With no read running one always goes, so a
    /// pool on a full machine still makes progress.
    pub(crate) fn enter(&self, until: Instant) -> Result<Admitted<'_>> {
        self.enter_as(until, false)
    }

    /// [`Admission::enter`] for a session that wakes, failing with `busy` within [`BUSY_WAIT`], for
    /// a service to try another machine.
    ///
    /// Its context stays once it woke, so it waits for memory even when nothing else runs, lest a
    /// burst of wakes fill the machine until the kernel kills a browser.
    pub(crate) fn enter_or_busy(&self, until: Instant) -> Result<Admitted<'_>> {
        let soon = until.min(Instant::now() + BUSY_WAIT);
        self.enter_as(soon, true).map_err(busy)
    }

    /// Admits reads in the order they came, or some would wait forever under a steady load.
    fn enter_as(&self, until: Instant, lasting: bool) -> Result<Admitted<'_>> {
        let ticket = self.lock().queue();
        let entered = self.enter_in_turn(ticket, until, lasting);
        self.lock().waiting.retain(|waiting| *waiting != ticket);
        self.changed.notify_all();
        entered
    }

    /// Checks the deadline under the lock around every attempt, so a slot that frees just after
    /// `until` admits no late read. Free memory is read without the lock held.
    fn enter_in_turn(&self, ticket: u64, until: Instant, lasting: bool) -> Result<Admitted<'_>> {
        let in_time = |reads: &Reads| {
            let on_time = (Instant::now() < until).then_some(());
            on_time.ok_or_else(|| late(reads.reading >= self.slots))
        };
        let mut reads = self.lock();
        while reads.waiting.front() != Some(&ticket) {
            in_time(&reads)?;
            reads = self.wait(reads, until);
        }
        let started = loop {
            in_time(&reads)?;
            let (next, free) = self.sample_memory(reads, lasting, until)?;
            reads = next;
            match self.admit(&mut reads, lasting, free) {
                Some(started) => break started,
                None => reads = self.wait(reads, until),
            }
        };
        Ok(Admitted {
            admission: self,
            started,
        })
    }

    fn sample_memory<'guard>(
        &'guard self,
        reads: MutexGuard<'guard, Reads>,
        lasting: bool,
        until: Instant,
    ) -> Result<(MutexGuard<'guard, Reads>, Option<u64>)> {
        if (reads.reading == 0 && !lasting) || reads.reading >= self.slots {
            return Ok((reads, None));
        }
        drop(reads);
        let measured = available();
        let fresh = self.lock();
        if Instant::now() >= until {
            return Err(late(fresh.reading >= self.slots));
        }
        Ok((fresh, measured))
    }

    /// Waits for a read to start or finish, or to look at free memory again.
    fn wait<'guard>(
        &self,
        reads: MutexGuard<'guard, Reads>,
        until: Instant,
    ) -> MutexGuard<'guard, Reads> {
        let left = until.saturating_duration_since(Instant::now());
        let waited = self.changed.wait_timeout(reads, left.min(RECHECK));
        waited.unwrap_or_else(PoisonError::into_inner).0
    }

    fn lock(&self) -> MutexGuard<'_, Reads> {
        self.reads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Admits a read if there is room with `free` bytes of memory, and returns when.
    fn admit(&self, reads: &mut Reads, lasting: bool, free: Option<u64>) -> Option<Instant> {
        if reads.reading >= self.slots {
            return None;
        }
        reads.warming.retain(|started| started.elapsed() < WARM_UP);
        let warming = u64::try_from(reads.warming.len()).unwrap_or(u64::MAX);
        let needed = self.per_read.saturating_mul(warming + 1);
        let free = free.unwrap_or(u64::MAX);
        let first = reads.reading == 0 && !lasting;
        let room = first || free >= self.reserve.saturating_add(needed);
        room.then(|| {
            let started = Instant::now();
            reads.reading += 1;
            reads.warming.push(started);
            started
        })
    }

    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.lock().waiting.len()
    }

    #[cfg(test)]
    pub(crate) fn warming(&self) -> usize {
        let mut reads = self.lock();
        reads.warming.retain(|started| started.elapsed() < WARM_UP);
        reads.warming.len()
    }

    /// The most reads at once. An edge that caps a machine's
    /// requests at this sheds the rest at once instead of letting them wait here.
    #[must_use]
    pub const fn capacity(&self) -> u64 {
        self.slots
    }

    pub(crate) fn reading(&self) -> u64 {
        self.lock().reading
    }
}

impl Drop for Admitted<'_> {
    /// A read that finished holds no memory to count, so its reservation goes too.
    fn drop(&mut self) {
        let admission = self.admission;
        let mut reads = admission.lock();
        reads.reading = reads.reading.saturating_sub(1);
        let mine = reads
            .warming
            .iter()
            .position(|started| *started == self.started);
        if let Some(index) = mine {
            reads.warming.swap_remove(index);
        }
        admission.changed.notify_all();
    }
}

fn busy(failure: Error) -> Error {
    if failure.code == ErrorKind::Timeout {
        return Error::new(ErrorKind::Busy, failure.message);
    }
    failure
}

fn late(full: bool) -> Error {
    let wanted = if full { "CPU slot" } else { "memory" };
    Error::new(
        ErrorKind::Timeout,
        format!("no {wanted} for the read before its deadline"),
    )
}

/// On Linux the standard library counts the cgroup's `cpu.max` quota and the CPU affinity mask, so
/// a container with one core gets one.
pub(super) fn cores() -> u64 {
    thread::available_parallelism().map_or(1, |cores| u64::try_from(cores.get()).unwrap_or(1))
}

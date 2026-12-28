//! A pool of browsers for many reads at once: each read gets a fresh context on a browser
//! that runs several reads at once, and the pool retires a browser after enough reads, once
//! it grew too big, or once it crashed.

mod blocking;
mod filter;
mod fleet;
mod isolated;
mod lending;
mod manager;
mod memory;
mod probe;
mod quiet;
mod reaper;
mod recipe;
mod request;
mod resume;
mod room;
mod sizing;
mod spare;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

pub(crate) use filter::loadable;
pub use filter::{Filter, Split};
use fleet::Fleet;
pub use isolated::PageOptions;
use manager::Manager;
pub use request::{Outcome, Read, Status};
pub use room::{Admission, Admitted};
pub use sizing::Sizing;

use crate::browser::{Caps, Launch};
use crate::error::{Error, ErrorKind, Result};

/// How a pool starts and keeps its browsers.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a switch of its own that a caller sets by name"
)]
#[derive(Debug, Clone)]
pub struct Settings {
    /// How each browser starts. Its `memory` caps every renderer, 1 GiB by default: one that grows past it is killed, and only the read whose
    /// page it ran fails, with `limit`.
    pub launch: Launch,
    /// Whether pages block images, fonts and media, which a read rarely needs.
    pub block_heavy: bool,
    /// The most browsers; [`Sizing`] picks the default.
    pub browsers: u32,
    /// The most reads one browser runs at once, each in a context of its own. A browser that
    /// crashes fails every read it runs, so this bounds what one crash takes down.
    pub contexts: u32,
    /// The most reads at once per core this process may use. A page renders on the CPU, so
    /// past a few per core every read only gets slower.
    pub per_core: u32,
    /// How many reads a browser serves before the pool replaces it.
    pub retire_after: u64,
    /// The PSS in bytes past which a browser takes no new reads, and goes once its last read
    /// finished. Half the machine's memory, or its cgroup's limit, when `None`.
    pub retire_above: Option<u64>,
    /// The memory one read is counted to need while it starts.
    pub per_read: u64,
    /// The memory left free for the rest of the machine: reads wait while less is free.
    pub reserve: u64,
    /// The most one read carries out of its browser.
    pub caps: Caps,
    /// Whether the pool launches a browser when it is made and keeps one
    /// slot on it ready, so a first read waits for no launch.
    pub warm: bool,
    /// Whether each browser makes the next read's context while a read runs, once two reads in a
    /// row asked for the same proxy, country and filter.
    ///
    /// That takes about a quarter off a read right behind another. The context is as fresh as any,
    /// used by one read and closed. It takes about 25 MiB while it waits, goes after five seconds
    /// without a read, and is not made while the machine's cores or memory are taken. One made for
    /// a proxy and never used costs that proxy a connection no outcome counts.
    pub spare: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launch: Launch {
                memory: Some(1 << 30),
                ..Launch::default()
            },
            block_heavy: true,
            browsers: Sizing::for_this_machine(3, 3).browsers,
            contexts: 3,
            per_core: 3,
            retire_after: 150,
            retire_above: None,
            per_read: 128 << 20,
            reserve: 256 << 20,
            caps: Caps::default(),
            warm: true,
            spare: true,
        }
    }
}

/// When a browser last failed to start, and why, for the reads waiting on one.
type Failed = Arc<Mutex<Option<(Instant, String)>>>;

type Browsers = (r2d2::Pool<Manager>, Failed);

/// Browsers for many reads at once.
///
/// Each browser runs up to [`Settings::contexts`] reads at once, each in a context of its own with
/// its own cookies, cache, storage, proxy, language and time zone, so one browser serves reads from
/// any country.
pub struct Pool {
    settings: Settings,
    room: Admission,
    browsers: Mutex<Option<Browsers>>,
    started: Arc<AtomicU64>,
    running: Arc<AtomicU32>,
    fleet: Arc<Fleet>,
}

impl Drop for Pool {
    /// Waits for every browser to stop, even one that r2d2 still started on its own thread: a pool
    /// dropped before the process exits leaves no Chromium behind.
    fn drop(&mut self) {
        self.fleet.close();
        let browsers = self.browsers.get_mut();
        drop(browsers.unwrap_or_else(PoisonError::into_inner).take());
        self.fleet.wait_closed();
    }
}

impl Pool {
    /// A pool, which starts its first browser now when `warm`, else when a read needs one.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        let on_browsers = u64::from(settings.browsers.max(1)) * u64::from(settings.contexts.max(1));
        let slots = on_browsers.min(u64::from(settings.per_core.max(1)) * room::cores());
        let room = Admission::with_slots(slots, settings.per_read, settings.reserve);
        let pool = Self {
            settings,
            room,
            browsers: Mutex::default(),
            started: Arc::default(),
            running: Arc::default(),
            fleet: Arc::default(),
        };
        if pool.settings.warm {
            drop(pool.browsers());
        }
        pool
    }

    /// Reads a page in a fresh context on a pooled browser, then closes the context. The read
    /// waits for memory and for room on a browser within its deadline. A browser that dies
    /// during the read fails the reads it runs; the pool starts another for the next. The
    /// context refuses downloads, and the connections [`Read::filter`] refuses.
    ///
    /// # Errors
    /// Returns an error if the deadline passes before memory or a browser is free, a browser
    /// cannot start, or the read itself fails.
    pub fn read(&self, read: &Read) -> Result<Outcome> {
        loadable(&read.url, read.filter.checks())?;
        self.on_browser(read, (false, &PageOptions::of(read)), |context, until| {
            let left = until.saturating_duration_since(Instant::now());
            let loaded = context.read_until(&read.url, left, (read.state, read.until));
            let bytes = context.close();
            let outcome = loaded.map(|(page, state)| Outcome { page, state, bytes });
            (outcome, None)
        })
    }

    /// The most reads the pool runs at once: cores times [`Settings::per_core`], or the contexts
    /// that [`Settings::browsers`] hold when those are fewer.
    #[must_use]
    pub const fn capacity(&self) -> u64 {
        self.room.capacity()
    }

    /// The pool's admission, for sessions on this machine to share with its reads.
    #[must_use]
    pub const fn admission(&self) -> &Admission {
        &self.room
    }

    /// How many browsers the pool started and runs, and how many reads it serves now.
    #[must_use]
    pub fn status(&self) -> Status {
        Status {
            started: self.started.load(Ordering::SeqCst),
            open: self.running.load(Ordering::SeqCst),
            reading: self.room.reading(),
        }
    }

    /// The browsers, made the first time they are needed. Their options and memory are read
    /// without the lock held.
    fn browsers(&self) -> Result<Browsers> {
        let made = || self.browsers.lock().unwrap_or_else(PoisonError::into_inner);
        let known = made().clone();
        if let Some(known) = known {
            return Ok(known);
        }
        let failed = Failed::default();
        let launch = Launch {
            args: quiet::quiet(&self.settings.launch.args),
            ..self.settings.launch.clone()
        };
        if launch.profile.is_some() || launch.proxy.is_some() {
            let message = "a pool's browsers take no profile or proxy: give each read its proxy, \
                           and keep a login as a Parked session";
            return Err(Error::new(ErrorKind::Usage, message));
        }
        let launch = if self.settings.block_heavy {
            blocking::without_heavy(launch)
        } else {
            launch
        };
        let contexts = self.settings.contexts.max(1);
        let options = launch.options()?;
        let manager = Manager {
            options,
            contexts,
            retire_after: self.settings.retire_after.max(1),
            retire_above: self
                .settings
                .retire_above
                .unwrap_or_else(|| memory::total() / 2),
            started: Arc::clone(&self.started),
            running: Arc::clone(&self.running),
            taking: Mutex::default(),
            launching: Mutex::default(),
            failed: Arc::clone(&failed),
            fleet: Arc::clone(&self.fleet),
        };
        let mut browsers = made();
        if let Some(first) = browsers.as_ref() {
            return Ok(first.clone());
        }
        let pool = r2d2::Pool::builder()
            .max_size(self.settings.browsers.max(1).saturating_mul(contexts))
            .min_idle(Some(u32::from(self.settings.warm)))
            .test_on_check_out(true)
            .build_unchecked(manager);
        Ok(browsers.insert((pool, failed)).clone())
    }
}

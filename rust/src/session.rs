//! A session that parks while idle: its cookies, localStorage and page address are all it
//! keeps, so an idle session holds no context and almost no memory. The next command opens a
//! fresh context with that state and loads the page again.

mod parked;
#[cfg(test)]
mod tests;

pub use parked::Parked;

use std::time::{Duration, Instant};

use crate::browser::{Browser, BrowserContext, Context};
use crate::error::Result;
use crate::error::deadline_after;
use crate::net::proxy::Bytes;
use crate::pool::{Admission, Admitted};
use crate::read::Loaded;
use crate::state::{State, carried};

/// A context that closes once idle for its park window and comes back on its next command.
pub struct Session<'browser> {
    browser: &'browser Browser,
    context: Context,
    park_after: Duration,
    live: Option<BrowserContext<'browser>>,
    saved: State,
    /// The page the last read ended on, loaded again when the session wakes.
    url: Option<String>,
    used: Instant,
    admission: Option<&'browser Admission>,
}

impl Browser {
    /// A session made with `context` that parks once idle for `park_after`. It opens no
    /// context until its first command.
    #[must_use]
    pub fn session(&self, context: Context, park_after: Duration) -> Session<'_> {
        self.resume(Parked::new(context), park_after)
    }

    /// A session parked anywhere, as [`Session::into_parked`] gave it, parked here until its
    /// next command wakes it on this browser.
    #[must_use]
    pub fn resume(&self, parked: Parked, park_after: Duration) -> Session<'_> {
        Session {
            browser: self,
            context: parked.context,
            park_after,
            live: None,
            saved: parked.state,
            url: parked.url,
            used: Instant::now(),
            admission: None,
        }
    }
}

impl<'browser> Session<'browser> {
    /// Has each read and wake wait for a slot of `admission` first, as opening a context and
    /// loading a page take the CPU a pool's reads take. One that finds no room within a second
    /// fails with `busy`, for its caller to retry on another machine.
    ///
    /// It waits for room in memory even when nothing else runs: a woken context stays, and a burst
    /// of wakes must not fill the machine.
    #[must_use]
    pub const fn admitted_by(mut self, admission: &'browser Admission) -> Self {
        self.admission = Some(admission);
        self
    }

    /// Reads `url` within `deadline`, the wait for a slot included, in the live context, or
    /// in a fresh one with the parked state.
    ///
    /// # Errors
    /// Returns an error if the deadline is too far off to name, no slot frees up in time, the
    /// context cannot open, its state cannot load, or the read fails.
    pub fn read(&mut self, url: &str, deadline: Duration) -> Result<Loaded> {
        let until = deadline_after(deadline)?;
        let _slot = self.admit(until)?;
        self.read_until(url, until)
    }

    /// The live context, waking the session if it is parked: after a slot, a fresh context
    /// gets the parked cookies and localStorage, and loads the page it showed again, all
    /// within `deadline`.
    ///
    /// # Errors
    /// Returns an error if the deadline is too far off to name, no slot frees up in time, the
    /// context cannot open, its state cannot load, or the page fails.
    pub fn wake(&mut self, deadline: Duration) -> Result<&BrowserContext<'browser>> {
        let until = deadline_after(deadline)?;
        if self.live.is_none() {
            let _slot = self.admit(until)?;
            match self.url.clone() {
                Some(url) => drop(self.read_until(&url, until)?),
                None => drop(self.context(until)?),
            }
        }
        self.used = Instant::now();
        self.context(until)
    }

    /// Parks the session if no command came for its park window. Returns whether it is
    /// parked.
    ///
    /// # Errors
    /// Returns an error if the context's state cannot be read; the session stays live.
    pub fn park_if_idle(&mut self) -> Result<bool> {
        if self.used.elapsed() >= self.park_after {
            self.park()?;
        }
        Ok(self.parked())
    }

    /// Keeps the context's cookies and localStorage, then closes it.
    ///
    /// The localStorage is that of the page it shows, and what the session last parked of every
    /// other origin: park before a read leaves a site whose localStorage must be kept.
    ///
    /// # Errors
    /// Returns an error if the context's state cannot be read; the session stays live.
    pub fn park(&mut self) -> Result<()> {
        if let Some(live) = &self.live {
            let shown = self.url.as_deref().unwrap_or_default();
            self.saved = carried(&self.saved.origins, live.state()?, shown);
        }
        if let Some(live) = self.live.take() {
            let _carried: Bytes = live.close();
        }
        Ok(())
    }

    /// Parks the session and gives it up as a [`Parked`], for [`Parked::to_bytes`] and a
    /// [`Browser::resume`] on any machine.
    ///
    /// # Errors
    /// Returns an error if the context's state cannot be read.
    pub fn into_parked(mut self) -> Result<Parked> {
        self.park()?;
        Ok(Parked {
            context: self.context.clone(),
            state: std::mem::take(&mut self.saved),
            url: self.url.take(),
        })
    }

    /// Whether the session holds no context now.
    #[must_use]
    pub const fn parked(&self) -> bool {
        self.live.is_none()
    }

    /// The cookies and localStorage kept when the session last parked.
    #[must_use]
    pub const fn saved(&self) -> &State {
        &self.saved
    }

    /// The calls it makes spend the time left before `until`, as a read's do.
    fn restore(&self, until: Instant) -> Result<BrowserContext<'browser>> {
        let connection = self.browser.connection.clone();
        let spending = connection.spending(until);
        let restored = self
            .browser
            .context_within(
                self.context.clone(),
                until.saturating_duration_since(Instant::now()),
            )
            .and_then(|fresh| {
                fresh.load_state_until(&self.saved, until)?;
                Ok(fresh)
            });
        drop(spending);
        restored
    }

    fn admit(&self, until: Instant) -> Result<Option<Admitted<'browser>>> {
        self.admission
            .map(|admission| admission.enter_or_busy(until))
            .transpose()
    }

    /// A fresh context becomes live only once its page loaded: a wake that failed leaves the
    /// session parked, and the next wake loads the page again.
    fn read_until(&mut self, url: &str, until: Instant) -> Result<Loaded> {
        let left = || until.saturating_duration_since(Instant::now());
        let loaded = if let Some(live) = &self.live {
            live.read(url, left())?
        } else {
            let fresh = self.restore(until)?;
            let loaded = fresh.read(url, left())?;
            self.live = Some(fresh);
            loaded
        };
        self.url = Some(loaded.url.clone());
        self.used = Instant::now();
        Ok(loaded)
    }

    fn context(&mut self, until: Instant) -> Result<&BrowserContext<'browser>> {
        let live = match self.live.take() {
            Some(live) => live,
            None => self.restore(until)?,
        };
        Ok(self.live.insert(live))
    }
}

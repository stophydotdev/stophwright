//! What a [`super::Pool`] is asked to read, and what it reports back.

use std::fmt;
use std::time::Duration;

use super::Filter;
use crate::browser::Viewport;
use crate::net::proxy::{self, Bytes};
use crate::read::{Loaded, Until};
use crate::state::State;

/// One read: a page, through a proxy, as someone in a country.
#[derive(Clone)]
pub struct Read {
    /// The page to load.
    pub url: String,
    /// The proxy, login optional, as [`crate::Context::proxy`] takes it.
    pub proxy: Option<String>,
    /// The ISO country of the proxy's exit, such as `DE`, which picks the context's language.
    pub country: Option<String>,
    /// The language, such as `de-DE`. `None` takes the one of `country`, or, with neither a
    /// country nor a time zone, the one of the proxy's exit.
    pub locale: Option<String>,
    /// The time zone. `None` takes the zone of the capital of `country`, or, with no
    /// country either, the one the proxy's exit reports, looked up through the proxy.
    pub timezone: Option<String>,
    /// The size of the page, and whether a phone shows it, as [`crate::Context::viewport`] takes it.
    pub viewport: Option<Viewport>,
    /// Skips the exit lookup, as [`crate::Context::no_geo`] does.
    pub no_geo: bool,
    /// How long the whole read may take, the wait for a browser and for memory included.
    pub deadline: Duration,
    /// Whether the outcome carries the context's cookies and localStorage, read with the page.
    pub state: bool,
    /// Which connections the page may open.
    pub filter: Filter,
    /// How far the page loads before it is read. [`Until::Parsed`] is faster, and can miss
    /// what a script adds after the document is parsed.
    pub until: Until,
}

impl fmt::Debug for Read {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Read")
            .field("url", &self.url)
            .field("proxy", &self.proxy.as_deref().map(proxy::shown))
            .field("country", &self.country)
            .field("locale", &self.locale)
            .field("timezone", &self.timezone)
            .field("viewport", &self.viewport)
            .field("no_geo", &self.no_geo)
            .field("deadline", &self.deadline)
            .field("state", &self.state)
            .field("filter", &self.filter)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

impl Default for Read {
    fn default() -> Self {
        Self {
            url: String::new(),
            proxy: None,
            country: None,
            locale: None,
            timezone: None,
            viewport: None,
            no_geo: false,
            deadline: Duration::from_secs(60),
            state: false,
            filter: Filter::default(),
            until: Until::default(),
        }
    }
}

/// What a read returns.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Outcome {
    /// The page, with any bot challenge on it.
    pub page: Loaded,
    /// The context's cookies and localStorage once the page loaded, for an HTTP client to
    /// reuse, when [`crate::Read::state`] asked for them.
    pub state: Option<State>,
    /// What the read's proxy carried until its context closed, as [`crate::BrowserContext::close`]
    /// counts it.
    pub bytes: Bytes,
}

/// How busy a pool is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Status {
    /// Browsers the pool started since it was made.
    pub started: u64,
    /// Browsers running now.
    pub open: u32,
    /// Reads admitted and not yet finished.
    pub reading: u64,
}

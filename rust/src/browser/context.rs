//! Browser contexts: isolated jobs in one browser, each with its own cookies, storage, cache
//! and proxy.

mod ending;
mod made;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::fmt;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::browser::Browser;
use crate::browser::blank::Ready;
use crate::browser::emulate::{Emulation, Shown, Watching};
use crate::browser::tab::Tab;
use crate::browser::viewport::Viewport;
use crate::cdp::{Connection, field};
use crate::error::{Error, ErrorKind, Result};
use crate::net::challenge::CLEARS_WITHIN;
use crate::net::proxy::guard::{Guard, Refusals};
use crate::net::proxy::lookup::{Lookups, Worker};
use crate::net::proxy::{self, Bytes, Local, Lookup, Upstream, ipv4_first};
use crate::state::{self, State};
pub(crate) use ending::{DISPOSE_TIMEOUT, dispose_later};
pub(crate) use made::Made;

/// How long a context's exit lookup may take when no read's deadline bounds it.
const LOOKUP_FOR: Duration = Duration::from_secs(20);

/// How to make a browser context. `Context::default()` has no proxy, and the browser's time
/// zone and language.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
    /// The proxy for this context only: `http://user:pass@host:port` or
    /// `socks5://user:pass@host:port`, login optional. It runs through a relay in this process.
    pub proxy: Option<String>,
    /// The IANA time zone the context's pages report, such as `America/New_York`. With a proxy
    /// and none given, the proxy's exit picks it.
    pub timezone: Option<String>,
    /// The language the context's pages report, such as `de-DE`: `navigator.language` and
    /// `navigator.languages`, Intl formats and `Accept-Language`, in every frame and worker.
    /// The request for a service worker's own script still carries the browser's language.
    /// With a proxy and neither this nor `timezone` given, the country of the proxy's exit
    /// picks it; with `timezone` given, the browser's own language stays.
    pub locale: Option<String>,
    /// The size of the context's pages, and whether a phone shows them. A maximized desktop window
    /// when `None`. The request for a service worker's own script still carries the desktop's user
    /// agent.
    pub viewport: Option<Viewport>,
    /// Skips the exit lookup that matches the time zone and language to the proxy, which asks
    /// `GeoJS`, an outside service, through that proxy.
    pub no_geo: bool,
    /// How long a read waits for a bot challenge to clear by itself, within its deadline.
    /// 8 seconds when `None`. One that cannot, as a block or a captcha, is not waited on.
    pub challenge_wait: Option<Duration>,
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("proxy", &self.proxy.as_deref().map(proxy::shown))
            .field("timezone", &self.timezone)
            .field("locale", &self.locale)
            .field("viewport", &self.viewport)
            .field("no_geo", &self.no_geo)
            .field("challenge_wait", &self.challenge_wait)
            .finish_non_exhaustive()
    }
}

/// A browser context. Dropping it closes its tabs and forgets its cookies.
///
/// A tab that a page opens itself, as a link with `target=_blank` does, reports the browser's own
/// time zone and language, and blocks nothing.
pub struct BrowserContext<'browser> {
    pub(crate) browser: &'browser Browser,
    pub(crate) id: String,
    pub(crate) emulation: Emulation,
    pub(crate) challenge_wait: Duration,
    /// The tab of the last read, kept so [`BrowserContext::state`] reads its localStorage.
    pub(crate) last: RefCell<Option<(Tab, Option<Watching>)>>,
    /// A tab opened ahead of the first page or read, which takes it.
    ready: RefCell<Option<Ready>>,
    relay: Option<Local>,
}

impl Browser {
    /// Makes an isolated context with its own cookies and proxy.
    ///
    /// # Errors
    /// Returns an error if the proxy address is invalid, its exit lookup fails, or the browser
    /// cannot make the context.
    pub fn context(&self, context: Context) -> Result<BrowserContext<'_>> {
        self.context_within(context, LOOKUP_FOR)
    }

    /// [`Browser::context`], failing with `timeout` when the exit lookup takes longer than
    /// `lookup_for`.
    pub(crate) fn context_within(
        &self,
        context: Context,
        lookup_for: Duration,
    ) -> Result<BrowserContext<'_>> {
        self.context_guarded(context, lookup_for, Guard::default())
    }

    /// [`Browser::context_within`], whose connections all go through a relay that lets through only
    /// what `guard` admits: loopback too, which Chromium otherwise reaches without its proxy.
    pub(crate) fn context_guarded(
        &self,
        context: Context,
        lookup_for: Duration,
        mut guard: Guard,
    ) -> Result<BrowserContext<'_>> {
        let usage = |error| Error::new(ErrorKind::Usage, error);
        let upstream = context.proxy.as_deref().map(Upstream::parse).transpose();
        let upstream = upstream.map_err(usage)?;
        let upstream = upstream
            .map(|upstream| pinned(upstream, &guard, lookup_for))
            .transpose()?;
        if let Some(mut others) = guard.others.take() {
            others.proxy = pinned(others.proxy, &guard, lookup_for)?;
            guard.others = Some(others);
        }
        let viewport = context.viewport;
        let phone = viewport.map(|viewport| viewport.agent(&mut self.connection.clone()));
        let phone = phone.transpose()?.flatten();
        let (mut timezone, mut locale) = (context.timezone, context.locale);
        let lookup = Lookup::geojs();
        let target = lookup.target().filter(|_| upstream.is_some());
        let allowed =
            |(host, port): (&str, u16)| guard.allow.as_ref().is_none_or(|allow| allow(host, port));
        let unknown = timezone.is_none() && !context.no_geo && target.is_some_and(allowed);
        if let Some(upstream) = upstream.as_ref().filter(|_| unknown) {
            let exit = lookup.exit_within(upstream, lookup_for)?;
            timezone = Some(exit.timezone);
            locale = locale.or_else(|| Some(proxy::locale(&exit.country_code)));
        }
        let guarded = guard.checks();
        let relayed = upstream.is_some() || guarded;
        let relay = relayed
            .then(|| Local::start(upstream.as_ref(), guard))
            .transpose();
        let relay = relay.map_err(|error| Error::new(ErrorKind::Proxy, error))?;
        let server = relay.as_ref().map(|relay| relay.upstream().server());
        let bypass = relayed.then_some("<-loopback>");
        let id = create(&mut self.connection.clone(), (server.as_deref(), bypass))?;
        let shown = Shown {
            locale: locale.as_deref(),
            timezone: timezone.as_deref(),
            viewport: context.viewport,
            phone,
        };
        Ok(BrowserContext {
            browser: self,
            emulation: Emulation::new(&self.stock, &id, &shown),
            id,
            challenge_wait: context.challenge_wait.unwrap_or(CLEARS_WITHIN),
            last: RefCell::new(None),
            ready: RefCell::new(None),
            relay,
        })
    }
}

impl BrowserContext<'_> {
    /// The context's id, its `browserContextId` in DevTools, for another client of the same
    /// browser.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn deny_downloads(&self) -> Result<()> {
        let deny = json!({"behavior": "deny", "browserContextId": self.id});
        let mut connection = self.browser.connection.clone();
        connection
            .call("Browser.setDownloadBehavior", deny, None)
            .map(drop)
    }

    /// The bytes the context's proxy carried so far, TLS and the proxy handshake included, as
    /// a proxy that bills by the gigabyte counts them. Zero without a proxy or a [`crate::Filter`].
    #[must_use]
    pub fn bytes(&self) -> Bytes {
        self.relay.as_ref().map_or_default(Local::bytes)
    }

    /// What its filter refused so far, for the errors of its pages.
    pub(crate) fn refusals(&self) -> Refusals {
        self.relay.as_ref().map_or_default(Local::refusals)
    }

    /// The context's cookies, and the localStorage of the page its last read shows, in
    /// Playwright's `storageState` format.
    ///
    /// # Errors
    /// Returns an error if the browser cannot list them.
    pub fn state(&self) -> Result<State> {
        let mut connection = self.browser.connection.clone();
        connection.doing("reading the context's cookies and storage");
        let cap = Some(self.browser.caps.storage);
        state::capture_capped(&mut connection, (Some(&self.id), Some(&self.id)), cap)
    }

    /// Fails if any origin's localStorage could not be written: a session restored without it can
    /// come back logged out, and its next parking would save that over the state it had.
    pub(crate) fn load_state_until(&self, state: &State, until: Instant) -> Result<()> {
        let mut connection = self.browser.connection.clone();
        connection.doing("restoring the session's cookies and storage");
        let skipped = state::apply(&mut connection, (Some(&self.id), until), state)?;
        if skipped.is_empty() {
            return Ok(());
        }
        let skipped = skipped.join(", ");
        let message = format!("could not restore the localStorage of {skipped}");
        Err(Error::new(ErrorKind::Protocol, message))
    }
}

/// When `guard` asks for public addresses, `upstream` at the public IP address its name resolved
/// to, so nothing reaches this machine's network through a caller's proxy address, nor resolves it
/// again.
fn pinned(upstream: Upstream, guard: &Guard, within: Duration) -> Result<Upstream> {
    if !guard.public_only {
        return Ok(upstream);
    }
    let public = Guard {
        allow: None,
        ..guard.clone()
    };
    let until = Instant::now() + within.min(LOOKUP_FOR);
    let lookups = Lookups::default();
    let worker = Worker {
        lookups: &lookups,
        cut: &|| false,
    };
    let checked = public.admit((&upstream.host, upstream.port), (false, until), worker);
    let refused =
        |error: std::io::Error| Error::new(ErrorKind::Proxy, format!("the proxy: {error}"));
    let checked = checked.map_err(refused)?.unwrap_or_default();
    pin(upstream, &checked).ok_or_else(|| Error::new(ErrorKind::Proxy, "the proxy has no address"))
}

/// Names `upstream` by the first of the addresses `checked`, IPv4 first, and keeps them all for the
/// relay to try in turn.
fn pin(upstream: Upstream, checked: &[SocketAddr]) -> Option<Upstream> {
    let pinned = ipv4_first(checked);
    let host = pinned.first()?.ip().to_string();
    Some(Upstream {
        host,
        pinned,
        ..upstream
    })
}

/// Makes a browser context whose requests go through `proxy`, a server address without a login,
/// except those its bypass list names, and returns its id.
///
/// The browser disposes it once this connection closes, so a read that fails or a process that dies
/// leaves none behind.
///
/// First waits, at most [`DISPOSE_TIMEOUT`], until the contexts this connection closed are gone, so
/// a caller that opens and closes contexts in turn never has more than one still closing.
pub(crate) fn create(
    connection: &mut Connection,
    (proxy, bypass): (Option<&str>, Option<&str>),
) -> Result<String> {
    let mut params = json!({"disposeOnDetach": true});
    if let (Some(proxy), Some(fields)) = (proxy, params.as_object_mut()) {
        fields.insert("proxyServer".to_owned(), proxy.into());
        fields.extend(bypass.map(|bypass| ("proxyBypassList".to_owned(), bypass.into())));
    }
    connection.closed(DISPOSE_TIMEOUT);
    let created = connection.call("Target.createBrowserContext", params, None)?;
    field(&created, "/browserContextId", "Target.createBrowserContext")
}

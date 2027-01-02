//! The requests a page makes for what it shows: which are still out, and when the last ended,
//! so a read knows whether the page has reason to change yet.
//!
//! Only `fetch`, XHR and scripts from the page's own site count, and a document the page moves
//! on to. Images, fonts and media change no text; beacons, sockets and event streams never
//! end; and what other sites serve is mostly analytics and ads, which would hold every read.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::browser::tab::Attached;
use crate::cdp::{Connection, Event, Handling, Inline, Link, text};

mod own;

use own::Site;

/// Past this age a request no longer holds the read: a long poll never ends by itself.
const AGE: Duration = Duration::from_millis(2_500);

/// [`AGE`] for [`Requests::bring_text`], so a request that never ends holds a page only once.
const HELD: Duration = Duration::from_secs(4);

/// How long the page may take to use a script that came once it was parsed, or to ask for more.
const AFTER_SCRIPT: Duration = Duration::from_millis(150);

/// How long the page may take to show the data that came, or to ask for more.
const AFTER_DATA: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Seen {
    session: String,
    frame: String,
    site: Site,
    /// Requests still out that count, by id: whether for a script, and when they went.
    out: HashMap<String, (Kind, Instant)>,
    /// Until when the script or data that came last may still change the page.
    changing: Option<Instant>,
    /// [`Seen::changing`], also for data that took longer than [`AGE`].
    settling: Option<Instant>,
    /// The loader of the newest document in the main frame.
    loader: Option<String>,
    parsed: Option<Instant>,
    parsing: bool,
    /// The addresses of the documents the main frame showed, and when the last new one came.
    been: HashSet<String>,
    arrived: Option<Instant>,
    shown: u32,
    /// Whether the page ran a script from a file or asked for data.
    active: bool,
    /// The data asked for, as a hash of its address without the query and of what was sent along.
    asked_for: HashSet<u64>,
    /// Every request and socket still open, whatever asked for it, and when the last one closed.
    open: HashSet<String>,
    closed: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Script,
    Data,
    /// Data the page asked for before, as one that polls does.
    Again,
    Document,
}

impl Seen {
    /// Notes a network event; true unless something after this needs it.
    fn network(&mut self, event: &Event, now: Instant) -> bool {
        let id = text(&event.params, "/requestId").unwrap_or_default();
        match event.method.as_str() {
            "Network.requestWillBeSent" | "Network.webSocketCreated" => {
                self.open.insert(id.to_owned());
            }
            "Network.loadingFinished" | "Network.loadingFailed" | "Network.webSocketClosed" => {
                self.open.remove(id);
                self.closed = Some(now);
            }
            _ => {}
        }
        match event.method.as_str() {
            "Network.requestWillBeSent" => self.asked(id, event, now),
            "Network.responseReceived" => return !self.came(id, event),
            "Network.loadingFinished" | "Network.loadingFailed" => self.ended(id, now),
            _ => {}
        }
        true
    }

    /// Notes a response, and says whether a main document came in it. An event stream never
    /// ends, so it counts no more.
    fn came(&mut self, id: &str, event: &Event) -> bool {
        if text(&event.params, "/response/mimeType") == Some("text/event-stream") {
            self.out.remove(id);
        }
        text(&event.params, "/frameId") == Some(&self.frame)
            && text(&event.params, "/type") == Some("Document")
    }

    fn asked(&mut self, id: &str, event: &Event, now: Instant) {
        if text(&event.params, "/frameId") != Some(&self.frame) {
            return;
        }
        let url = text(&event.params, "/request/url").unwrap_or_default();
        let kind = match text(&event.params, "/type") {
            Some("Stylesheet") => return self.site.styled(url),
            Some("Script") => Kind::Script,
            Some("Fetch" | "XHR") => Kind::Data,
            Some("Document") => Kind::Document,
            _ => return,
        };
        self.active |= kind != Kind::Document;
        if kind == Kind::Document && self.loader.is_none() {
            self.site = Site::of(url);
        }
        if kind == Kind::Document || self.site.owns(url) {
            self.out.retain(|_, (_, asked)| *asked + HELD > now);
            let sent = text(&event.params, "/request/postData").unwrap_or_default();
            let kind = self.counted(kind, url, sent);
            self.out.entry(id.to_owned()).or_insert((kind, now));
        }
    }

    /// `kind`, or [`Kind::Again`] for data the page asked for before.
    fn counted(&mut self, kind: Kind, url: &str, sent: &str) -> Kind {
        let address = url.split(['?', '#']).next().unwrap_or_default();
        let mut hasher = DefaultHasher::new();
        (address, sent).hash(&mut hasher);
        if kind == Kind::Data && !self.asked_for.insert(hasher.finish()) {
            return Kind::Again;
        }
        kind
    }

    fn ended(&mut self, id: &str, now: Instant) {
        let Some((kind, asked)) = self.out.remove(id) else {
            return;
        };
        let after = match kind {
            Kind::Script if self.parsed.is_some() => AFTER_SCRIPT,
            Kind::Data | Kind::Again => AFTER_DATA,
            Kind::Script | Kind::Document => return,
        };
        if kind != Kind::Again {
            self.settling = self.settling.max(Some(now + after));
        }
        if now.saturating_duration_since(asked) <= AGE {
            self.changing = self.changing.max(Some(now + after));
        }
    }

    fn page(&mut self, event: &Event, now: Instant) {
        let named = |key| text(&event.params, key);
        if event.method == "Page.frameNavigated" && named("/frame/id") == Some(&self.frame) {
            self.loader = named("/frame/loaderId").map(str::to_owned);
            self.showed(named("/frame/url").unwrap_or_default(), now);
        }
        let parsed = event.method == "Page.lifecycleEvent"
            && named("/name") == Some("DOMContentLoaded")
            && named("/frameId") == Some(&self.frame)
            && named("/loaderId") == self.loader.as_deref();
        if parsed {
            self.parsing = false;
            self.parsed = Some(now);
        }
    }

    fn showed(&mut self, url: &str, now: Instant) {
        self.site = Site::of(url);
        self.shown += 1;
        if self.been.insert(url.to_owned()) {
            self.arrived = Some(now);
        }
        self.parsing = true;
        self.out.retain(|_, (kind, _)| *kind == Kind::Document);
        self.open.retain(|id| self.out.contains_key(id));
        self.asked_for.clear();
    }

    /// When the page has no more reason to change.
    fn rests(&self) -> Option<Instant> {
        let out = self.out.values().map(|(_, asked)| *asked + AGE).max();
        out.max(self.changing)
    }

    /// See [`Requests::bring_text`].
    fn bring_text(&self, now: Instant) -> bool {
        let mut out = self.out.values();
        let held = out.any(|(kind, asked)| *kind != Kind::Again && *asked + HELD > now);
        held || self.parsing || self.settling.is_some_and(|until| until > now)
    }
}

/// The requests of one tab's page until this drops, which turns the tab's network events off. It
/// takes them off the connection as they come, but for the response each document came in.
pub(crate) struct Requests {
    connection: Connection,
    seen: Rc<RefCell<Seen>>,
    watching: Option<Handling>,
}

impl Requests {
    /// Watches the tab before it navigates. With `keep`, its network events stay on once its
    /// document came; without, only a document that may be a challenge keeps them.
    pub(crate) fn watch(connection: &Connection, tab: &Attached, keep: bool) -> Self {
        let seen = Rc::new(RefCell::new(Seen {
            session: tab.session.clone(),
            frame: tab.id.clone(),
            ..Seen::default()
        }));
        let watch = Watch {
            seen: Rc::clone(&seen),
            keep,
        };
        Self {
            connection: connection.clone(),
            seen,
            watching: Some(connection.handle(watch)),
        }
    }

    /// When the page has no more reason to change, and not past `most` after its document was
    /// parsed. `None` when it has none already.
    pub(super) fn rests(&self, most: Duration) -> Option<Instant> {
        let seen = self.seen.borrow();
        let limit = seen.parsed? + most;
        let rests = if seen.parsing {
            limit
        } else {
            seen.rests()?.min(limit)
        };
        (rests > Instant::now()).then_some(rests)
    }

    /// Whether the page ran a script from a file or asked for data, so it may fill in later.
    pub(super) fn active(&self) -> bool {
        self.seen.borrow().active
    }

    /// Whether data or a script the page asked its own site for is out or came a moment ago, or its
    /// document is still being parsed. Data from an address it asked before does not count.
    pub(crate) fn bring_text(&self) -> bool {
        self.seen.borrow().bring_text(Instant::now())
    }

    /// Whether nothing at all is open, and nothing closed a moment ago.
    pub(crate) fn quiet(&self) -> bool {
        let seen = self.seen.borrow();
        let lately = seen.closed.is_some_and(|at| at.elapsed() < AFTER_DATA);
        !seen.parsing && seen.open.is_empty() && !lately
    }

    /// A page that loads itself again and again goes nowhere new.
    fn arrived(&self) -> Option<Instant> {
        self.seen.borrow().arrived
    }

    /// What is left of `each`, counted from `began` and again from every new address a script
    /// sends the page on to, so a slow chain of them is followed to its end. Past the first
    /// `each` it takes at most half of the time from `began` until `ends`.
    pub(super) fn patience(&self, each: Duration, (began, ends): (Instant, Instant)) -> Duration {
        let since = self.arrived().map_or(began, |at| at.max(began));
        let most = began + each.max(ends.saturating_duration_since(began) / 2);
        let until = (since + each).min(most).min(ends);
        until.saturating_duration_since(Instant::now())
    }

    /// The loader of the document the page moved on to by itself, if it did.
    pub(super) fn moved_to(&self) -> Option<String> {
        let seen = self.seen.borrow();
        seen.loader.clone().filter(|_| seen.shown > 1)
    }
}

impl Drop for Requests {
    fn drop(&mut self) {
        drop(self.watching.take());
        if !self.connection.keeps("Network.enable") {
            let session = self.seen.borrow().session.clone();
            let off = self
                .connection
                .send("Network.disable", json!({}), Some(&session));
            off.ok();
        }
    }
}

struct Watch {
    seen: Rc<RefCell<Seen>>,
    keep: bool,
}

impl Inline for Watch {
    fn event(&mut self, _link: &mut Link, event: &Event) -> bool {
        let now = Instant::now();
        let mut seen = self.seen.borrow_mut();
        if event.session.as_deref() != Some(&seen.session) {
            return false;
        }
        if event.method.starts_with("Network.") {
            return seen.network(event, now);
        }
        seen.page(event, now);
        false
    }

    fn keeps(&self, method: &str) -> bool {
        self.keep && method == "Network.enable"
    }
}

#[cfg(test)]
mod tests;

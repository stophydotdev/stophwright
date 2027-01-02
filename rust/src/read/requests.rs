//! The requests a page makes for what it shows: which are still out, and when the last ended,
//! so a read knows whether the page has reason to change yet.
//!
//! Only `fetch`, XHR and scripts from the page's own site count, and a document the page moves
//! on to. Images, fonts and media change no text; beacons, sockets and event streams never
//! end; and what other sites serve is mostly analytics and ads, which would hold every read.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::browser::tab::Attached;
use crate::cdp::{Connection, Event, Handling, Inline, Link, text};

mod own;

use own::Site;

/// Past this age a request no longer holds the read: a long poll never ends by itself.
const AGE: Duration = Duration::from_millis(2_500);

/// [`AGE`] for a caller that waits on the page itself, so one that never ends holds it only once.
const HELD: Duration = Duration::from_secs(4);

/// How long the page may take to use a script that came once it was parsed, or to ask for more.
const AFTER_SCRIPT: Duration = Duration::from_millis(150);

/// How long the page may take to show the data that came, or to ask for more.
const AFTER_DATA: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Seen {
    began: Option<Instant>,
    log: Vec<Value>,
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
    /// The loader of the newest document with a header that loads it again or moves it on.
    refreshes: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Script,
    Data,
    Document,
}

impl Seen {
    fn at(&self, now: Instant) -> u128 {
        self.began
            .map_or(0, |began| now.saturating_duration_since(began).as_millis())
    }

    /// Notes a network event; true unless something after this needs it.
    fn network(&mut self, event: &Event, now: Instant) -> bool {
        let id = text(&event.params, "/requestId").unwrap_or_default();
        let at = self.at(now);
        let part = |key: &str| text(&event.params, key).unwrap_or_default().to_owned();
        match event.method.as_str() {
            "Network.requestWillBeSent" => {
                let url = part("/request/url");
                let own = self.site.owns(&url);
                let path: String = url
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(120)
                    .collect();
                let main = part("/frameId") == self.frame;
                self.log.push(json!([
                    "ask",
                    at,
                    id,
                    part("/type"),
                    own,
                    main,
                    path,
                    part("/request/method")
                ]));
            }
            "Network.responseReceived" => {
                self.log
                    .push(json!(["came", at, id, part("/response/mimeType")]))
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                self.log.push(json!(["end", at, id]))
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
        let document = text(&event.params, "/frameId") == Some(&self.frame)
            && text(&event.params, "/type") == Some("Document");
        let headers = event.params.pointer("/response/headers");
        let mut headers = headers.and_then(Value::as_object).into_iter().flatten();
        if document && headers.any(|(name, _)| name.eq_ignore_ascii_case("refresh")) {
            self.refreshes = text(&event.params, "/loaderId").map(str::to_owned);
        }
        document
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
            self.out.entry(id.to_owned()).or_insert((kind, now));
        }
    }

    fn ended(&mut self, id: &str, now: Instant) {
        let Some((kind, asked)) = self.out.remove(id) else {
            return;
        };
        let after = match kind {
            Kind::Script if self.parsed.is_some() => AFTER_SCRIPT,
            Kind::Data => AFTER_DATA,
            Kind::Script | Kind::Document => return,
        };
        self.settling = self.settling.max(Some(now + after));
        if now.saturating_duration_since(asked) <= AGE {
            self.changing = self.changing.max(Some(now + after));
        }
    }

    fn page(&mut self, event: &Event, now: Instant) {
        let named = |key| text(&event.params, key);
        let at = self.at(now);
        if event.method == "Page.lifecycleEvent" && named("/frameId") == Some(&self.frame) {
            self.log.push(json!(["life", at, named("/name")]));
        }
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
    }

    /// When the page has no more reason to change.
    fn rests(&self) -> Option<Instant> {
        let out = self.out.values().map(|(_, asked)| *asked + AGE).max();
        out.max(self.changing)
    }

    /// Whether the page has reason to change, with requests out for up to [`HELD`].
    fn busy(&self, now: Instant) -> bool {
        let mut out = self.out.values();
        let held = out.any(|(_, asked)| *asked + HELD > now);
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
            began: Some(Instant::now()),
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
    /// document is still being parsed.
    pub(crate) fn busy(&self) -> bool {
        self.seen.borrow().busy(Instant::now())
    }

    pub(crate) fn note(&self, what: &str, more: Value) {
        let mut seen = self.seen.borrow_mut();
        let at = seen.at(Instant::now());
        seen.log.push(json!([what, at, more]));
    }

    pub(crate) fn trace(&self) -> String {
        let log = Value::from(self.seen.borrow().log.clone()).to_string();
        format!("<!--TRACE{}ECART-->", log.replace("--", "- -"))
    }

    /// Looks at the page for `most`, whatever it does.
    pub(crate) fn watch_on(
        &self,
        connection: &mut Connection,
        tab: (&str, &str),
        most: Duration,
    ) -> crate::error::Result<()> {
        let ends = Instant::now() + most;
        while Instant::now() < ends {
            connection.read_until(Duration::from_millis(125), "a look", || false)?;
            let asked = Instant::now();
            let shown = crate::cdp::read::isolated(connection, tab, LOOKS).unwrap_or(Value::Null);
            let took = u64::try_from(asked.elapsed().as_millis()).unwrap_or(0);
            self.note("look", json!([took, shown]));
        }
        Ok(())
    }

    /// The loader of the document the page shows, unless a request or a header already tells that
    /// the page may change.
    pub(crate) fn idle_document(&self) -> Option<String> {
        let seen = self.seen.borrow();
        let refreshes = seen.refreshes.is_some() && seen.refreshes == seen.loader;
        let may_change = seen.active || refreshes || seen.busy(Instant::now());
        seen.loader.clone().filter(|_| !may_change)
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

const LOOKS: &str = "(() => { const s = document.body ? document.body.innerText : ''; let h = 0; \
    for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0; \
    const t = setTimeout(() => {}, 0); clearTimeout(t); \
    return [s.trim().length, h, s.includes('LATE-TEXT-'), document.readyState, t]; })()";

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

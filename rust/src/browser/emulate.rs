//! What each tab is told before it loads: its context's language, time zone and viewport, and what
//! its browser's [`Stock`] holds. Every iframe and worker the tab starts is told the same before its
//! first script runs, so one browser serves contexts from many countries and no frame shows the
//! browser's own. [`Workers`](crate::browser::workers::Workers) tells the shared ones.

mod parting;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use crate::browser::stock::{Agent, Stock};
use crate::browser::tab::Attached;
use crate::browser::viewport::Viewport;
use crate::browser::workers::Entry;
use crate::cdp::{Connection, Event, Inline, Link, text};
use crate::net::block::Blocker;
pub(crate) use parting::{Watching, close};

/// The children of a target, paused as they start until they took the context's overrides.
const CHILDREN: &str = "Target.setAutoAttach";

/// What a context's pages show instead of the browser's own.
#[derive(Debug, Default)]
pub(crate) struct Shown<'a> {
    pub(crate) locale: Option<&'a str>,
    pub(crate) timezone: Option<&'a str>,
    pub(crate) viewport: Option<Viewport>,
    /// The user agent of a mobile viewport.
    pub(crate) phone: Option<Agent>,
}

/// The calls that set what a context [shows](Shown), and its browser's [`Stock`], on one target.
#[derive(Debug, Clone, Default)]
pub(crate) struct Overrides {
    calls: Vec<(&'static str, Value)>,
    blocker: Option<Arc<Blocker>>,
}

/// The [`Overrides`] of one context, for its tabs and all they start.
#[derive(Debug, Clone, Default)]
pub(crate) struct Emulation {
    context: String,
    overrides: Overrides,
    told: Arc<Mutex<Vec<Told>>>,
    _shared_workers: Option<Arc<Entry>>,
}

/// The session of a tab, or of an iframe or worker that it started, which was told the overrides.
#[derive(Debug)]
struct Told {
    /// The tab's id.
    tab: String,
    session: String,
    /// Whether it is a tab or an iframe.
    document: bool,
}

impl Overrides {
    /// Requests are paused first, as a shared worker's can be paused only before it has its script.
    pub(crate) fn new(stock: &Stock, shown: &Shown<'_>) -> Self {
        let mut calls = Vec::new();
        calls.extend(stock.blocker.as_deref().map(Blocker::pauses));
        calls.extend(shown.viewport.into_iter().flat_map(Viewport::calls));
        if let Some(timezone) = shown.timezone {
            calls.push((ZONE.0, json!({ZONE.1: timezone})));
        }
        if let Some(locale) = shown.locale {
            calls.push((LOCALE.0, json!({LOCALE.1: locale})));
        }
        if let Some(cores) = stock.cores {
            let cores = json!({"hardwareConcurrency": cores});
            calls.push(("Emulation.setHardwareConcurrencyOverride", cores));
        }
        let languages = shown.locale.map(accept_language);
        calls.extend(stock.named(languages.as_deref(), shown.phone.as_ref()));
        Self {
            calls,
            blocker: stock.blocker.clone(),
        }
    }

    /// Sets them on a target that waits to start, then lets it.
    pub(crate) fn tell(&self, link: &mut Link, session: &str) {
        let resume = ("Runtime.runIfWaitingForDebugger", json!({}));
        for (method, params) in self.calls.iter().cloned().chain([resume]) {
            link.send(method, params, Some(session)).ok();
        }
    }

    /// As [`Overrides::tell`], and has what the target starts wait to be told as well.
    pub(crate) fn tell_all(&self, link: &mut Link, session: &str) {
        link.send(CHILDREN, children(), Some(session)).ok();
        self.tell(link, session);
    }

    /// Answers a request paused in the tab whose main frame is `tab`, or in none.
    pub(crate) fn answer(&self, link: &mut Link, event: &Event, tab: &str) {
        let blocker = self.blocker.as_ref();
        let answer = blocker.and_then(|blocker| blocker.answer(&event.params, tab));
        if let Some((method, params)) = answer {
            link.send(method, params, event.session.as_deref()).ok();
        }
    }
}

/// The calls whose effect every target of a process shares, and their parameter. The first target
/// to make one holds it, and its end undoes it for the others.
const ZONE: (&str, &str) = ("Emulation.setTimezoneOverride", "timezoneId");
const LOCALE: (&str, &str) = ("Emulation.setLocaleOverride", "locale");

impl Emulation {
    /// For the browser context `context`.
    pub(crate) fn new(stock: &Stock, context: &str, shown: &Shown<'_>) -> Self {
        let overrides = Overrides::new(stock, shown);
        let own = shown.locale.is_some() || shown.timezone.is_some() || shown.viewport.is_some();
        let workers = stock.workers.as_ref().filter(|_| own);
        Self {
            context: context.to_owned(),
            _shared_workers: workers.map(|workers| Arc::new(workers.enter(context, &overrides))),
            overrides,
            told: Arc::default(),
        }
    }

    fn told(&self) -> MutexGuard<'_, Vec<Told>> {
        self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The calls for a tab's setup batch. They also have Chromium pause each iframe and worker the
    /// tab starts until [`Emulation::watch`] set the overrides there too.
    pub(crate) fn calls(&self) -> Vec<(&'static str, Value)> {
        if self.overrides.calls.is_empty() {
            return Vec::new();
        }
        let mut calls = self.overrides.calls.clone();
        calls.push((CHILDREN, children()));
        calls
    }

    /// Sets the overrides on every iframe and worker `tab` starts, and answers the requests it
    /// pauses, while `connection` reads, until the guard drops. What starts once nothing reads stays
    /// paused until something does.
    pub(crate) fn watch(&self, connection: &Connection, tab: &Attached) -> Option<Watching> {
        if self.overrides.calls.is_empty() {
            return None;
        }
        self.told().push(Told {
            tab: tab.id.clone(),
            session: tab.session.clone(),
            document: true,
        });
        let handling = connection.handle(Children {
            tab: tab.id.clone(),
            of: self.clone(),
        });
        Some(Watching {
            _handling: handling,
            tab: tab.id.clone(),
            of: self.clone(),
        })
    }
}

/// `Accept-Language` for a locale, as Chromium derives it from its own language: `de-DE`
/// becomes `de-DE,de`, and Chromium weighs each after the first.
fn accept_language(locale: &str) -> String {
    match locale.split_once('-') {
        Some((language, _)) => format!("{locale},{language}"),
        None => locale.to_owned(),
    }
}

fn children() -> Value {
    json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true})
}

struct Children {
    tab: String,
    of: Emulation,
}

impl Children {
    fn known(&self, session: &str) -> bool {
        let told = self.of.told();
        let own = |target: &Told| target.tab == self.tab && target.session == session;
        told.iter().any(own)
    }

    fn starts(&self, link: &mut Link, child: &str, kind: Option<&str>) {
        self.of.told().push(Told {
            tab: self.tab.clone(),
            session: child.to_owned(),
            document: kind == Some("iframe"),
        });
        self.of.overrides.tell_all(link, child);
    }
}

impl Inline for Children {
    fn event(&mut self, link: &mut Link, event: &Event) -> bool {
        let child = text(&event.params, "/sessionId");
        if event.method == "Target.detachedFromTarget" {
            let mut told = self.of.told();
            told.retain(|target| Some(target.session.as_str()) != child);
            return false;
        }
        if !(event.session.as_deref()).is_some_and(|session| self.known(session)) {
            return false;
        }
        match (event.method.as_str(), child) {
            ("Fetch.requestPaused", _) => self.of.overrides.answer(link, event, &self.tab),
            ("Target.attachedToTarget", Some(child)) if !self.known(child) => {
                self.starts(link, child, text(&event.params, "/targetInfo/type"));
            }
            _ => return false,
        }
        true
    }
}

//! Shared workers and popups: DevTools gives them to no tab, so each browser has one connection that
//! tells them what their context's tabs are told, before their first script runs.
//!
//! Only one may do so: a worker starts as soon as any connection that holds it lets it, and waits
//! for one that does not read. So it is one thread that always reads, and no tab's connection.

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::browser::emulate::Overrides;
use crate::cdp::{Connection, Event, Inline, Link, text};
use crate::error::{ErrorKind, Result};

const OPEN_WITHIN: Duration = Duration::from_secs(10);
/// How long one read waits before the next, which nothing depends on.
const READ_FOR: Duration = Duration::from_hours(1);

/// What each context of one browser tells its shared workers.
#[derive(Debug, Default)]
pub(crate) struct Workers {
    /// For the contexts not in `contexts`, such as those of another client.
    any: Overrides,
    contexts: Mutex<HashMap<String, Overrides>>,
    /// Whether a worker that starts from now on is told, or never will be.
    settled: Mutex<bool>,
    changed: Condvar,
}

/// A context's entry, which goes when this drops.
#[derive(Debug)]
pub(crate) struct Entry {
    workers: Weak<Workers>,
    context: String,
}

impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(workers) = self.workers.upgrade() {
            let mut contexts = (workers.contexts.lock()).unwrap_or_else(PoisonError::into_inner);
            contexts.remove(&self.context);
        }
    }
}

impl Workers {
    /// Starts the thread, which runs `first` on its connection and ends with the browser.
    pub(crate) fn attend(
        ws_url: &str,
        any: Overrides,
        first: impl FnOnce(&mut Connection) + Send + 'static,
    ) -> Arc<Self> {
        let workers = Arc::new(Self {
            any,
            ..Self::default()
        });
        let (attending, ws_url) = (Arc::clone(&workers), ws_url.to_owned());
        let thread = thread::Builder::new().name("stophwright-workers".to_owned());
        let started = thread.spawn(move || {
            attending.read_on(&ws_url, first);
            attending.settle();
        });
        if started.is_err() {
            workers.settle();
        }
        workers
    }

    /// Has the shared workers of `context` told `overrides`, and returns once none can start
    /// without.
    pub(crate) fn enter(self: &Arc<Self>, context: &str, overrides: &Overrides) -> Entry {
        let mut contexts = self.contexts.lock().unwrap_or_else(PoisonError::into_inner);
        contexts.insert(context.to_owned(), overrides.clone());
        drop(contexts);
        let settled = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        let waited = (self.changed).wait_timeout_while(settled, OPEN_WITHIN, |settled| !*settled);
        drop(waited);
        Entry {
            workers: Arc::downgrade(self),
            context: context.to_owned(),
        }
    }

    fn settle(&self) {
        *self.settled.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    fn of(&self, context: Option<&str>) -> Overrides {
        let contexts = self.contexts.lock().unwrap_or_else(PoisonError::into_inner);
        let own = context.and_then(|context| contexts.get(context));
        own.unwrap_or(&self.any).clone()
    }

    /// Reads until the browser goes, on a new connection after a message too large to take.
    fn read_on(self: &Arc<Self>, ws_url: &str, first: impl FnOnce(&mut Connection)) {
        let mut first = Some(first);
        let mut again = true;
        while again {
            let ended = self.read(ws_url, &mut first);
            again = ended.is_err_and(|failure| failure.code == ErrorKind::TooLarge);
        }
    }

    fn read(
        self: &Arc<Self>,
        ws_url: &str,
        first: &mut Option<impl FnOnce(&mut Connection)>,
    ) -> Result<()> {
        let mut connection = Connection::open_until(ws_url, Instant::now() + OPEN_WITHIN)?;
        let _attending = connection.handle(Attending {
            workers: Arc::clone(self),
            told: HashMap::new(),
        });
        let shared = json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true,
            "filter": [{"type": "shared_worker"}, {"type": "page"}]});
        connection.call("Target.setAutoAttach", shared, None)?;
        self.settle();
        if let Some(first) = first.take() {
            first(&mut connection);
        }
        loop {
            connection.read_until(READ_FOR, "attending shared workers", || false)?;
        }
    }
}

/// Lets go of a tab, which its own connection tells what to show.
fn release(link: &mut Link, tab: &str) {
    let resume = "Runtime.runIfWaitingForDebugger";
    link.send(resume, json!({}), Some(tab)).ok();
    let detach = json!({"sessionId": tab});
    link.send("Target.detachFromTarget", detach, None).ok();
}

struct Attending {
    workers: Arc<Workers>,
    /// By the session of each worker, popup, and iframe or worker of a popup.
    told: HashMap<String, Overrides>,
}

impl Attending {
    /// What a target that just started is told: its context's, or that of the popup it is in.
    fn overrides(&self, target: &Event) -> Option<Overrides> {
        if let Some(parent) = &target.session {
            return self.told.get(parent).cloned();
        }
        let info = |name: &str| text(&target.params, &format!("/targetInfo/{name}"));
        let ours = info("type") == Some("shared_worker") || info("openerId").is_some();
        ours.then(|| self.workers.of(info("browserContextId")))
    }

    fn starts(&mut self, link: &mut Link, target: &Event, child: &str) -> bool {
        match self.overrides(target) {
            Some(overrides) => {
                overrides.tell_all(link, child);
                self.told.insert(child.to_owned(), overrides);
            }
            None if text(&target.params, "/targetInfo/type") == Some("page") => {
                release(link, child);
            }
            None => return false,
        }
        true
    }
}

impl Inline for Attending {
    fn event(&mut self, link: &mut Link, event: &Event) -> bool {
        let child = text(&event.params, "/sessionId");
        match (event.method.as_str(), child, event.session.as_deref()) {
            ("Target.attachedToTarget", Some(child), _) => self.starts(link, event, child),
            ("Target.detachedFromTarget", Some(child), _) => self.told.remove(child).is_some(),
            ("Fetch.requestPaused", _, Some(session)) => {
                let told = self.told.get(session);
                told.map(|own| own.answer(link, event, "")).is_some()
            }
            _ => false,
        }
    }
}

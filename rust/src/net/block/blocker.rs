//! Blocking in the browser: it pauses each request that may be blocked
//! until [`Blocker::answer`] lets it go or fails it.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use adblock::Engine;
use adblock::request::Request;
use serde_json::{Value, json};

use super::{Blocked, wants};
use crate::cdp::text;

const MAX_CACHED_ANSWERS: usize = 1024;
const MAX_CACHED_KEY_BYTES: usize = 2048;

type AnswerKey = (String, String, &'static str);

/// `DevTools`' name for each type of request, adblock's, and what blocks the whole type.
/// `Document` is a frame's page.
const TYPES: [(&str, &str, Blocked); 9] = [
    ("Image", "image", Blocked::Images),
    ("Font", "font", Blocked::Fonts),
    ("Media", "media", Blocked::Media),
    ("Stylesheet", "stylesheet", Blocked::Stylesheets),
    ("Script", "script", Blocked::Scripts),
    ("XHR", "xmlhttprequest", Blocked::Xhr),
    ("Fetch", "xmlhttprequest", Blocked::Xhr),
    ("Ping", "ping", Blocked::Pings),
    ("Document", "subdocument", Blocked::Iframes),
];

pub(crate) struct Blocker {
    types: Vec<Blocked>,
    /// `None` when whole types are all it blocks.
    engine: Option<Engine>,
    /// Recent adblock decisions keyed by `(url, source, kind)`.
    answers: Mutex<HashMap<AnswerKey, bool>>,
}

impl fmt::Debug for Blocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Blocker")
            .field("types", &self.types)
            .finish_non_exhaustive()
    }
}

impl Blocker {
    /// `None` when `kinds` block no whole type and there is no `engine`.
    pub(super) fn new(kinds: &[Blocked], engine: Option<Engine>) -> Option<Self> {
        let whole = TYPES.iter().map(|(.., whole)| *whole);
        let types: Vec<Blocked> = whole.filter(|kind| wants(kinds, *kind)).collect();
        (engine.is_some() || !types.is_empty()).then_some(Self {
            types,
            engine,
            answers: Mutex::default(),
        })
    }

    /// The call that has a tab or frame pause its requests.
    pub(crate) fn pauses(&self) -> (&'static str, Value) {
        let paused = TYPES
            .iter()
            .filter(|(.., whole)| self.engine.is_some() || self.types.contains(whole));
        let patterns: Vec<Value> = paused
            .map(|(name, ..)| json!({"resourceType": name}))
            .collect();
        ("Fetch.enable", json!({"patterns": patterns}))
    }

    /// The call that answers `Fetch.requestPaused` with `params`, in the tab whose main frame is
    /// `tab`. The page the tab itself goes to is never blocked.
    pub(crate) fn answer(&self, params: &Value, tab: &str) -> Option<(&'static str, Value)> {
        let id = text(params, "/requestId")?;
        let kind = text(params, "/resourceType").unwrap_or_default();
        let itself = kind == "Document" && text(params, "/frameId") == Some(tab);
        Some(if !itself && self.blocks(params, kind) {
            let failed = json!({"requestId": id, "errorReason": "BlockedByClient"});
            ("Fetch.failRequest", failed)
        } else {
            ("Fetch.continueRequest", json!({"requestId": id}))
        })
    }

    fn blocks(&self, params: &Value, kind: &str) -> bool {
        let found = TYPES.iter().find(|(name, ..)| *name == kind);
        let Some((_, adblock, whole)) = found else {
            return false;
        };
        if self.types.contains(whole) {
            return true;
        }
        let url = text(params, "/request/url").unwrap_or_default();
        let source = text(params, "/request/headers/Referer").unwrap_or_default();
        self.engine
            .as_ref()
            .is_some_and(|engine| self.check_engine(engine, (url, source, adblock)))
    }

    fn check_engine(
        &self,
        engine: &Engine,
        (url, source, kind): (&str, &str, &'static str),
    ) -> bool {
        let key = (url.len() + source.len() <= MAX_CACHED_KEY_BYTES)
            .then(|| (url.to_owned(), source.to_owned(), kind));
        if let Some(cached) = key.as_ref().and_then(|k| self.cached_answer(k)) {
            return cached;
        }
        let blocked = Request::new(url, source, kind, "GET")
            .is_ok_and(|request| engine.check_network_request(&request).should_block());
        if let Some(k) = key {
            self.remember_answer(k, blocked);
        }
        blocked
    }

    fn cached_answer(&self, key: &AnswerKey) -> Option<bool> {
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .copied()
    }

    fn remember_answer(&self, key: AnswerKey, blocked: bool) {
        let mut map = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        if map.len() >= MAX_CACHED_ANSWERS {
            map.clear();
        }
        map.insert(key, blocked);
    }
}

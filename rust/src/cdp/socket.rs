mod ending;
mod incoming;
mod inline;
mod kept;
mod moved;
mod open;
mod pipeline;
mod sessions;
mod stream;
mod wire;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tungstenite::WebSocket;

use crate::error::{Error, ErrorKind, Result};
use incoming::{Incoming, Outcome};
pub(crate) use incoming::{field, text};
pub(crate) use inline::{Handling, Inline};
pub(crate) use moved::Moved;
pub(crate) use pipeline::Call;
use stream::Stream;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

const KEPT_EVENTS: usize = 1_000;
/// A page's network events can carry large headers, and parsed they take several times these bytes
/// of JSON.
const KEPT_BYTES: usize = 8 << 20;

/// The browser answered `method` with a failure, or with what it should not have.
pub(crate) fn failed(method: &str, message: impl fmt::Display) -> Error {
    Error::new(ErrorKind::Protocol, format!("{method}: {message}"))
}

fn parsed<T: DeserializeOwned>(method: &str, outcome: Outcome) -> Result<T> {
    let result = outcome.map_err(|message| failed(method, message))?;
    serde_json::from_str(result.get()).map_err(|error| failed(method, error))
}

#[derive(Clone)]
pub(crate) struct Connection {
    link: Rc<RefCell<Link>>,
}

pub(crate) struct Link {
    socket: WebSocket<Stream>,
    next_id: u64,
    events: VecDeque<Event>,
    kept_bytes: usize,
    sessions: HashMap<String, String>,
    worlds: HashMap<(String, String), i64>,
    /// When what runs now must be done.
    deadline: Option<Instant>,
    /// Each by the number its [`Handling`] knows it by.
    handlers: Vec<(u64, Box<dyn Inline>)>,
    armed: Option<Duration>,
    write_armed: Option<Duration>,
    guarded: Option<String>,
    closing: Vec<u64>,
    poisoned: bool,
    /// What the caller is doing, as an error that ran out of time says it.
    doing: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Event {
    pub method: String,
    pub session: Option<String>,
    pub params: Value,
    pub size: usize,
}

impl Connection {
    pub(crate) fn call(&mut self, method: &str, params: Value, at: Option<&str>) -> Result<Value> {
        self.call_as(method, params, at)
    }

    pub(crate) fn call_as<T: DeserializeOwned>(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<T> {
        let link = &mut *self.link.borrow_mut();
        let id = link.send(method, params, session)?;
        link.reply_as(id, method, COMMAND_TIMEOUT)
    }

    pub(crate) fn send(&mut self, method: &str, params: Value, at: Option<&str>) -> Result<u64> {
        self.link.borrow_mut().send(method, params, at)
    }

    pub(crate) fn reply(&mut self, id: u64, method: &str, limit: Duration) -> Result<Value> {
        self.link.borrow_mut().reply_as(id, method, limit)
    }

    pub(crate) fn cached_world(&self, session: &str, frame: &str) -> Option<i64> {
        self.link
            .borrow()
            .worlds
            .get(&(session.to_owned(), frame.to_owned()))
            .copied()
    }

    pub(crate) fn cache_world(&self, session: &str, frame: &str, id: i64) {
        self.link
            .borrow_mut()
            .worlds
            .insert((session.to_owned(), frame.to_owned()), id);
    }

    pub(crate) fn forget_world(&self, session: &str, frame: &str) {
        self.link
            .borrow_mut()
            .worlds
            .remove(&(session.to_owned(), frame.to_owned()));
    }

    pub(crate) fn wait_for(
        &mut self,
        wanted: impl Fn(&Event) -> bool,
        timeout: Duration,
        what: &str,
    ) -> Result<Event> {
        self.link.borrow_mut().wait_for(wanted, timeout, what)
    }
}

impl Link {
    pub(crate) fn send(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<u64> {
        self.write_within(method, params, (session, None))
    }

    fn reply_as<T: DeserializeOwned>(
        &mut self,
        id: u64,
        method: &str,
        limit: Duration,
    ) -> Result<T> {
        let deadline = Instant::now() + limit;
        let outcome = until(|| {
            let incoming = self.next(deadline, method)?;
            Ok(self.answer_to(id, incoming))
        })?;
        parsed(method, outcome)
    }

    fn wait_for(
        &mut self,
        wanted: impl Fn(&Event) -> bool,
        limit: Duration,
        what: &str,
    ) -> Result<Event> {
        let queued = self.events.iter().position(&wanted);
        if let Some(event) = queued.and_then(|index| self.events.remove(index)) {
            self.kept_bytes = self.kept_bytes.saturating_sub(event.size);
            return Ok(event);
        }
        let deadline = Instant::now() + limit;
        until(|| {
            let incoming = self.next(deadline, what)?;
            Ok(self.accept(&wanted, incoming))
        })
    }

    fn answer_to(&mut self, id: u64, incoming: Incoming) -> Option<Outcome> {
        match incoming {
            Incoming::Answer(answered, outcome) if answered == id => Some(outcome),
            Incoming::Event(event) => self.keep(event),
            Incoming::Answer(..) | Incoming::Other => None,
        }
    }

    fn accept(&mut self, wanted: impl Fn(&Event) -> bool, incoming: Incoming) -> Option<Event> {
        match incoming {
            Incoming::Event(event) if wanted(&event) => Some(event),
            Incoming::Event(event) => self.keep(event),
            Incoming::Answer(..) | Incoming::Other => None,
        }
    }

    fn keep<T>(&mut self, event: Event) -> Option<T> {
        keep_within(&mut self.events, &mut self.kept_bytes, event);
        None
    }
}

fn keep_within(kept: &mut VecDeque<Event>, bytes: &mut usize, event: Event) {
    if event.size > KEPT_BYTES {
        return;
    }
    *bytes += event.size;
    kept.push_back(event);
    while kept.len() > KEPT_EVENTS || (*bytes > KEPT_BYTES && kept.len() > 1) {
        *bytes = bytes.saturating_sub(kept.pop_front().map_or(0, |dropped| dropped.size));
    }
}

#[derive(Serialize)]
struct Command<'a> {
    id: u64,
    method: &'a str,
    params: Value,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    session: Option<&'a str>,
}

fn command(
    id: u64,
    method: &str,
    params: Value,
    session: Option<&str>,
) -> serde_json::Result<String> {
    serde_json::to_string(&Command {
        id,
        method,
        params,
        session,
    })
}

fn until<T>(mut step: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    loop {
        if let Some(value) = step()? {
            return Ok(value);
        }
    }
}

#[cfg(test)]
mod tests;

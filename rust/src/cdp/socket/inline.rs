//! Handlers that take a connection's events as it reads them, whatever call reads: a page's child
//! frames start and its requests pause while a call waits on something else.

use std::time::{Duration, Instant};

use super::incoming::Incoming;
use super::{Connection, Event, Link};
use crate::error::{Error, ErrorKind, Result, deadline_after};

pub(crate) trait Inline {
    /// Whether it took the event, so nothing after it sees it. It may send on the link, but never
    /// waits for an answer, so a read never waits inside another.
    fn event(&mut self, link: &mut Link, event: &Event) -> bool;

    /// Whether it needs what `method` turned on to stay on.
    fn keeps(&self, _method: &str) -> bool {
        false
    }
}

/// A handler's place on its connection, which it leaves when this drops.
pub(crate) struct Handling {
    connection: Connection,
    id: u64,
}

impl Drop for Handling {
    fn drop(&mut self) {
        let handlers = &mut self.connection.link.borrow_mut().handlers;
        handlers.retain(|(id, _)| *id != self.id);
    }
}

impl Connection {
    /// Gives `handler` each event the handlers after it leave, those still queued first.
    pub(crate) fn handle(&self, mut handler: impl Inline + 'static) -> Handling {
        let link = &mut *self.link.borrow_mut();
        let queued = std::mem::take(&mut link.events);
        let left = queued
            .into_iter()
            .filter(|event| !handler.event(link, event));
        link.events = left.collect();
        let id = link.handlers.last().map_or(0, |(last, _)| last + 1);
        link.handlers.push((id, Box::new(handler)));
        Handling {
            connection: self.clone(),
            id,
        }
    }

    pub(crate) fn keeps(&self, method: &str) -> bool {
        let handlers = &self.link.borrow().handlers;
        handlers.iter().any(|(_, handler)| handler.keeps(method))
    }

    pub(crate) fn read_until(
        &mut self,
        limit: Duration,
        what: &str,
        done: impl Fn() -> bool,
    ) -> Result<()> {
        let deadline = deadline_after(limit)?;
        while !done() && Instant::now() < deadline {
            let read = self.link.borrow_mut().next(deadline, what);
            match read {
                Ok(incoming) => self.link.borrow_mut().keep_read(incoming),
                Err(failure) if self.late(&failure, deadline) => break,
                Err(failure) => return Err(failure),
            }
        }
        Ok(())
    }

    fn late(&self, failure: &Error, deadline: Instant) -> bool {
        failure.code == ErrorKind::Timeout && Instant::now() >= deadline && !self.spent()
    }
}

impl Link {
    pub(super) fn keep_read(&mut self, incoming: Incoming) {
        if let Incoming::Event(event) = incoming {
            self.keep::<()>(event);
        }
    }

    /// Whether a handler took the event, the newest asked first.
    pub(super) fn handled(&mut self, event: &Event) -> bool {
        let mut handlers = std::mem::take(&mut self.handlers);
        let taken = handlers
            .iter_mut()
            .rev()
            .any(|(_, handler)| handler.event(self, event));
        self.handlers = handlers;
        taken
    }
}

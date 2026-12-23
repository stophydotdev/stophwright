use std::time::{Duration, Instant};

use serde_json::Value;

use super::incoming::Incoming;
use crate::error::Result;

const CLEANUP_GRACE: Duration = Duration::from_secs(1);

pub(super) fn ended(event: &super::Event, session: &str) -> bool {
    match event.method.as_str() {
        "Inspector.targetCrashed" => event.session.as_deref() == Some(session),
        "Target.detachedFromTarget" => {
            event.params.get("sessionId").and_then(Value::as_str) == Some(session)
        }
        _ => false,
    }
}

impl super::Connection {
    pub(crate) fn cleanup(&mut self, method: &str, params: Value, at: Option<&str>) -> Result<u64> {
        let link = &mut *self.link.borrow_mut();
        link.write_within(method, params, (at, Some(CLEANUP_GRACE)))
    }

    /// A renderer reports a crash only once `Inspector.enable` ran, and a wait on a crashed tab
    /// gets neither answer nor event.
    pub(crate) fn guard(&mut self, session: Option<&str>) {
        self.link.borrow_mut().guarded = session.map(str::to_owned);
    }

    pub(crate) fn unguard(&mut self, session: &str) {
        let guarded = &mut self.link.borrow_mut().guarded;
        if guarded.as_deref() == Some(session) {
            *guarded = None;
        }
    }

    pub(crate) fn close_later(&mut self, method: &str, params: Value) -> Result<()> {
        let sent = self.cleanup(method, params, None)?;
        self.link.borrow_mut().closing.push(sent);
        Ok(())
    }

    pub(crate) fn closed(&mut self, limit: Duration) {
        let limit = self.time_left().map_or(limit, |left| left.min(limit));
        let deadline = Instant::now() + limit;
        let link = &mut *self.link.borrow_mut();
        let mut open = true;
        while open && !link.closing.is_empty() {
            let read = link.next(deadline, "closing a context");
            open = read.map(|incoming| link.keep_read(incoming)).is_ok();
        }
        link.closing.clear();
    }

    pub(crate) fn is_closing(&self) -> bool {
        !self.link.borrow().closing.is_empty()
    }
}

impl super::Link {
    pub(super) fn take_closed(&mut self, incoming: Incoming) -> Incoming {
        if let Incoming::Answer(id, _) = &incoming
            && let Some(index) = self.closing.iter().position(|sent| sent == id)
        {
            self.closing.swap_remove(index);
            return Incoming::Other;
        }
        incoming
    }
}

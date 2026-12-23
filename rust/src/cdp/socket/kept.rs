use std::time::{Duration, Instant};

use super::Connection;

impl Connection {
    /// Holds every call to `until`, and to the deadline before it once the answer drops.
    pub(crate) fn spending(&self, until: Instant) -> Spending {
        let mut connection = self.clone();
        let outer = connection.spend(until);
        Spending { connection, outer }
    }

    pub(crate) fn spend(&mut self, until: Instant) -> Option<Instant> {
        self.link.borrow_mut().deadline.replace(until)
    }

    /// Names what runs now in the errors that end it.
    pub(crate) fn doing(&self, what: impl Into<String>) {
        self.link.borrow_mut().doing = Some(what.into());
    }

    pub(crate) fn time_left(&self) -> Option<Duration> {
        let deadline = self.link.borrow().deadline?;
        Some(deadline.saturating_duration_since(Instant::now()))
    }

    pub(crate) fn spent(&self) -> bool {
        self.time_left().is_some_and(|left| left.is_zero())
    }
}

/// See [`Connection::spending`].
pub(crate) struct Spending {
    connection: Connection,
    outer: Option<Instant>,
}

impl Drop for Spending {
    fn drop(&mut self) {
        self.connection.link.borrow_mut().deadline = self.outer;
    }
}

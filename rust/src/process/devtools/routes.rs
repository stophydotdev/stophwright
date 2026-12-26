//! Whose each message is. Every client has a session of its own on the browser, so what one turns
//! on, or leaves behind, is not another's.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use super::client::Client;
use super::message::{Message, last_session, named};

/// Chromium reads an id as a signed 32-bit number.
const IDS: u64 = 1 << 31;

/// Who gets an answer.
pub(super) enum Asker {
    Relay(Sender<Option<String>>),
    /// By the id it gave its request.
    Client(Arc<Client>, u64),
}

#[derive(Default)]
pub(super) struct Routes {
    closed: bool,
    last_id: u64,
    asked: HashMap<u64, Asker>,
    /// By session: the client's own, and those of the tabs and workers it is attached to.
    sessions: HashMap<String, Arc<Client>>,
}

impl Routes {
    pub(super) const fn closed(&self) -> bool {
        self.closed
    }

    /// The id to ask under, or `None` once the browser is gone.
    pub(super) fn ask(&mut self, asker: Asker) -> Option<u64> {
        if self.closed {
            return None;
        }
        self.last_id = (self.last_id + 1) % IDS;
        self.asked.insert(self.last_id, asker);
        Some(self.last_id)
    }

    pub(super) fn enter(&mut self, client: &Arc<Client>) -> bool {
        if !self.closed {
            let session = client.session.clone();
            self.sessions.insert(session, Arc::clone(client));
        }
        !self.closed
    }

    pub(super) fn leave(&mut self, client: &Arc<Client>) {
        self.sessions.retain(|_, one| !Arc::ptr_eq(one, client));
        self.asked
            .retain(|_, asker| !matches!(asker, Asker::Client(one, _) if Arc::ptr_eq(one, client)));
    }

    pub(super) fn pass_on(&mut self, text: &[u8]) {
        let Some(mut message) = Message::parse(text) else {
            return;
        };
        let client = match message.id {
            Some(id) => self.answered(id, &mut message),
            None => self.told(&message),
        };
        let Some(client) = client else {
            return;
        };
        if message.session.as_deref() == Some(client.session.as_str()) {
            message.session = None;
        }
        client.send(&message.text());
    }

    /// The client that asked under `id`, whose own id the answer gets back.
    fn answered(&mut self, id: u64, answer: &mut Message<'_>) -> Option<Arc<Client>> {
        match self.asked.remove(&id)? {
            Asker::Client(client, own) => {
                answer.id = Some(own);
                Some(client)
            }
            Asker::Relay(asker) => {
                asker.send(named(answer.result)).ok();
                None
            }
        }
    }

    /// The client whose session `event` is on.
    fn told(&mut self, event: &Message<'_>) -> Option<Arc<Client>> {
        let client = Arc::clone(self.sessions.get(event.session.as_deref()?)?);
        self.follow(&client, event);
        Some(client)
    }

    /// Chromium tells of a session before it sends anything on it.
    fn follow(&mut self, client: &Arc<Client>, event: &Message<'_>) {
        match event.method.as_ref().map(Cow::as_ref) {
            Some("Target.attachedToTarget") => {
                let session = named(event.params);
                self.sessions
                    .extend(session.map(|session| (session, Arc::clone(client))));
            }
            Some("Target.detachedFromTarget") => {
                named(event.params).map(|session| self.sessions.remove(&session));
            }
            _ => {}
        }
    }

    /// Ends the client that a message past what the relay holds is for.
    pub(super) fn refuse(&self, length: u64, end: &[u8]) {
        let client = last_session(end).and_then(|session| self.sessions.get(&session));
        if let Some(client) = client {
            client.refuse(length);
        }
    }

    pub(super) fn close(&mut self) {
        self.closed = true;
        self.asked.clear();
        for (_, client) in self.sessions.drain() {
            client.end();
        }
    }
}

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use tungstenite::WebSocket;

use super::stream::Stream;
use super::{Connection, Event, Link};

/// A connection on its way to another thread: the parts of its [`Link`] that can go there.
pub(crate) struct Moved {
    socket: WebSocket<Stream>,
    next_id: u64,
    events: VecDeque<Event>,
    sessions: HashMap<String, String>,
    closing: Vec<u64>,
    poisoned: bool,
}

impl Connection {
    /// `None` while anything else holds this connection.
    pub(crate) fn into_moved(self) -> Option<Moved> {
        let link = Rc::try_unwrap(self.link).ok()?.into_inner();
        Some(Moved {
            socket: link.socket,
            next_id: link.next_id,
            events: link.events,
            sessions: link.sessions,
            closing: link.closing,
            poisoned: link.poisoned,
        })
    }
}

impl Moved {
    pub(crate) fn here(self) -> Connection {
        let mut link = Link::over(self.socket);
        link.next_id = self.next_id;
        link.events = self.events;
        link.sessions = self.sessions;
        link.closing = self.closing;
        link.poisoned = self.poisoned;
        Connection {
            link: Rc::new(RefCell::new(link)),
        }
    }
}

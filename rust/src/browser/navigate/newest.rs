//! Which document a tab shows once a navigation started: the one it asked for, or one a script
//! moved it on to since.

use std::cell::RefCell;

use super::lifecycle;
use crate::browser::tab::Attached;
use crate::cdp::{Event, text};

/// The newest document in a tab's main frame since a navigation: a script that moves the page
/// on while it is parsed ends that document before it reaches any later state.
pub(super) struct Newest<'a> {
    tab: &'a Attached,
    first: &'a str,
    /// The loader of the newest document seen, once the first one showed.
    now: RefCell<Option<String>>,
}

impl<'a> Newest<'a> {
    pub(super) fn since(tab: &'a Attached, first: &'a str) -> Self {
        let now = RefCell::default();
        Self { tab, first, now }
    }

    pub(super) fn loader(&self) -> String {
        let now = self.now.borrow();
        now.as_deref().unwrap_or(self.first).to_owned()
    }

    /// Whether an event says the newest document reached the lifecycle state `name`, given
    /// every event in the order it came.
    pub(super) fn reached(&self, name: &'a str) -> impl Fn(&Event) -> bool {
        move |event| {
            self.see(event);
            lifecycle(self.tab, name, &self.loader())(event)
        }
    }

    fn see(&self, event: &Event) {
        let main = event.method == "Page.frameNavigated"
            && event.session.as_deref() == Some(&self.tab.session)
            && text(&event.params, "/frame/id") == Some(&self.tab.id);
        let loader = text(&event.params, "/frame/loaderId").filter(|_| main);
        let mut now = self.now.borrow_mut();
        if let Some(loader) = loader.filter(|loader| now.is_some() || *loader == self.first) {
            *now = Some(loader.to_owned());
        }
    }
}

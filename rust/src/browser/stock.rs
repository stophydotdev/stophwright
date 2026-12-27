//! What the browser is told over DevTools: Chromium and Chrome neither hide that they are headless
//! nor block anything by themselves.

mod agent;
mod version;

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::browser::workers::Workers;
use crate::net::block::Blocker;
pub(crate) use agent::Agent;

/// Shared by every tab of one browser. The default tells a tab nothing.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stock {
    pub(crate) agent: Option<Arc<Agent>>,
    pub(crate) blocker: Option<Arc<Blocker>>,
    /// `None` for a browser another process may own, whose shared workers are left alone.
    pub(crate) workers: Option<Arc<Workers>>,
}

impl Stock {
    /// For the browser at `chrome`, which blocks what `blocker` says. It hides that it is headless,
    /// unless its version cannot be read or the browser does so itself.
    pub(crate) fn of(chrome: &Path, blocker: Option<Arc<Blocker>>) -> Self {
        let version = version::of(chrome).filter(|version| !version.hides_itself());
        Self {
            agent: version.map(|version| Arc::new(Agent::of(&version))),
            blocker,
            workers: None,
        }
    }

    /// The call that names the browser on one target, as `phone` where the context has one, with the
    /// languages it asks for pages in.
    pub(crate) fn named(
        &self,
        languages: Option<&str>,
        phone: Option<&Agent>,
    ) -> Option<(&'static str, Value)> {
        let agent = phone.or(self.agent.as_deref());
        let mut params = match agent {
            Some(agent) => agent.params(),
            None => json!({"userAgent": ""}),
        };
        if let (Some(languages), Some(fields)) = (languages, params.as_object_mut()) {
            fields.insert("acceptLanguage".to_owned(), languages.into());
        }
        let needed = languages.is_some() || agent.is_some();
        needed.then_some(("Emulation.setUserAgentOverride", params))
    }
}

//! What the browser is told over DevTools: Chromium and Chrome neither hide that they are headless
//! nor block anything by themselves.

mod agent;
mod version;

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::browser::Input;
use crate::browser::workers::Workers;
use crate::net::block::Blocker;
pub(crate) use agent::Agent;

/// Shared by every tab of one browser. The default tells a tab nothing.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stock {
    pub(crate) agent: Option<Arc<Agent>>,
    pub(crate) blocker: Option<Arc<Blocker>>,
    pub(crate) input: Input,
    /// `None` for a browser another process may own, whose shared workers are left alone.
    pub(crate) workers: Option<Arc<Workers>>,
}

impl Stock {
    /// For the browser at `chrome`, which blocks what `blocker` says. It hides that it is headless,
    /// unless its version cannot be read.
    pub(crate) fn of(chrome: &Path, blocker: Option<Arc<Blocker>>) -> Self {
        let version = version::of(chrome);
        Self {
            agent: version.map(|version| Arc::new(Agent::of(&version))),
            blocker,
            input: Input::default(),
            workers: None,
        }
    }

    /// The call that names the browser on one target, with the languages it asks for pages in.
    pub(crate) fn named(&self, languages: Option<&str>) -> Option<(&'static str, Value)> {
        let mut params = match &self.agent {
            Some(agent) => agent.params(),
            None => json!({"userAgent": ""}),
        };
        if let (Some(languages), Some(fields)) = (languages, params.as_object_mut()) {
            fields.insert("acceptLanguage".to_owned(), languages.into());
        }
        let needed = languages.is_some() || self.agent.is_some();
        needed.then_some(("Emulation.setUserAgentOverride", params))
    }
}

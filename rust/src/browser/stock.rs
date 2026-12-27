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
    pub(crate) cores: Option<u32>,
    /// `None` for a browser another process may own, whose shared workers are left alone.
    pub(crate) workers: Option<Arc<Workers>>,
}

impl Stock {
    /// For the browser at `chrome`, which blocks what `blocker` says. It hides that it is headless,
    /// unless its version cannot be read or the browser does so itself. With `google_chrome` it goes
    /// by that name, whichever Chromium it is.
    pub(crate) fn of(chrome: &Path, blocker: Option<Arc<Blocker>>, google_chrome: bool) -> Self {
        let mut version = version::of(chrome).filter(|version| !version.hides_itself());
        if let Some(version) = version.as_mut().filter(|_| google_chrome) {
            version.brand = "Google Chrome";
        }
        Self {
            agent: version.map(|version| Arc::new(Agent::of(&version))),
            blocker,
            cores: None,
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{Browser, Launch, testing};

    fn site(_: &str, _: u16) -> String {
        "<script>
        const look = () => navigator.userAgentData.getHighEntropyValues(['fullVersionList'])
            .then(told => [navigator.userAgentData.brands, told.fullVersionList]
                .map(list => list.map(({brand}) => brand).filter(name => /^(Google|Chromium)/.test(name)).sort())
                .concat(navigator.hardwareConcurrency));
        const thread = new Worker(URL.createObjectURL(new Blob([`(${look})().then(postMessage)`])));
        const seen = Promise.all([look(), new Promise(done => thread.onmessage = ({data}) => done(data))]);
        </script>"
            .to_owned()
    }

    #[test]
    fn chromium_shows_google_chromes_name_and_the_cores_asked_for_in_pages_and_workers() {
        let site = format!("http://127.0.0.1:{}/", testing::serve(site));
        let browser = Browser::launch(&Launch {
            google_chrome: true,
            cores: Some(7),
            ..Launch::default()
        })
        .unwrap();
        let mut page = browser.new_page().unwrap();
        page.goto(&site).unwrap();
        let names = json!(["Chromium", "Google Chrome"]);
        let seen = json!([[names, names, 7], [names, names, 7]]);
        assert_eq!(page.evaluate("seen").unwrap(), seen);
    }
}

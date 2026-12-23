//! Ending the service worker of the extension behind `chrome.runtime` on `google.com`, which
//! starts with every fresh profile, holds a renderer of its own and has nothing to do.

use std::time::Duration;

use serde_json::json;

use crate::cdp::Connection;
use crate::error::Result;

const START: Duration = Duration::from_secs(10);

/// The extension's worker. Its pages keep `chrome.runtime`: Chromium starts the worker again
/// when a page sends it a message.
const WORKER: &str = "chrome-extension://admccjkmockfdflocgggjfgdacdodkdf/background.js";

/// Settles once the worker activated. Chromium starts again a worker that ends before then.
const ACTIVATED: &str = "new Promise(done => {
    const look = () => self.serviceWorker.state === 'activated' && done(true);
    self.serviceWorker.addEventListener('statechange', look);
    look();
})";

/// Runs on a thread and a connection that serve no page, so the launch and its first page wait for
/// nothing. Gives up after [`START`] without a worker, and then the worker stays.
pub(super) fn end(connection: &mut Connection) {
    let discover = "Target.setDiscoverTargets";
    let workers = json!({"discover": true, "filter": [{"type": "service_worker"}]});
    let found = connection.call(discover, workers, None);
    found.and_then(|_| end_found(connection)).ok();
    let done = json!({"discover": false});
    connection.call(discover, done, None).ok();
}

fn end_found(connection: &mut Connection) -> Result<()> {
    let target = |event: &crate::cdp::Event| {
        let info = event.params.get("targetInfo")?;
        let ours = event.method == "Target.targetCreated" && info.get("url")? == WORKER;
        ours.then(|| info.get("targetId").cloned()).flatten()
    };
    let found = connection.wait_for(|event| target(event).is_some(), START, "the worker")?;
    let id = target(&found).unwrap_or_default();
    let session = connection.attach(id.as_str().unwrap_or_default())?;
    let activated = json!({"expression": ACTIVATED, "awaitPromise": true});
    connection.call("Runtime.evaluate", activated, Some(&session))?;
    connection.call("Target.closeTarget", json!({"targetId": id}), None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::WORKER;

    #[test]
    fn a_library_browser_starts_without_a_tab_and_soon_without_the_extensions_worker() {
        let browser = crate::browser::launch().unwrap();
        let mut connection = browser.connection.clone();
        let mut open = || {
            let every = json!({"filter": [{}]});
            let listed = connection.call("Target.getTargets", every, None).unwrap();
            listed.pointer("/targetInfos").unwrap().clone()
        };
        let named = |targets: &Value, field: &str, value: &str| {
            let targets = targets.as_array().unwrap();
            targets.iter().any(|target| target[field] == value)
        };
        assert!(!named(&open(), "type", "page"));
        let mut seen = false;
        let (limit, every) = (Duration::from_secs(20), Duration::from_millis(5));
        let ended = crate::poll::until(limit, every, || {
            let there = named(&open(), "url", WORKER);
            seen |= there;
            (seen && !there).then_some(())
        });
        assert!(ended.is_some(), "the worker started: {seen}");
    }
}

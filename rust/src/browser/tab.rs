//! Tabs: listing them, picking one by a short id, and attaching to it.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

use crate::cdp::{Connection, field};
use crate::error::Result;
use crate::poll;

/// How many characters of a tab's id a message shows.
const SHORT_ID: usize = 8;

/// A tab as Chromium lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Tab {
    #[serde(rename = "targetId")]
    pub id: String,
    pub url: String,
    pub title: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "browserContextId", default)]
    pub context: Option<String>,
    /// Whether any DevTools session is on it.
    #[serde(default)]
    pub attached: bool,
}

impl Tab {
    pub(crate) fn short_id(&self) -> &str {
        short(&self.id)
    }
}

pub(crate) fn short(id: &str) -> &str {
    id.get(..SHORT_ID).unwrap_or(id)
}

/// The open tabs in the browser context `id`, or in every context for `None`, in Chromium's
/// order.
pub(crate) fn list(connection: &mut Connection, id: Option<&str>) -> Result<Vec<Tab>> {
    let targets = connection.call_as("Target.getTargets", json!({}), None)?;
    Ok(pages(targets, id))
}

/// The tabs, iframes and workers of the browser context `id`.
pub(crate) fn targets(connection: &mut Connection, id: &str) -> Result<Vec<Tab>> {
    let mut targets: Targets = connection.call_as("Target.getTargets", json!({}), None)?;
    targets
        .tabs
        .retain(|target| target.context.as_deref() == Some(id));
    Ok(targets.tabs)
}

#[derive(Deserialize)]
struct Targets {
    #[serde(rename = "targetInfos")]
    tabs: Vec<Tab>,
}

fn pages(targets: Targets, id: Option<&str>) -> Vec<Tab> {
    let mut tabs = targets.tabs;
    tabs.retain(|tab| tab.kind == "page" && (id.is_none() || tab.context.as_deref() == id));
    tabs
}

/// A DevTools session on one tab, and the tab's id, which Chromium also gives the tab's main
/// frame.
#[derive(Clone)]
pub(crate) struct Attached {
    pub session: String,
    pub id: String,
}

/// Turns on `Page.lifecycleEvent`. Chromium first repeats the states the tab's documents
/// already reached, so only commands that wait for one turn it on.
pub(crate) fn watch_lifecycle(connection: &mut Connection, tab: &Attached) -> Result<()> {
    let on = json!({"enabled": true});
    connection.call("Page.setLifecycleEventsEnabled", on, Some(&tab.session))?;
    Ok(())
}

/// Opens a tab in the browser context `within`, or in the default one for `None`.
///
/// Chromium reads `newWindow: false` as a tab in a window the context has, which a new context
/// lacks, so it goes only when true.
pub(crate) fn create(
    connection: &mut Connection,
    url: &str,
    within: Option<&str>,
    window: bool,
) -> Result<Tab> {
    let mut params = json!({"url": url});
    if let Some(fields) = params.as_object_mut() {
        fields.extend(within.map(|context| ("browserContextId".to_owned(), context.into())));
        fields.extend(window.then(|| ("newWindow".to_owned(), true.into())));
    }
    let created = connection.call("Target.createTarget", params, None)?;
    let id = field(&created, "/targetId", "Target.createTarget")?;
    Ok(Tab {
        id,
        url: url.to_owned(),
        title: String::new(),
        kind: "page".to_owned(),
        context: within.map(str::to_owned),
        attached: false,
    })
}

/// Closes the tab, even once the deadline passed, and waits until Chromium no longer lists it.
pub(crate) fn close(connection: &mut Connection, tab: &Tab) -> Result<()> {
    const LIMIT: Duration = Duration::from_secs(5);
    let _limit = connection.spending(Instant::now() + LIMIT);
    connection.cleanup("Target.closeTarget", json!({"targetId": tab.id}), None)?;
    let what = format!("close tab {}", tab.short_id());
    let most = Duration::from_millis(5);
    poll::soon(LIMIT, most, &what, || {
        let open = list(connection, None)?.iter().any(|open| open.id == tab.id);
        Ok((!open).then_some(()))
    })
}

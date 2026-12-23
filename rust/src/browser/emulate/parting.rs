//! Closing one tab of a context that lives on. Tabs, iframes and workers of one site can share a
//! process, where the first to set a language and time zone holds them for all: when it goes, the
//! rest would show the browser's own.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Emulation, LOCALE, Overrides, Told, ZONE};
use crate::browser::tab::{self, Tab};
use crate::cdp::{Connection, Handling};
use crate::error::Result;

/// How long a tab may take to give them up. A hung one is closed all the same.
const RELEASE_WITHIN: Duration = Duration::from_secs(1);

/// What a tab started and holds, told the context's overrides until this drops.
pub(crate) struct Watching {
    pub(super) _handling: Handling,
    /// The tab's id.
    pub(super) tab: String,
    pub(super) of: Emulation,
}

impl Overrides {
    fn shared(&self) -> impl Iterator<Item = &(&'static str, Value)> {
        let shared = |method: &str| method == ZONE.0 || method == LOCALE.0;
        self.calls.iter().filter(move |(method, _)| shared(method))
    }

    /// Sets the language and time zone again on a tab about to close, where no other tab shares its process: its
    /// last scripts see what the first did. Chromium refuses a language that another target holds.
    fn claim_unshared(&self, connection: &mut Connection, session: &str) -> Result<()> {
        let named = |wanted: &str| self.shared().find(|(method, _)| *method == wanted).cloned();
        let Some((_, language)) = named(LOCALE.0) else {
            return Ok(());
        };
        connection.call(LOCALE.0, language, Some(session))?;
        if let Some((_, zone)) = named(ZONE.0) {
            connection.call(ZONE.0, zone, Some(session))?;
        }
        Ok(())
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.of.told().retain(|target| target.tab != self.tab);
    }
}

impl Watching {
    /// Hands the language and time zone that the tab and its children hold to the context's other
    /// tabs, and to `workers`, its shared ones.
    ///
    /// Documents take them first, as a worker that held them would end before its document.
    fn hand_over(&self, connection: &mut Connection, workers: &[&Tab]) -> Result<()> {
        let _limit = connection.spending(Instant::now() + RELEASE_WITHIN);
        let of = |own: bool, documents: bool| -> Vec<String> {
            let told = self.of.told();
            let wanted =
                |target: &&Told| (target.tab == self.tab) == own && target.document == documents;
            (told
                .iter()
                .filter(wanted)
                .map(|target| target.session.clone()))
            .collect()
        };
        let (own, others) = (of(true, true), of(false, true));
        let given_up = [ZONE, LOCALE].map(|(method, name)| (method, json!({name: ""})));
        connection.everywhere(&given_up, &of(true, false)).ok();
        connection.everywhere(&given_up, &own).ok();
        let again: Vec<_> = self.of.overrides.shared().cloned().collect();
        connection.everywhere(&again, &others).ok();
        connection.everywhere(&again, &of(false, false)).ok();
        for worker in workers {
            let session = connection.attach(&worker.id)?;
            connection.everywhere(&again, &[session]).ok();
        }
        for session in &own {
            self.of.overrides.claim_unshared(connection, session).ok();
        }
        Ok(())
    }
}

/// Closes `tab`, with `closing` where it is its context's last, and leaves the rest of the context
/// as it was told to look.
///
/// A service worker outlives the tab that told it by half a minute, and a shared one by a moment.
/// They are stopped too where no other tab tells them, and what needs one next starts it anew.
pub(crate) fn close(
    connection: &mut Connection,
    (tab, watching): (&Tab, Option<Watching>),
    closing: impl FnOnce(&mut Connection) -> Result<()>,
) -> Result<()> {
    let Some(watching) = watching else {
        return closing(connection);
    };
    let context = watching.of.context.clone();
    let open = tab::targets(connection, &context).unwrap_or_default();
    let other = |target: &Tab| target.kind == "page" && target.id != tab.id;
    if !open.iter().any(other) {
        stop(connection, open.iter()).ok();
        return closing(connection);
    }
    if watching.of.overrides.shared().next().is_some() {
        let shared = open.iter().filter(|target| target.kind == "shared_worker");
        let shared: Vec<_> = shared.collect();
        watching.hand_over(connection, &shared).ok();
    }
    tab::close(connection, tab)?;
    let left = tab::targets(connection, &context)?;
    stop(connection, left.iter().filter(|worker| !worker.attached))
}

/// Stops the workers among `targets` that no single tab owns, but for those of extensions.
fn stop<'t>(connection: &mut Connection, targets: impl Iterator<Item = &'t Tab>) -> Result<()> {
    let kinds = ["service_worker", "shared_worker"];
    let ours = |target: &&Tab| {
        kinds.contains(&target.kind.as_str()) && !target.url.starts_with("chrome-extension:")
    };
    for worker in targets.filter(ours) {
        let stop = json!({"targetId": worker.id});
        connection.cleanup("Target.closeTarget", stop, None)?;
    }
    Ok(())
}

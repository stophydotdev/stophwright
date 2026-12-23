//! A blank tab set up to load a page: attached, its events on and its context's overrides
//! set, so all that is left is to navigate. The context's first tab can be made ahead of the
//! read that uses it.

use std::time::Duration;

use serde_json::json;

use crate::browser::emulate::Emulation;
use crate::browser::tab::{self, Attached, Tab};
use crate::cdp::Connection;
use crate::error::Result;

/// A blank tab with page, lifecycle, crash and network events on.
#[derive(Clone)]
pub(crate) struct Ready {
    pub(crate) tab: Tab,
    pub(crate) attached: Attached,
}

impl Ready {
    /// The overrides in `emulation` hold from the first request the tab sends.
    pub(crate) fn open(
        connection: &mut Connection,
        within: &str,
        emulation: &Emulation,
    ) -> Result<Self> {
        let tab = tab::create(connection, "about:blank", Some(within), false)?;
        let attached = set_up(connection, &tab, emulation).inspect_err(|_| {
            tab::close(connection, &tab).ok();
        })?;
        Ok(Self { tab, attached })
    }

    pub(crate) fn answers(&self, connection: &mut Connection, limit: Duration) -> bool {
        let method = "Page.enable";
        let sent = connection.send(method, json!({}), Some(&self.attached.session));
        sent.is_ok_and(|sent| connection.reply(sent, method, limit).is_ok())
    }
}

/// One round trip sends the whole setup. An iframe or worker needs no overrides before the tab
/// loads a page, so nothing watches for one yet.
fn set_up(connection: &mut Connection, tab: &Tab, emulation: &Emulation) -> Result<Attached> {
    let session = connection.attach(&tab.id)?;
    let mut setup = vec![("Page.enable", json!({})), ("Inspector.enable", json!({}))];
    setup.extend(emulation.calls());
    setup.push(("Page.setLifecycleEventsEnabled", json!({"enabled": true})));
    setup.push(("Network.enable", json!({})));
    connection.pipeline(setup, Some(&session))?;
    Ok(Attached {
        session,
        id: tab.id.clone(),
    })
}

pub(crate) mod cookies;
pub(crate) mod sealed;
pub(crate) mod storage;

use std::fmt;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::browser::caps::too_large;
use crate::browser::tab;
use crate::cdp::Connection;
use crate::cdp::read::{self, SIZE};
use crate::error::{ErrorKind, Result};
use cookies::Cookie;
use storage::{Place, at_origin, origin_of};

/// A browser context's cookies and each origin's localStorage, in Playwright's `storageState`
/// format.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Every cookie of the context.
    pub cookies: Vec<Cookie>,
    /// The localStorage of each origin a tab of the context shows.
    #[serde(default)]
    pub origins: Vec<Origin>,
}

/// One origin's localStorage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// `scheme://host[:port]`.
    pub origin: String,
    /// Its items.
    #[serde(rename = "localStorage")]
    pub items: Vec<Item>,
}

/// One storage item. Reads DevTools' `[name, value]` pairs too.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// The item's key.
    pub name: String,
    /// Its value.
    pub value: String,
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Item")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

pub(crate) fn capture_capped(
    connection: &mut Connection,
    (context_id, within): (Option<&str>, Option<&str>),
    cap: Option<usize>,
) -> Result<State> {
    let cookies = cookies::all(connection, within)?;
    let mut origins: Vec<Origin> = Vec::new();
    for shown in tab::list(connection, context_id)? {
        let new = |origin: &String| origins.iter().all(|known| known.origin != *origin);
        let Some(origin) = origin_of(&shown.url).filter(new) else {
            continue;
        };
        let session = connection.attach(&shown.id)?;
        cap.map(|cap| within_cap(connection, (&session, &shown.id), &origin, cap))
            .transpose()?;
        let items = Place::new(&session, &origin).items(connection)?;
        if !items.is_empty() {
            origins.push(Origin { origin, items });
        }
    }
    Ok(State { cookies, origins })
}

fn within_cap(
    connection: &mut Connection,
    tab: (&str, &str),
    origin: &str,
    cap: usize,
) -> Result<()> {
    let measure = format!(
        "(() => {{ {SIZE} let held = 0; for (const [k, v] of Object.entries(localStorage)) \
         held += size(k, {cap}) + size(v, {cap}) + 6; return held; }})()"
    );
    let held = read::isolated(connection, tab, &measure)?;
    let held = held.as_u64().unwrap_or(u64::MAX);
    if held > u64::try_from(cap).unwrap_or(u64::MAX) {
        return Err(too_large(
            &format!("the localStorage of {origin}"),
            held,
            cap,
        ));
    }
    Ok(())
}

pub(crate) fn apply(
    connection: &mut Connection,
    (within, until): (Option<&str>, Instant),
    state: &State,
) -> Result<Vec<String>> {
    if !state.cookies.is_empty() {
        cookies::put(connection, within, &state.cookies)?;
    }
    let mut skipped = Vec::new();
    for saved in &state.origins {
        let origin = saved.origin.as_str();
        let write = |cdp: &mut Connection, session: &str| {
            let place = Place::new(session, origin);
            let mut items = saved.items.iter();
            items.try_for_each(|item| place.set(cdp, &item.name, &item.value))
        };
        let web = origin_of(origin).as_deref() == Some(origin);
        match web.then(|| at_origin(connection, (within, until), origin, write)) {
            Some(Ok(())) => {}
            Some(Err(failure)) if failure.code == ErrorKind::Timeout => return Err(failure),
            _ => skipped.push(origin.to_owned()),
        }
    }
    Ok(skipped)
}

/// The state a read left, with the localStorage of each origin the session held before and the read
/// did not show.
///
/// State is captured only of the pages shown, while the context held every origin's. The
/// origin of `shown` keeps only what the read found, so a store the page emptied stays empty.
pub(crate) fn carried(before: &[Origin], mut read: State, shown: &str) -> State {
    let shown = origin_of(shown);
    let kept = before.iter().filter(|old| {
        Some(old.origin.as_str()) != shown.as_deref()
            && read.origins.iter().all(|new| new.origin != old.origin)
    });
    let kept: Vec<Origin> = kept.cloned().collect();
    read.origins.extend(kept);
    read
}

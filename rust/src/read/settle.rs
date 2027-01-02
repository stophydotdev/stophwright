//! A page not readable yet once loaded, such as an app shell that fills itself in, gets a few
//! seconds more before the read takes it, until its network goes quiet. A page that may be a
//! challenge waits on the challenge check instead, which follows it until it clears.

use std::time::{Duration, Instant};

use super::requests::Requests;
use super::shot::{Shoot, Wanted, text_length};
use crate::browser::context::BrowserContext;
use crate::browser::navigate::{came_within, load_fired, reached_within};
use crate::browser::tab::Attached;
use crate::cdp::Connection;
use crate::cdp::read::isolated;
use crate::cdp::read::moved_on;
use crate::error::{Error, ErrorKind, Result};

/// How long an unsettled page may take past the first read of it.
const SETTLE_FOR: Duration = Duration::from_secs(4);

/// How soon a hollow page is looked at again the first time, then twice as long each time.
const FIRST_RECHECK: Duration = Duration::from_millis(50);

const RECHECK: Duration = Duration::from_millis(250);

/// The fewest characters of text a page's body needs to count as filled in.
pub(super) const HOLLOW: u64 = 200;

/// [`HOLLOW`] for a page that runs scripts from files or asks for data: its menu, a cookie
/// notice and a spinner alone can pass that.
pub(super) const THIN: u64 = 700;

/// The fewest characters a page that runs scripts must show for a quiet network alone to end
/// the wait. An app still starting shows no more than its name and "Loading", and its scripts
/// can work for seconds without a request.
const BLANK: u64 = 50;

/// How long a quiet page may show less than [`BLANK`] when it has a script but was seen to ask for
/// nothing: a timer may still fill it, and a page that stays this empty is rare.
const INLINE_FOR: Duration = Duration::from_secs(2);

pub(super) struct Waiting<'a> {
    pub(super) ends: Instant,
    pub(super) wanted: Wanted,
    pub(super) requests: &'a Requests,
    /// The loader of the document the tab landed on.
    pub(super) loader: Option<&'a str>,
    /// Whether the load event of the document it shows came.
    pub(super) load_came: bool,
    pub(super) enough: u64,
}

impl BrowserContext<'_> {
    /// Looks at the page's text, at growing pauses, until it holds `enough` characters or its
    /// network went quiet, for at most [`SETTLE_FOR`], and reads the page once.
    ///
    /// It waits for the load event first, unless that of its document already came: a page that
    /// moved on to another document sends only that one's. A page a script sends on to another
    /// address gets [`SETTLE_FOR`] again there, so a slow chain of them is followed to its end, for
    /// at most half of what the deadline leaves. Chromium's `networkIdle` tells an app shell still
    /// fetching its data from a small page, unless the page runs scripts and shows under [`BLANK`],
    /// for at most [`INLINE_FOR`] when it was not seen to ask for any.
    pub(super) fn settle(
        &self,
        connection: &mut Connection,
        tab: &Attached,
        waiting: &Waiting<'_>,
    ) -> Result<Shoot> {
        let began = Instant::now();
        let left = || waiting.requests.patience(SETTLE_FOR, (began, waiting.ends));
        if waiting.loader.is_some() && !waiting.load_came {
            came_within(connection, load_fired(tab), left(), "load")?;
        }
        let active = waiting.requests.active();
        let inline = !active && has_script(connection, tab)?;
        let least = |quiet| match (left().is_zero(), quiet) {
            (true, _) => 0,
            (false, true) if active || inline && began.elapsed() < INLINE_FOR => BLANK,
            (false, true) => 0,
            (false, false) => waiting.enough,
        };
        let mut quiet = waiting.loader.is_none();
        let mut shown = waiting.requests.moved_to();
        let mut pause = FIRST_RECHECK;
        let mut found = self.filled(connection, tab, (waiting, least(quiet)))?;
        while found.is_none() {
            let newest = waiting.requests.moved_to();
            quiet &= newest == shown;
            shown = newest;
            let loader = shown.as_deref().or(waiting.loader).unwrap_or_default();
            let wait = pause.min(left());
            quiet |= reached_within(connection, tab, ("networkIdle", loader), wait)?;
            pause = (pause * 2).min(RECHECK);
            found = self.filled(connection, tab, (waiting, least(quiet)))?;
        }
        found.ok_or_else(|| Error::new(ErrorKind::Protocol, "the page has no document"))
    }

    /// The page read, once it shows at `least` that many characters both by a cheap look at its
    /// text and by the read itself.
    fn filled(
        &self,
        connection: &mut Connection,
        tab: &Attached,
        (waiting, least): (&Waiting<'_>, u64),
    ) -> Result<Option<Shoot>> {
        if least > 0 && text_held(connection, tab)? < least {
            return Ok(None);
        }
        let asked = (waiting.wanted, waiting.requests, waiting.ends);
        let shot = self.shoot(connection, tab, asked)?;
        Ok(Some(shot).filter(|shot| shot.0.length >= least))
    }
}

/// A page that moves on as it is asked has one, as far as anyone can tell.
fn has_script(connection: &mut Connection, tab: &Attached) -> Result<bool> {
    let expression = "document.querySelector('script') !== null";
    match isolated(connection, (&tab.session, &tab.id), expression) {
        Err(failure) if moved_on(&failure) => Ok(true),
        found => Ok(found?.as_bool().unwrap_or(true)),
    }
}

/// How much text the page shows, up to [`THIN`] characters. A page that moves on as it is asked
/// shows nothing yet.
fn text_held(connection: &mut Connection, tab: &Attached) -> Result<u64> {
    let expression = format!("(() => {{ {} return text(); }})()", text_length());
    match isolated(connection, (&tab.session, &tab.id), &expression) {
        Err(failure) if moved_on(&failure) => Ok(0),
        length => Ok(length?.as_u64().unwrap_or(THIN)),
    }
}

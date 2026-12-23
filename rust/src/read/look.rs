//! Taking a page once it has nothing left to wait for: no bot challenge that may clear, no
//! data on its way, and more than a shell of text.

use std::time::{Duration, Instant};

use serde_json::Value;

use super::requests::Requests;
use super::settle::Waiting;
use super::shot::{Shoot, Shot, Wanted};
use super::{LOAD_AFTER_PARSED, Until};
use crate::browser::context::BrowserContext;
use crate::browser::navigate::{self, Navigated};
use crate::browser::tab::Attached;
use crate::cdp::Connection;
use crate::error::Result;
use crate::net::challenge::{self, Challenge};
use crate::state::cookies::Cookie;

/// The longest a read waits past the parsed document for what the page asked for.
const REST_WITHIN: Duration = Duration::from_secs(3);

/// The page taken, the context's cookies when asked, and the challenge it showed.
type Taken = (Shot, Option<Vec<Cookie>>, Option<Challenge>);

pub(super) struct Look<'a> {
    pub(super) context: &'a BrowserContext<'a>,
    pub(super) connection: &'a mut Connection,
    pub(super) attached: &'a Attached,
    pub(super) requests: Requests,
    pub(super) ends: Instant,
    pub(super) wanted: Wanted,
    /// Until when the page may go on asking for more, once it was first waited on.
    pub(super) resting: Option<Instant>,
}

impl Look<'_> {
    pub(super) fn taken(&mut self, navigated: Navigated) -> Result<Taken> {
        let Navigated {
            response,
            loader,
            loaded: mut load_came,
            ..
        } = navigated;
        if !shows("", response.as_ref()) {
            self.rest()?;
        }
        let mut taken = self.shoot()?;
        let early = self.wanted.until == Until::Parsed && !load_came;
        let challenged = |(shot, _): &Shoot| shot.gated || shows(&shot.title, response.as_ref());
        if let Some(loader) = loader.as_deref().filter(|_| early && challenged(&taken)) {
            let within = self.left().min(LOAD_AFTER_PARSED);
            let load = ("load", loader);
            load_came = navigate::reached_within(self.connection, self.attached, load, within)?;
            taken = self.shoot()?;
        }
        let mut found = None;
        if challenged(&taken) {
            found = self.challenge(response)?;
            taken = self.shoot()?;
        }
        if found.as_ref().is_none_or(|shown| shown.cleared) {
            taken = self.filled_in(taken, (loader.as_deref(), load_came))?;
        }
        let (shot, cookies) = taken;
        Ok((shot, cookies, found))
    }

    /// The challenge the page shows, once it cleared or will not. The page past one that cleared
    /// then gets to rest as any other.
    fn challenge(&mut self, response: Option<Value>) -> Result<Option<Challenge>> {
        let wait = self.left().min(self.context.challenge_wait);
        let landed = challenge::landed_shown(self.connection, self.attached, response, wait)?;
        let found = landed.map(|(shown, _)| shown);
        if found.as_ref().is_none_or(|shown| shown.cleared) {
            self.resting = None;
            self.rest()?;
        }
        Ok(found)
    }

    /// The page once its own requests are done and it holds more than a shell. `document` is its
    /// loader and whether its load event came.
    fn filled_in(&mut self, shoot: Shoot, document: (Option<&str>, bool)) -> Result<Shoot> {
        let rested = self.rested(shoot)?;
        let enough = self.enough();
        if rested.0.length >= enough {
            return Ok(rested);
        }
        let waiting = Waiting {
            ends: self.ends,
            wanted: self.wanted,
            requests: &self.requests,
            loader: document.0,
            load_came: document.1 && self.requests.moved_to().is_none(),
            enough,
        };
        let filled = self
            .context
            .settle(self.connection, self.attached, &waiting)?;
        self.rested(filled)
    }

    /// `shoot`, or a new one when the page had reason to change since.
    fn rested(&mut self, shoot: Shoot) -> Result<Shoot> {
        if self.rest()? {
            self.shoot()
        } else {
            Ok(shoot)
        }
    }

    /// Waits while the page has reason to change, and says whether it did. Never takes more than
    /// half of what the deadline leaves, so a read that could be had in time still is, however
    /// often it is called.
    fn rest(&mut self) -> Result<bool> {
        if self.wanted.until == Until::Parsed {
            return Ok(false);
        }
        let last = Instant::now() + REST_WITHIN.min(self.left() / 2);
        let last = *self.resting.get_or_insert(last);
        let mut waited = false;
        while let Some(rests) = self.requests.rests(REST_WITHIN)
            && Instant::now() < last
        {
            let sooner = || self.requests.rests(REST_WITHIN) < Some(rests);
            let left = rests.min(last).saturating_duration_since(Instant::now());
            self.connection
                .read_until(left, "what the page asked for", sooner)?;
            waited = true;
        }
        Ok(waited)
    }

    fn enough(&self) -> u64 {
        if self.wanted.until == Until::Load && self.requests.active() {
            super::settle::THIN
        } else {
            super::settle::HOLLOW
        }
    }

    fn left(&self) -> Duration {
        self.ends.saturating_duration_since(Instant::now())
    }

    fn shoot(&mut self) -> Result<Shoot> {
        self.context.shoot(
            self.connection,
            self.attached,
            (self.wanted, &self.requests, self.ends),
        )
    }
}

/// With no response to judge by, any page may be a challenge.
fn shows(title: &str, response: Option<&Value>) -> bool {
    response.is_none_or(|response| challenge::may_show(title, response))
}

#[cfg(test)]
mod tests;

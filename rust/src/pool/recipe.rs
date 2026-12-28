//! Making a pooled context from its [`PageOptions`]: two reads with the same ones can each take
//! the next context made from them, whichever comes first.

use std::sync::Arc;
use std::time::Instant;

use super::PageOptions;
use crate::browser::{Browser, BrowserContext, Context};
use crate::error::Result;
use crate::net::proxy::{locale, timezone};
use crate::pool::Read;

impl PageOptions {
    pub(super) fn of(read: &Read) -> Self {
        let country = read.country.as_deref().map(str::to_ascii_uppercase);
        let zone = country.as_deref().and_then(timezone).map(str::to_owned);
        let context = Context {
            proxy: read.proxy.clone(),
            timezone: read.timezone.clone().or(zone),
            locale: read
                .locale
                .clone()
                .or_else(|| country.as_deref().map(locale)),
            viewport: read.viewport,
            no_geo: read.no_geo,
            ..Context::default()
        };
        let filter = read.filter.clone();
        Self { context, filter }
    }

    /// Two filters that ask a function are the same only when it is the same function.
    pub(super) fn makes(&self, other: &Self) -> bool {
        let asked = match (&self.filter.allow, &other.filter.allow) {
            (None, None) => true,
            (Some(ours), Some(theirs)) => Arc::ptr_eq(ours, theirs),
            _ => false,
        };
        #[cfg(test)]
        let asked = asked && self.filter.public_too == other.filter.public_too;
        asked
            && self.filter.public_only == other.filter.public_only
            && self.filter.name_to_proxy == other.filter.name_to_proxy
            && self.filter.split == other.filter.split
            && self.context == other.context
    }

    /// The context refuses every download.
    pub(super) fn open<'b>(
        &self,
        browser: &'b Browser,
        until: Instant,
    ) -> Result<BrowserContext<'b>> {
        let left = until.saturating_duration_since(Instant::now());
        let made = browser.context_guarded(self.context.clone(), left, self.filter.guard()?)?;
        made.deny_downloads()?;
        Ok(made)
    }
}

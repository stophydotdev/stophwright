//! Sessions with nothing kept between commands: each command wakes the parked session on any
//! of the pool's browsers, does its read, and parks it again as bytes for the caller to keep,
//! so the machine that served it can stop, and the next command can go to another.

#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use super::{Filter, PageOptions, Pool, loadable};
use crate::browser::BrowserContext;
use crate::error::{Error, ErrorKind, Result};
use crate::pool::Read;
use crate::read::Loaded;
use crate::session::Parked;
use crate::state::carried;

impl Pool {
    /// Wakes `parked` on one of the pool's browsers, reads `url`, or the page it showed when
    /// `None`, and parks it again, all within `deadline`.
    ///
    /// Returns the page and the session's new parked form, its cookies and localStorage as the read
    /// left them. The context refuses downloads, and the connections `filter` refuses.
    ///
    /// # Errors
    /// Returns `busy` at once when the machine has no CPU slot or memory for the wake, for the
    /// caller to send it to another machine as an HTTP 503; `usage` when there is no page to read;
    /// and as [`Pool::read`] otherwise.
    #[expect(
        clippy::too_many_arguments,
        reason = "a wake names its session, page, deadline and filter, as a read does"
    )]
    pub fn resume(
        &self,
        parked: &Parked,
        url: Option<&str>,
        deadline: Duration,
        filter: &Filter,
    ) -> Result<(Loaded, Parked)> {
        let nowhere = || Error::new(ErrorKind::Usage, "the session has no page to read yet");
        let url = url.or(parked.url.as_deref()).ok_or_else(nowhere)?;
        loadable(url, filter.checks())?;
        let read = Read {
            deadline,
            ..Read::default()
        };
        let options = PageOptions {
            context: parked.context.clone(),
            filter: filter.clone(),
        };
        self.on_browser(&read, (true, &options), |context, until| {
            (wake(&context, parked, url, until), context.close_later())
        })
    }
}

fn wake(
    context: &BrowserContext<'_>,
    parked: &Parked,
    url: &str,
    until: Instant,
) -> Result<(Loaded, Parked)> {
    context.load_state_until(&parked.state, until)?;
    let left = until.saturating_duration_since(Instant::now());
    let (page, state) = context.read_with(url, left, true)?;
    let state = carried(&parked.state.origins, state.unwrap_or_default(), &page.url);
    let next = Parked {
        context: parked.context.clone(),
        state,
        url: Some(page.url.clone()),
    };
    Ok((page, next))
}

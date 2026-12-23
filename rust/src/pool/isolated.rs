//! A page for one caller at a time: a fresh context on a pooled browser, made, used and
//! closed within one deadline, so no caller sees another's cookies, storage or proxy.

use std::time::Duration;

use super::{Filter, Pool, Read};
use crate::browser::{BrowserContext, Context, Page};
use crate::error::Result;

/// How [`Pool::with_page`] makes its page's context, and what the page may reach.
#[derive(Debug, Clone, Default)]
pub struct PageOptions {
    /// The context's proxy, time zone and language.
    pub context: Context,
    /// Which connections the page may open. When it checks anything, [`Page::goto`] takes
    /// only `http` and `https` addresses.
    pub filter: Filter,
}

impl Pool {
    /// Runs `work` on a blank page in a fresh context of its own on a pooled browser, then closes
    /// the context, whatever `work` returned.
    ///
    /// The context refuses every download, and the connections `options.filter` refuses. All of it,
    /// the wait for memory and a browser included, ends by `deadline`: every call `work` makes on
    /// the page spends it too. It returns without waiting for the context to close, and the place
    /// on the browser is free again only once it did.
    ///
    /// # Errors
    /// Returns an error if the deadline passes before memory or a browser is free, the context
    /// cannot be made, or `work` fails.
    pub fn with_page<T>(
        &self,
        deadline: Duration,
        options: &PageOptions,
        work: impl FnOnce(&mut Page<'_>) -> Result<T>,
    ) -> Result<T> {
        let read = Read {
            deadline,
            ..Read::default()
        };
        let web_only = options.filter.checks();
        self.on_browser(&read, (false, options), |context, _| {
            let done = run(&context, web_only, work);
            (done, context.close_later())
        })
    }
}

fn run<T>(
    context: &BrowserContext<'_>,
    web_only: bool,
    work: impl FnOnce(&mut Page<'_>) -> Result<T>,
) -> Result<T> {
    context.browser.connection.doing("opening the page");
    let mut page = context.new_page()?;
    page.close_with_context();
    page.guard();
    page.web_only = web_only;
    work(&mut page)
}

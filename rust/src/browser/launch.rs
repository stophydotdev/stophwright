//! What a library caller asks a browser to start with.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::error::{Error, ErrorKind, Result};
use crate::net::block::{self, Blocked};
use crate::net::proxy::{self, Upstream};
use crate::process::Options;

/// How to start a browser. `Launch::default()` starts the installed Chromium, headless.
#[derive(Clone, Default)]
pub struct Launch {
    /// The browser to start: Chromium or Google Chrome. The one `STOPHWRIGHT_CHROME`
    /// names, else the Chromium `stophwright install` downloads, when `None`. Microsoft Edge starts
    /// too, but says that it is headless.
    pub chrome: Option<PathBuf>,
    /// Has Chromium say it is Google Chrome of the same version, in headers, pages and workers. Some
    /// sites refuse Chromium by its name. Nothing else about the browser changes.
    pub google_chrome: bool,
    /// How many processor cores pages and workers see. The machine's own when `None`.
    pub cores: Option<u32>,
    /// The language the browser reports, such as `de-DE`: `navigator.language`, Intl formats
    /// and `Accept-Language`.
    pub locale: Option<String>,
    /// The IANA time zone the browser reports, such as `America/New_York`.
    pub timezone: Option<String>,
    /// The proxy for the whole browser: `http://user:pass@host:port`, or the same with `https://`
    /// or `socks5://`, login optional. With `https://` the login travels inside TLS. Set `timezone` and `locale` to match its
    /// exit; only a [`crate::Context`] looks them up. A [`crate::Pool`] refuses it, as each of
    /// its reads takes a proxy of its own.
    pub proxy: Option<String>,
    /// The folder to keep the profile in, with its cookies and storage, made when missing. One
    /// browser uses it at a time, so a [`crate::Pool`] refuses it. A fresh profile is made and
    /// removed when `None`.
    pub profile: Option<PathBuf>,
    /// What every page of the browser blocks.
    pub block: Vec<Blocked>,
    /// How much memory one renderer may hold while a read runs. A renderer past it is killed
    /// and the read fails.
    pub memory: Option<u64>,
    /// Folders of unpacked extensions, each loaded before the first page opens and in every context.
    /// Google Chrome refuses them; Chromium takes them.
    pub extensions: Vec<PathBuf>,
    /// More Chromium switches, such as `--renderer-process-limit=4`, after this crate's own.
    pub args: Vec<String>,
}

impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launch")
            .field("chrome", &self.chrome)
            .field("google_chrome", &self.google_chrome)
            .field("cores", &self.cores)
            .field("locale", &self.locale)
            .field("timezone", &self.timezone)
            .field("proxy", &self.proxy.as_deref().map(proxy::shown))
            .field("profile", &self.profile)
            .field("block", &self.block)
            .field("memory", &self.memory)
            .field("extensions", &self.extensions)
            .field("args", &self.args)
            .finish_non_exhaustive()
    }
}

impl Launch {
    /// Checks the proxy and compiles the blocking engine, which may fetch its lists.
    pub(crate) fn options(&self) -> Result<Options> {
        let proxy = self.proxy.as_deref().map(Upstream::parse).transpose();
        Ok(Options {
            launch: self.clone(),
            proxy: proxy.map_err(|error| Error::new(ErrorKind::Usage, error))?,
            block: block::compile(&self.block)?.map(Arc::new),
        })
    }
}

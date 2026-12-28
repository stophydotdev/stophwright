#![doc = include_str!("../README.md")]

mod browser;
mod capped;
mod cdp;
mod error;
mod home;
mod net;
mod poll;
mod pool;
mod process;
mod read;
mod session;
mod state;
#[cfg(test)]
mod testing;

#[cfg(test)]
use tokio as _;

pub use browser::{
    Browser, BrowserContext, Caps, Context, Launch, Page, Response, Viewport, launch,
};
pub use error::{Error, ErrorKind};
pub use net::block::Blocked;
pub use net::challenge::Challenge;
pub use net::proxy::{Allow, Bytes};
pub use pool::{
    Admission, Admitted, Filter, Outcome, PageOptions, Pool, Read, Settings, Sizing, Split, Status,
};
pub use read::{Loaded, Until};
pub use session::{Parked, Session};
pub use state::cookies::Cookie;
pub use state::{Item, Origin, State};

/// The filter lists the ad and tracker presets of [`Blocked`] use, kept in the cache.
pub mod lists {
    pub use crate::net::lists::{FilterList, status, update};
}

/// Downloads the Chromium this version drives, Google's Chrome for Testing, unless it is
/// installed, and returns its path.
///
/// Call it once where the service is built or deployed, or on start. Nothing else in this crate
/// downloads a browser.
///
/// # Errors
/// Returns `install` if no browser is built for this machine or the download fails, or `io` if the
/// cache cannot be written.
#[cfg(feature = "install")]
pub fn install() -> Result<std::path::PathBuf, Error> {
    browser::chromium::install()
}

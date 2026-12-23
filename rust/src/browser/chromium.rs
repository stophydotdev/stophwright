//! The Chromium this crate drives unless told otherwise: Google's own Chrome for Testing build.

#[cfg(feature = "install")]
mod download;

use std::env;
use std::path::PathBuf;

use crate::error::{Error, ErrorKind, Result};
#[cfg(feature = "install")]
pub(crate) use download::install;

/// The version [`crate::install`] downloads.
pub(crate) const VERSION: &str = "159.0.8154.112";

const EXECUTABLE: &str = if cfg!(target_os = "macos") {
    "Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
} else {
    "chrome"
};

/// The browser `STOPHWRIGHT_CHROME` names, else the installed one.
pub(crate) fn locate() -> Result<PathBuf> {
    let named = env::var_os("STOPHWRIGHT_CHROME").filter(|named| !named.is_empty());
    if let Some(chrome) = named {
        return Ok(chrome.into());
    }
    let chrome = folder()?.join(EXECUTABLE);
    if chrome.is_file() {
        return Ok(chrome);
    }
    let message = format!(
        "no browser at {}. `stophwright install` installs it, as does `stophwright::install()` \
         with the feature `install`",
        chrome.display()
    );
    Err(Error::new(ErrorKind::Launch, message))
}

fn folder() -> Result<PathBuf> {
    let name = format!("chromium-{VERSION}");
    Ok(crate::home::cache_dir()?.join(name))
}

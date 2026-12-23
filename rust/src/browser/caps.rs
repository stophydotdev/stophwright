//! What one read may carry out of the browser, so a hostile page cannot grow this process.
//! Each cap is checked in the page, before anything is sent: past it, the read fails with
//! `too_large` and nothing larger crosses DevTools.

use crate::error::{Error, ErrorKind};

/// The most a read carries out of the browser, each measured in the bytes DevTools sends for
/// it, where a non-ASCII character takes six, and in an isolated world the page's scripts
/// cannot change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    /// The largest DevTools message accepted, in bytes. Past it the connection fails with
    /// `too_large` without reading the message. A page can send one that large on purpose, which
    /// ends every page of its [`crate::Browser`] but only one read of a [`crate::Pool`], so open
    /// pages that strangers choose with a pool.
    pub message: usize,
    /// The most HTML a read carries.
    pub html: usize,
    /// The most text [`crate::Page::text`] carries.
    pub text: usize,
    /// The most of one origin's localStorage, keys and values together, a read carries.
    pub storage: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            message: 16 << 20,
            html: 12 << 20,
            text: 4 << 20,
            storage: 1 << 20,
        }
    }
}

pub(crate) fn too_large(what: &str, length: u64, cap: usize) -> Error {
    let message = format!("{what} takes at least {length} bytes, past the cap of {cap}");
    Error::maybe_ran(ErrorKind::TooLarge, message)
}

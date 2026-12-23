use std::fmt;
use std::path::Path;
use std::time::{Duration, Instant};

macro_rules! kinds {
    ($($kind:ident $name:literal $what:literal)*) => {
        /// What kind of thing went wrong, to match on. More kinds may come.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum ErrorKind {
            $(#[doc = $what] $kind,)*
        }

        impl ErrorKind {
            /// Its name in logs and metrics, such as `timeout`. A kind never changes its name.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$kind => $name,)*
                }
            }
        }
    };
}

kinds! {
    Usage "usage" "The request is wrong: a bad address, selector, setting or script. Retrying cannot help."
    Busy "busy" "This machine is full. Retry on another, as an HTTP 503 tells a load balancer to."
    Timeout "timeout" "The deadline passed first."
    Navigation "navigation" "The page's address could not be loaded: no such host, a refused connection, a bad certificate."
    Refused "refused" "The [`crate::Filter`] does not let the page go to its address, or to one it was redirected to."
    Proxy "proxy" "The proxy refused, or its exit could not be looked up."
    TooLarge "too_large" "The page holds more than [`crate::Caps`] lets a read carry."
    Crashed "crashed" "The page's renderer crashed or its tab closed. The browser goes on."
    Limit "limit" "A renderer grew past [`crate::Launch::memory`] and was killed."
    NotFound "not_found" "No element matches the selector."
    Hidden "hidden" "The element has no size on the page, so nothing can click it."
    Connection "connection" "The browser is gone, or cannot be reached."
    Protocol "protocol" "The browser gave an answer this crate cannot use."
    Launch "launch" "No browser is installed, or it could not start."
    Install "install" "The browser could not be downloaded."
    Lists "lists" "The filter lists that ad and tracker blocking uses could not be fetched."
    WrongKey "wrong_key" "The key does not open the sealed bytes."
    Io "io" "A file could not be read or written."
}

/// Why a call failed: its [`ErrorKind`] to match on, and a message for people.
#[derive(Debug)]
pub struct Error {
    pub(crate) code: ErrorKind,
    pub(crate) ran: bool,
    pub(crate) message: String,
}

pub(crate) type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn new(code: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            code,
            ran: false,
            message: message.into(),
        }
    }

    pub(crate) fn io(path: &Path, error: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Io, format!("{}: {error}", path.display()))
    }

    pub(crate) fn maybe_ran(code: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            ran: true,
            ..Self::new(code, message)
        }
    }

    /// What kind of failure it is, to match on.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.code
    }

    /// Whether the page may have taken the action before it failed, such as a click that timed
    /// out: look at the page before repeating one that must not happen twice.
    #[must_use]
    pub const fn may_have_run(&self) -> bool {
        self.ran
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.name(), self.message)
    }
}

impl std::error::Error for Error {}

/// The instant `after` from now, or a `usage` failure for a deadline too far off to name, such
/// as `Duration::MAX`, which plain addition would panic on.
pub(crate) fn deadline_after(after: Duration) -> Result<Instant> {
    let far = || {
        let message = format!("a deadline of {after:?} is too far off");
        Error::new(ErrorKind::Usage, message)
    };
    Instant::now().checked_add(after).ok_or_else(far)
}

#[cfg(test)]
mod tests {
    use super::{Error, ErrorKind};

    #[test]
    fn an_error_says_its_kind_and_whether_the_page_may_have_changed() {
        let late = Error::maybe_ran(ErrorKind::Timeout, "click #buy");
        assert_eq!(late.to_string(), "timeout: click #buy");
        assert!(late.may_have_run() && late.kind() == ErrorKind::Timeout);
        assert!(!Error::new(ErrorKind::Busy, "full").may_have_run());
    }
}

//! A parked session as bytes the caller stores anywhere, so it wakes on any machine or pool.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::browser::Context;
use crate::error::{Error, ErrorKind, Result};
use crate::state::State;
use crate::state::sealed::{self, Key};

/// What a sealed parked session is for, authenticated with it, so no other sealed bytes open
/// as one.
const PURPOSE: &str = "stophwright.parked";

/// Everything a parked session is: the settings its context is made with, its cookies and
/// localStorage, and the page it showed. Nothing of it stays in the process that parked it.
///
/// It is a secret: it holds the session's cookies and localStorage, which log in as the
/// session's user, and the proxy's login. Keep its bytes only in storage that is trusted and
/// authenticated, and prefer [`Parked::to_sealed_bytes`], encrypted with a key the caller
/// keeps elsewhere. Its `Debug` shows only its shape, so logs never hold it.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Parked {
    /// The settings a context for it is made with.
    pub context: Context,
    /// Its cookies and localStorage.
    pub state: State,
    /// The page it showed, loaded again when it wakes; `None` before its first read.
    pub url: Option<String>,
}

impl Parked {
    /// A session that has read nothing yet, made with `context`.
    #[must_use]
    pub fn new(context: Context) -> Self {
        Self {
            context,
            ..Self::default()
        }
    }

    /// The parked session as plain JSON bytes, for the caller to keep in trusted, authenticated
    /// storage. [`Parked::to_sealed_bytes`] encrypts them.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// A parked session from [`Parked::to_bytes`].
    ///
    /// # Errors
    /// Returns a `usage` error if the bytes are not a parked session.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes)
            .map_err(|error| Error::new(ErrorKind::Usage, format!("not a parked session: {error}")))
    }

    /// The parked session encrypted with XChaCha20-Poly1305 under `key`, 32 bytes the caller
    /// keeps apart from where the parked bytes go.
    ///
    /// # Errors
    /// Returns an error if the system gives no randomness for the nonce.
    pub fn to_sealed_bytes(&self, key: &[u8; 32]) -> Result<Vec<u8>> {
        sealed::seal(&Key::from_bytes(*key), PURPOSE, &self.to_bytes())
    }

    /// A parked session from [`Parked::to_sealed_bytes`] and the same `key`.
    ///
    /// # Errors
    /// Returns an error if the bytes are not sealed, `key` does not open them, or they are not
    /// a parked session.
    pub fn from_sealed_bytes(bytes: &[u8], key: &[u8; 32]) -> Result<Self> {
        if !sealed::is_sealed(bytes) {
            return Err(Error::new(
                ErrorKind::Usage,
                "these parked bytes are not sealed",
            ));
        }
        let key = Key::from_bytes(*key);
        Self::from_bytes(&sealed::unseal(&key, PURPOSE, bytes.to_vec())?)
    }
}

impl fmt::Debug for Parked {
    /// The shape only, as the rest is secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Parked")
            .field("cookies", &self.state.cookies.len())
            .field("origins", &self.state.origins.len())
            .field("url", &self.url.is_some())
            .field("proxy", &self.context.proxy.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::Parked;
    use crate::browser::Context;
    use crate::state::cookies::Cookie;

    #[test]
    fn parked_bytes_seal_under_a_key_and_debug_shows_no_secret() {
        let mut parked = Parked::new(Context {
            proxy: Some("http://user:hunter2@proxy.test:8080".to_owned()),
            ..Context::default()
        });
        parked.url = Some("https://shop.test/account?token=abc".to_owned());
        parked.state.cookies = serde_json::from_str::<Vec<Cookie>>(
            r#"[{"name":"sid","value":"s3cret","domain":"shop.test","path":"/","expires":-1,"httpOnly":true,"secure":true,"sameSite":"Lax"}]"#,
        )
        .unwrap();
        let shown = format!("{parked:?}");
        for secret in ["hunter2", "s3cret", "token=abc"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        let key = [7; 32];
        let sealed = parked.to_sealed_bytes(&key).unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("s3cret"));
        assert_eq!(Parked::from_sealed_bytes(&sealed, &key).unwrap(), parked);
        Parked::from_sealed_bytes(&sealed, &[8; 32]).unwrap_err();
        Parked::from_sealed_bytes(&parked.to_bytes(), &key).unwrap_err();
    }
}

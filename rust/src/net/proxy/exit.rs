//! Matching the browser to its proxy's exit: time zone and language.

use std::collections::HashMap;
use std::fs::{self, DirBuilder};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::Upstream;
use crate::error::{Error, ErrorKind, Result};

const MAX_MEMORY_EXITS: usize = 512;

static MEMORY_EXITS: LazyLock<Mutex<HashMap<u64, (Instant, Exit)>>> = LazyLock::new(Mutex::default);

/// `GeoJS` answers with the IANA time zone and ISO country of the address that asks. It is
/// free, needs no key, sets no rate limit and serves only HTTPS, so the proxy can neither
/// read nor change the answer.
const GEOJS: &str = "https://get.geojs.io/v1/ip/geo.json";

/// How long an exit is reused for the same proxy and login. Rotating proxies keep a sticky
/// exit about this long, and usually name the session in the user name.
const REUSE_FOR: Duration = Duration::from_mins(30);

/// Where the proxy's traffic reaches the internet, as `GeoJS` names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Exit {
    pub timezone: String,
    pub country_code: String,
}

pub(crate) struct Lookup {
    pub endpoint: String,
    pub cache: Option<PathBuf>,
}

impl Lookup {
    /// The host and port the lookup asks, for a guard to check first.
    pub(crate) fn target(&self) -> Option<(&str, u16)> {
        let rest = self.endpoint.strip_prefix("https://")?;
        let host = rest.split(['/', ':']).next()?;
        Some((host, 443))
    }

    /// Asks `GeoJS`, and keeps the answers in the cache folder.
    pub(crate) fn geojs() -> Self {
        let cache = crate::home::cache_dir().ok().map(|root| root.join("exits"));
        Self {
            endpoint: GEOJS.to_owned(),
            cache,
        }
    }

    /// The exit of `proxy`: one kept for it within [`REUSE_FOR`], else one request through the
    /// proxy itself, which fails with `timeout` once `limit` passes.
    ///
    /// The kept file is named by a hash of everything that picks the exit, the password too, so a
    /// wrong one finds no kept exit and fails its own lookup. A lookup that cannot be kept is only
    /// repeated next time.
    pub(crate) fn exit_within(&self, proxy: &Upstream, limit: Duration) -> Result<Exit> {
        let mut hasher = DefaultHasher::new();
        let login = proxy
            .login
            .as_ref()
            .map(|login| (&login.user, &login.password));
        (&self.endpoint, proxy.scheme, &proxy.host, proxy.port, login).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(exit) = cached_in_memory(key) {
            return Ok(exit);
        }
        let kept = (self.cache.as_ref()).map(|dir| dir.join(format!("{key:016x}.json")));
        if let Some(exit) = kept.as_deref().and_then(recent) {
            remember_in_memory(key, &exit);
            return Ok(exit);
        }
        let exit = self.look_up(proxy, limit)?;
        remember_in_memory(key, &exit);
        if let Some(path) = kept
            && let (Some(dir), Ok(text)) = (path.parent(), serde_json::to_string(&exit))
        {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .ok();
            forget_old(dir);
            fs::write(path, text).ok();
        }
        Ok(exit)
    }

    fn look_up(&self, proxy: &Upstream, limit: Duration) -> Result<Exit> {
        if limit.is_zero() {
            return Err(Error::new(
                ErrorKind::Timeout,
                "no time left for the exit lookup",
            ));
        }
        let failed = |error: &dyn std::fmt::Display| {
            let message = format!("exit lookup through {}: {error}", proxy.server());
            Error::new(ErrorKind::Proxy, message)
        };
        let client = proxy
            .client()
            .map_err(|error| Error::new(ErrorKind::Usage, error))?;
        let body = super::agent(Some(client), limit)
            .get(&self.endpoint)
            .call()
            .and_then(|mut reply| reply.body_mut().read_to_string())
            .map_err(|error| fetch_failed(proxy, &error))?;
        let exit: Exit = serde_json::from_str(&body).map_err(|error| failed(&error))?;
        let zone = exit.timezone.split('/').all(|part| {
            let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+');
            !part.is_empty() && part.chars().all(named)
        });
        let country = exit.country_code.len() == 2
            && exit.country_code.chars().all(|c| c.is_ascii_uppercase());
        if zone && country {
            Ok(exit)
        } else {
            Err(failed(&"the answer has no usable time zone and country"))
        }
    }
}

/// Removes the exits too old to reuse. A proxy that rotates names a new login for each session, so
/// they would otherwise pile up.
fn forget_old(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if recent(&entry.path()).is_none() {
            fs::remove_file(entry.path()).ok();
        }
    }
}

fn fetch_failed(proxy: &Upstream, error: &ureq::Error) -> Error {
    let message = format!("exit lookup through {}: {error}", proxy.server());
    if matches!(error, ureq::Error::Timeout(_)) {
        return Error::new(ErrorKind::Timeout, message);
    }
    Error::new(ErrorKind::Proxy, message)
}

fn cached_in_memory(key: u64) -> Option<Exit> {
    let map = MEMORY_EXITS.lock().unwrap_or_else(PoisonError::into_inner);
    let (at, exit) = map.get(&key)?;
    (at.elapsed() <= REUSE_FOR).then(|| exit.clone())
}

fn remember_in_memory(key: u64, exit: &Exit) {
    let mut map = MEMORY_EXITS.lock().unwrap_or_else(PoisonError::into_inner);
    if map.len() >= MAX_MEMORY_EXITS {
        map.retain(|_, (at, _)| at.elapsed() <= REUSE_FOR);
        if map.len() >= MAX_MEMORY_EXITS {
            map.clear();
        }
    }
    map.insert(key, (Instant::now(), exit.clone()));
}

fn recent(path: &Path) -> Option<Exit> {
    let age = fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()?;
    let text = fs::read(path).ok().filter(|_| age <= REUSE_FOR)?;
    serde_json::from_slice(&text).ok()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, SystemTime};

    use super::REUSE_FOR;
    use crate::browser::identity::random_seed;
    use crate::error::ErrorKind;
    use crate::net::proxy::{Upstream, locale};
    use crate::testing::proxies::{Origin, PASSWORD, Proxy, USER, fake_lookup};

    const SOON: Duration = Duration::from_secs(10);

    fn cache() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("stophwright-exits-{:016x}", random_seed()))
    }

    #[test]
    fn the_exit_is_looked_up_through_the_proxy_once() {
        let (origin, cache) = (Origin::start(), cache());
        for proxy in [Proxy::http(origin.address), Proxy::socks5(origin.address)] {
            let upstream = Upstream::parse(&proxy.url(USER, PASSWORD)).unwrap();
            let lookup = fake_lookup(Some(cache.clone()));
            let exit = lookup.exit_within(&upstream, SOON).unwrap();
            assert_eq!(exit.timezone, "Asia/Tokyo");
            assert_eq!(locale(&exit.country_code), "ja-JP");
            assert_eq!(proxy.targets(), ["geo.test:80"]);
            lookup.exit_within(&upstream, SOON).unwrap();
            assert_eq!(proxy.targets().len(), 1, "the second lookup is kept");
        }
        let request = "GET /geo.json HTTP/1.1\r\nhost: geo.test\r\n\r\n";
        assert_eq!(origin.requests(), [request; 2]);
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn a_wrong_password_is_a_proxy_failure_that_keeps_the_password_out_even_with_a_warm_cache() {
        let (origin, cache) = (Origin::start(), cache());
        for proxy in [Proxy::http(origin.address), Proxy::socks5(origin.address)] {
            let lookup = fake_lookup(Some(cache.clone()));
            let right = Upstream::parse(&proxy.url(USER, PASSWORD)).unwrap();
            let wrong = Upstream::parse(&proxy.url(USER, "secret")).unwrap();
            let cold = lookup.exit_within(&wrong, SOON).unwrap_err();
            lookup.exit_within(&right, SOON).unwrap();
            let warm = lookup.exit_within(&wrong, SOON).unwrap_err();
            assert_eq!([cold.code, warm.code], [ErrorKind::Proxy; 2]);
            let leaked = [&cold, &warm]
                .iter()
                .any(|failure| failure.message.contains("secret"));
            assert!(!leaked, "{}", cold.message);
            assert_eq!(
                lookup.exit_within(&right, SOON).unwrap().timezone,
                "Asia/Tokyo"
            );
            assert_eq!(proxy.targets().len(), 1, "the right login stays kept");
        }
        let kept = std::fs::read_dir(&cache).unwrap().count();
        assert_eq!(kept, 2, "one file per proxy, not per password tried");
        let mode = std::fs::metadata(&cache).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "other users cannot list the file names");
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn an_exit_too_old_to_reuse_is_removed_when_another_is_kept() {
        let (origin, cache) = (Origin::start(), cache());
        let lookup = fake_lookup(Some(cache.clone()));
        let files = || {
            let files = std::fs::read_dir(&cache).unwrap();
            files.map(|file| file.unwrap().path()).collect::<Vec<_>>()
        };
        for kept in [1, 2] {
            let proxy = Proxy::http(origin.address);
            let upstream = Upstream::parse(&proxy.url(USER, PASSWORD)).unwrap();
            lookup.exit_within(&upstream, SOON).unwrap();
            assert_eq!(files().len(), kept);
        }
        for path in files() {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            let long_ago = SystemTime::now() - REUSE_FOR * 2;
            file.set_modified(long_ago).unwrap();
        }
        let proxy = Proxy::socks5(origin.address);
        let upstream = Upstream::parse(&proxy.url(USER, PASSWORD)).unwrap();
        lookup.exit_within(&upstream, SOON).unwrap();
        assert_eq!(files().len(), 1, "only the new one is left");
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn a_country_becomes_its_usual_browser_locale() {
        for (country, expected) in [
            ("DE", "de-DE"),
            ("BR", "pt-BR"),
            ("US", "en-US"),
            ("NG", "en-NG"),
        ] {
            assert_eq!(locale(country), expected);
        }
    }
}

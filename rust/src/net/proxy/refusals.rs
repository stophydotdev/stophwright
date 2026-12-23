//! What a guard refused, so a page that could not load says so rather than that the site is
//! down: Chromium only reports that its proxy failed.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use crate::error::{Error, ErrorKind};

/// How many are kept: a page can ask for any number.
const KEPT: usize = 32;

/// The latest connections a guard refused, shared by its clones.
#[derive(Clone, Default)]
pub(crate) struct Refusals(Arc<Mutex<VecDeque<Refusal>>>);

struct Refusal {
    at: Instant,
    host: String,
    message: String,
}

impl Refusals {
    pub(super) fn add(&self, host: &str, message: &str) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.truncate(KEPT - 1);
        kept.push_front(Refusal {
            at: Instant::now(),
            host: host.to_owned(),
            message: message.to_owned(),
        });
    }

    /// Turns `error`, of loading `url` since `began`, into `refused` when it failed at the proxy
    /// and the guard refused something since: the address itself if it did, else the latest, which
    /// a redirect led to.
    pub(crate) fn explain(&self, error: Error, url: &str, began: Instant) -> Error {
        if error.code != ErrorKind::Navigation || !error.message.contains("ERR_SOCKS") {
            return error;
        }
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let since = || kept.iter().take_while(|refusal| refusal.at >= began);
        let host = host_of(url);
        let own = since().find(|refusal| Some(&refusal.host) == host.as_ref());
        own.or_else(|| since().next()).map_or(error, |refusal| {
            let message = format!("{url}: {}", refusal.message);
            Error::new(ErrorKind::Refused, message)
        })
    }
}

/// The host of `url` as a guard sees it.
fn host_of(url: &str) -> Option<String> {
    let uri = url.parse::<ureq::http::Uri>().ok()?;
    super::guard::normal(uri.host()?).ok()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::Refusals;
    use crate::error::{Error, ErrorKind};

    #[test]
    fn a_failure_at_the_proxy_names_what_was_refused_since_the_load_began() {
        let refusals = Refusals::default();
        let failed = || {
            let message = "http://a.test/: net::ERR_SOCKS_CONNECTION_FAILED";
            Error::new(ErrorKind::Navigation, message)
        };
        let began = Instant::now();
        let kind = |error: Error| error.kind();
        assert_eq!(
            kind(refusals.explain(failed(), "http://a.test/", began)),
            ErrorKind::Navigation
        );
        refusals.add("a.test", "a.test:80 is refused");
        refusals.add("10.0.0.1", "10.0.0.1:80 is refused");
        let own = refusals.explain(failed(), "http://A.test/", began);
        assert_eq!(
            own.to_string(),
            "refused: http://A.test/: a.test:80 is refused"
        );
        let hop = refusals.explain(failed(), "http://b.test/", began);
        assert!(hop.to_string().contains("10.0.0.1:80"), "{hop}");
        let later = Instant::now() + Duration::from_secs(1);
        assert_eq!(
            kind(refusals.explain(failed(), "http://a.test/", later)),
            ErrorKind::Navigation
        );
        let dns = Error::new(ErrorKind::Navigation, "net::ERR_NAME_NOT_RESOLVED");
        assert_eq!(
            kind(refusals.explain(dns, "http://a.test/", began)),
            ErrorKind::Navigation
        );
    }
}

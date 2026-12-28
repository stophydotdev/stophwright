//! What a pooled context's pages may reach, the same for every way the pool loads a page:
//! [`super::Pool::read`], [`super::Pool::resume`] and [`super::Pool::with_page`].

use std::fmt;
use std::sync::Arc;

use crate::error::{Error, ErrorKind, Result};
use crate::net::proxy::guard::{Allow, Guard, Refusals};

/// Which connections a pooled context's pages may open.
///
/// Every connection, for a navigation, a redirect, a subresource, a frame or a worker, goes through
/// a relay of the context that checks it before it connects. When it checks anything, the page
/// loaded first must be an `http` or `https` address.
#[derive(Clone, Default)]
pub struct Filter {
    /// Refuses every connection to an address that is not public: private, loopback,
    /// link-local and the like, or a name that resolves to one.
    pub public_only: bool,
    /// Gives a proxy the name of a site once its addresses passed the check here, for a proxy that
    /// turns addresses down. The proxy looks the name up again, so a hostile name can lead it to a
    /// private address on its own network, never on this machine's.
    pub name_to_proxy: bool,
    /// Asked about every connection, with its host and port: `false` refuses it.
    pub allow: Option<Allow>,
    /// Addresses a test treats as public, as its servers run on this machine.
    #[cfg(test)]
    pub(crate) public_too: Vec<std::net::SocketAddr>,
}

impl fmt::Debug for Filter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Filter")
            .field("public_only", &self.public_only)
            .field("name_to_proxy", &self.name_to_proxy)
            .field("allow", &self.allow.is_some())
            .finish_non_exhaustive()
    }
}

impl Filter {
    /// Lets through public addresses alone: what a page a stranger chose may reach.
    #[must_use]
    pub fn public() -> Self {
        Self {
            public_only: true,
            ..Self::default()
        }
    }

    /// Lets through only `sites` and their subdomains, such as `example.com`, on top of what it
    /// already checks. A page needs the sites its scripts and images come from too.
    ///
    /// The lookup of a proxy's exit is skipped unless `get.geojs.io` is among them, so give the
    /// context a time zone. Keep the filter and clone it: reads whose filters were made apart never
    /// share a context made ahead.
    #[must_use]
    pub fn only<S: Into<String>>(mut self, sites: impl IntoIterator<Item = S>) -> Self {
        let sites: Vec<String> = sites
            .into_iter()
            .map(|site| site.into().trim_matches('.').to_ascii_lowercase())
            .collect();
        let before = self.allow.take();
        self.allow = Some(Arc::new(move |host, port| {
            sites.iter().any(|site| within(host, site))
                && before.as_ref().is_none_or(|allow| allow(host, port))
        }));
        self
    }

    pub(crate) fn checks(&self) -> bool {
        self.public_only || self.allow.is_some()
    }

    pub(super) fn guard(&self) -> Guard {
        Guard {
            public_only: self.public_only,
            name_to_proxy: self.name_to_proxy,
            allow: self.allow.clone(),
            refusals: Refusals::default(),
            #[cfg(test)]
            public_too: self.public_too.clone(),
        }
    }
}

fn within(host: &str, site: &str) -> bool {
    let above = host.strip_suffix(site);
    above.is_some_and(|above| above.is_empty() || above.ends_with('.'))
}

pub(crate) fn loadable(url: &str, web_only: bool) -> Result<()> {
    let scheme = url
        .split_once(':')
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    if web_only && !matches!(scheme.as_deref(), Some("http" | "https")) {
        let message = format!("{url}: this page loads only http and https addresses");
        return Err(Error::new(ErrorKind::Usage, message));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Filter;

    #[test]
    fn a_filter_of_sites_takes_them_and_their_subdomains_on_top_of_its_other_checks() {
        let filter = Filter::public().only(["Example.com", "cdn.test."]);
        assert!(filter.public_only && filter.checks());
        let allow = filter.allow.clone().unwrap();
        for host in ["example.com", "www.example.com", "cdn.test"] {
            assert!(allow(host, 443), "{host}");
        }
        for host in ["badexample.com", "example.com.evil.test", "test", ""] {
            assert!(!allow(host, 443), "{host}");
        }
        let both = filter.only(["www.example.com"]).allow.unwrap();
        assert!(both("www.example.com", 443) && !both("example.com", 443));
        assert!(!both("cdn.test", 443));
    }
}

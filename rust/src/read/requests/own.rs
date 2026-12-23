//! Which addresses belong to a page's own site, by name alone.

use std::net::Ipv4Addr;

use adblock::url_parser::parse_url;

/// The fewest letters of a site's name that tell its other domains by holding it.
const TELLING: usize = 4;

#[derive(Default)]
pub(super) struct Site {
    /// The registrable domain it came from, such as `github.com`; empty for a page from none.
    domain: String,
    styled_by: Vec<String>,
}

impl Site {
    pub(super) fn of(url: &str) -> Self {
        Self {
            domain: domain(url).unwrap_or_default(),
            styled_by: Vec::new(),
        }
    }

    /// Takes the domain of a stylesheet for the site's own: a site's files come from one place,
    /// often on a domain that shares no name with it, and analytics and ads bring no styles.
    pub(super) fn styled(&mut self, url: &str) {
        let new = domain(url).filter(|domain| !self.styled_by.contains(domain));
        self.styled_by.extend(new);
    }

    /// Whether `url` is on the site, or on a domain named after it, as sites name the one
    /// that serves their scripts: `githubassets.com` for `github.com`.
    pub(super) fn owns(&self, url: &str) -> bool {
        let Some(other) = domain(url).filter(|_| !self.domain.is_empty()) else {
            return false;
        };
        let name = self.domain.split('.').next().unwrap_or_default();
        let named = self.domain.parse::<Ipv4Addr>().is_err();
        other == self.domain
            || self.styled_by.contains(&other)
            || named && other.split('.').next() == Some(name)
            || named && name.len() >= TELLING && other.contains(name)
    }
}

/// The registrable domain of a web address, or its host when that has none, as an IP address.
fn domain(url: &str) -> Option<String> {
    let parsed = url.starts_with("http").then(|| parse_url(url))??;
    let domain = Some(parsed.domain()).filter(|domain| !domain.is_empty());
    Some(domain.unwrap_or_else(|| parsed.hostname()).to_owned())
}

#[cfg(test)]
#[test]
fn a_sites_own_domains_are_told_from_what_it_embeds() {
    let github = Site::of("https://github.com/rust-lang/rust");
    for own in [
        "https://api.github.com/x",
        "https://github.githubassets.com/a.js",
    ] {
        assert!(github.owns(own), "{own}");
    }
    assert!(!github.owns("https://www.google-analytics.com/collect"));
    assert!(!github.owns("data:text/javascript,1"));
    let mut khan = Site::of("https://www.khanacademy.org/");
    assert!(!khan.owns("https://cdn.kastatic.org/app.js"));
    khan.styled("https://cdn.kastatic.org/app.css");
    assert!(khan.owns("https://cdn.kastatic.org/app.js"));
    let bbc = Site::of("https://www.bbc.co.uk/news");
    assert!(bbc.owns("https://static.bbc.co.uk/a.js") && bbc.owns("https://bbc.com/b.js"));
    assert!(!bbc.owns("https://www.itv.co.uk/a.js"));
    let local = Site::of("http://127.0.0.1:8000/");
    assert!(local.owns("http://127.0.0.1:9000/data") && !local.owns("http://127.0.0.2/"));
    assert!(!Site::of("data:text/html,x").owns("https://example.com/"));
}

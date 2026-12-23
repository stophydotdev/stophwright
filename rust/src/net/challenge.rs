//! Bot challenges: telling a vendor's challenge page from the page a site meant to send, and
//! waiting a while for one to clear by itself. stophwright detects challenges and never solves
//! them.
//!
//! `markers.json` lists the signs that give each vendor's challenge away, as the vendor's docs
//! or a public writeup describe them; the pull request that adds an entry cites its source. The
//! first entry a page shows names its challenge, so the most telling ones come first. A `block`
//! is a vendor's refusal without a challenge page the table knows.

mod landing;
#[cfg(test)]
mod tests;

use std::iter;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::browser::tab::Attached;
use crate::cdp::Connection;
use crate::cdp::read::world;
use crate::error::{Error, ErrorKind, Result};

pub(crate) use landing::landed;
pub(crate) use landing::landed_shown;

/// How long a read or a command waits for a challenge to clear by itself, unless told.
pub(crate) const CLEARS_WITHIN: Duration = Duration::from_secs(8);

/// Reads the markers in an isolated world, which the page's scripts cannot see.
/// `document.cookie` throws in a `data:` page.
const READ: &str = include_str!("challenge/read.js");

/// One vendor's challenge: the signs that must all show when it is there, at most one of them
/// an element.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    vendor: String,
    kind: String,
    /// The statuses the document must have come with for the signs to count; any when empty.
    #[serde(default)]
    status: Vec<u64>,
    /// A header of the response the document came in, by lower-case name, whose lower-case
    /// value holds this text.
    header: Option<(String, String)>,
    /// A cookie the page can read whose name starts with this text.
    cookie: Option<String>,
    /// An element in the document that matches this CSS selector.
    element: Option<String>,
    /// The document's whole title.
    title: Option<String>,
}

fn markers() -> Vec<Marker> {
    serde_json::from_str(include_str!("challenge/markers.json")).unwrap_or_default()
}

/// What a page shows that can give a challenge away: read from the document, or from the
/// response it came in.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Page {
    /// The headers of the response the document came in, when the command saw it come.
    headers: Value,
    /// The status the document came with, or 0 when unknown.
    status: u64,
    title: String,
    /// The cookies the page can read, as `document.cookie` lists them.
    cookies: String,
    /// Whether each marker's selector matches, in table order; empty before the document is
    /// read.
    matched: Vec<bool>,
    url: String,
    ready: bool,
    /// Whether the document was parsed, which a slow image or advert does not hold up.
    parsed: bool,
}

impl Page {
    fn marker(&self) -> Option<Marker> {
        self.markers().next()
    }

    fn markers(&self) -> impl Iterator<Item = Marker> {
        let read = self.matched.iter().map(|found| Some(*found));
        let table = markers().into_iter().zip(read.chain(iter::repeat(None)));
        let shown = table.filter(|(marker, matched)| marker.shows(self, *matched));
        shown.map(|(marker, _)| marker)
    }

    fn header(&self, name: &str) -> Option<String> {
        let mut headers = self.headers.as_object()?.iter();
        let (_, value) = headers.find(|(key, _)| key.eq_ignore_ascii_case(name))?;
        Some(value.as_str()?.to_ascii_lowercase())
    }
}

impl Marker {
    /// Whether the page shows every sign. `matched` is `None` before the document is read, when
    /// element and cookie signs may yet show.
    fn shows(&self, page: &Page, matched: Option<bool>) -> bool {
        let status = self.status.is_empty() || self.status.contains(&page.status);
        let header = |(name, text): &(String, String)| {
            page.header(name)
                .is_some_and(|value| value.contains(text.as_str()))
        };
        let mut cookies = page.cookies.split(';').map(str::trim_start);
        let cookie = |prefix: &String| {
            matched.is_none() || cookies.any(|cookie| cookie.starts_with(prefix.as_str()))
        };
        let title = |title: &String| page.title.trim() == title;
        status
            && self.header.as_ref().is_none_or(header)
            && self.title.as_ref().is_none_or(title)
            && self.cookie.as_ref().is_none_or(cookie)
            && (self.element.is_none() || matched.unwrap_or(true))
    }

    /// Whether only the document can tell: its element shows on a page that came as any other.
    fn within(&self) -> bool {
        let outside = self.header.is_some() || self.cookie.is_some() || self.title.is_some();
        !outside && (self.status.is_empty() || self.status.contains(&200))
    }

    /// Whether it can go away by itself: it checks the browser and lets it on. A block stays,
    /// and a captcha waits for a person.
    fn clears(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "js" | "challenge" | "turnstile" | "device-check"
        )
    }
}

/// A bot challenge a page showed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Challenge {
    /// Who serves it, such as `cloudflare` or `datadome`.
    pub vendor: String,
    /// What it is, such as `interstitial` or `block`.
    pub kind: String,
    /// Whether it went away by itself while the read waited.
    pub cleared: bool,
    /// How long the read waited for it.
    pub waited: Duration,
}

impl Challenge {
    fn new(marker: Marker, cleared: bool, waited: Duration) -> Self {
        let Marker { vendor, kind, .. } = marker;
        Self {
            vendor,
            kind,
            cleared,
            waited,
        }
    }
}

/// Whether some marker may show once the document is read, judged from the response it came
/// in and the tab's title alone. The markers of [`gates`] are left out, as they may show on
/// any page.
pub(crate) fn may_show(title: &str, response: &Value) -> bool {
    let mut outside = Page::deserialize(response).unwrap_or_default();
    title.clone_into(&mut outside.title);
    outside.markers().any(|marker| !marker.within())
}

/// A CSS selector for the elements that alone give a challenge away, whatever the response:
/// some vendors send theirs with status 200.
pub(crate) fn gates() -> String {
    let gates = markers().into_iter().filter(Marker::within);
    let gates: Vec<String> = gates.filter_map(|marker| marker.element).collect();
    gates.join(", ")
}

/// The challenge a response without a body is, by its status and headers alone.
pub(crate) fn refused(response: &Value) -> Option<Challenge> {
    let mut outside = Page::deserialize(response).unwrap_or_default();
    outside.matched = vec![false; markers().len()];
    let marker = outside.marker()?;
    Some(Challenge::new(marker, false, Duration::ZERO))
}

fn read(connection: &mut Connection, tab: &Attached, headers: Option<&Value>) -> Result<Page> {
    let session = Some(tab.session.as_str());
    let context = world(connection, (&tab.session, &tab.id), "")?;
    let selectors = markers().into_iter().map(|marker| marker.element);
    let call = json!({
        "functionDeclaration": READ,
        "executionContextId": context,
        "arguments": [{"value": selectors.collect::<Vec<_>>()}],
        "returnByValue": true,
    });
    let reply = connection.call("Runtime.callFunctionOn", call, session)?;
    let page = reply.pointer("/result/value");
    let page = page.filter(|_| reply.get("exceptionDetails").is_none());
    let page = page.and_then(|page| Page::deserialize(page).ok());
    let unread = "the challenge check could not read the page";
    let mut page = page.ok_or_else(|| Error::new(ErrorKind::Protocol, unread))?;
    page.headers = headers.cloned().unwrap_or_default();
    Ok(page)
}

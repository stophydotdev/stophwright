//! Waiting until a page shows what it is going to show.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::Page;
use crate::cdp::read;
use crate::error::{ErrorKind, Result, deadline_after};
use crate::read::Requests;

/// How often a page that may still change is looked at.
const LOOK: Duration = Duration::from_millis(250);

/// How many looks in a row must find the text of the look before.
const STILL: u32 = 2;

/// Markup that runs a script or holds a frame that may.
const MOVES: [&str; 5] = ["<script", "<iframe", "<frame", "<object", "<embed"];

impl Page<'_> {
    /// Waits until the page shows some text that stayed the same for half a second, and no data or
    /// script it asked its own site for is still out. Ends after `most` all the same, as some pages
    /// never stop asking or changing.
    ///
    /// What a timer adds later than that is missed: no browser tells that one is set. To wait for
    /// something you know of, use [`Page::wait_for`].
    ///
    /// # Errors
    /// Returns an error if the page cannot be read or the browser is gone.
    pub fn settle(&self, most: Duration) -> Result<()> {
        let ends = deadline_after(most)?;
        let (mut last, mut same) = (String::new(), 0);
        while Instant::now() < ends && (same < STILL || self.busy()) {
            self.wait(LOOK.min(ends.saturating_duration_since(Instant::now())))?;
            let shown = match self.text() {
                Err(failure) if failure.code == ErrorKind::TooLarge => return Ok(()),
                Err(failure) if failure.code == ErrorKind::Protocol => String::new(),
                shown => shown?,
            };
            let still = !shown.trim().is_empty() && shown == last;
            same = (same + 1) * u32::from(still);
            last = shown;
        }
        Ok(())
    }

    /// Whether the document [`Page::goto`] loaded may still change by itself, as one with a script,
    /// a frame or an animation may. `true` when that cannot be told. What you do to the page, such
    /// as a click, does not count, so call [`Page::settle`] after that whatever this says.
    ///
    /// # Errors
    /// Returns an error if the browser is gone.
    pub fn may_change(&self) -> Result<bool> {
        let document = self.requests.as_ref().and_then(Requests::idle_document);
        let Some(loader) = document else {
            return Ok(true);
        };
        match self.is_fixed(&loader) {
            Err(failure) if matches!(failure.code, ErrorKind::Protocol | ErrorKind::TooLarge) => {
                Ok(true)
            }
            fixed => Ok(!fixed?),
        }
    }

    fn busy(&self) -> bool {
        self.requests.as_ref().is_some_and(Requests::busy)
    }

    /// Goes by the document as it was sent: a script can remove its own element once it ran.
    fn is_fixed(&self, loader: &str) -> Result<bool> {
        self.doing("looking for what may change the page");
        let mut connection = self.browser.connection.clone();
        let session = self.attached.session.as_str();
        let tab = (session, self.attached.id.as_str());
        let quiet = "document.contentType === 'text/html' && document.getAnimations().length === 0 \
                     && !document.querySelector('meta[http-equiv=refresh i]')";
        if read::isolated(&mut connection, tab, quiet)?.as_bool() != Some(true) {
            return Ok(false);
        }
        let asked = json!({"requestId": loader});
        let sent = connection.call("Network.getResponseBody", asked, Some(session))?;
        let plain = sent.get("base64Encoded").and_then(Value::as_bool) == Some(false);
        let html = sent.get("body").and_then(Value::as_str);
        Ok(plain && html.is_some_and(holds_no_code))
    }
}

/// Whether nothing in `html` moves it, nor anything that looks like an `onload=` handler.
fn holds_no_code(html: &str) -> bool {
    let html = html.to_ascii_lowercase();
    let handler = |before: &str| {
        let mut words = before
            .trim_end()
            .rsplit(|letter: char| !letter.is_ascii_alphabetic());
        words.next().is_some_and(|name| name.starts_with("on"))
    };
    !MOVES.iter().any(|tag| html.contains(tag)) && !html.split('=').any(handler)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::holds_no_code;
    use crate::browser::launch;
    use crate::testing;

    const MOST: Duration = Duration::from_secs(4);

    /// `/late` and `/slow` ask for data that takes a while, `/timer` sets one and removes its own
    /// script, and `/hangs` asks for data that never comes.
    fn pages(path: &str, _: u16) -> String {
        let asks = |data: &str| {
            format!(
                "<p>Shop</p><p id=out></p><script>onload = () => fetch('{data}')\
                 .then(r => r.text()).then(t => {{ out.textContent = t }})</script>"
            )
        };
        match path {
            "/late" => asks("/after/1200"),
            "/slow" => asks("/after/2800"),
            "/hangs" => asks("/after/9000"),
            "/timer" => "<p>Shop</p><p id=out></p><script>document.currentScript.remove(); \
                         setTimeout(() => { out.textContent = 'filled' }, 600)</script>"
                .to_owned(),
            "/moves" => "<meta http-equiv='ref&#114;esh' content='1;url=/fixed'><p>Shop</p>".into(),
            "/missing" => {
                "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
                           <p>No such page</p>"
                    .to_owned()
            }
            "/fixed" => "<title>Shop</title><p>Nothing here moves</p>".to_owned(),
            other => {
                let millis = other.strip_prefix("/after/").and_then(|at| at.parse().ok());
                std::thread::sleep(Duration::from_millis(millis.unwrap_or_default()));
                "filled".to_owned()
            }
        }
    }

    #[test]
    fn a_page_settles_once_its_data_shows_and_never_later_than_asked() {
        let site = format!("http://127.0.0.1:{}", testing::serve(pages));
        let browser = launch().unwrap();
        let mut page = browser.new_page().unwrap();
        for path in ["/late", "/slow", "/timer"] {
            page.goto(&format!("{site}{path}")).unwrap();
            assert!(page.may_change().unwrap(), "{path}");
            page.settle(MOST).unwrap();
            assert!(page.text().unwrap().contains("filled"), "{path}");
        }
        page.goto(&format!("{site}/hangs")).unwrap();
        let started = Instant::now();
        page.settle(MOST).unwrap();
        let took = started.elapsed();
        assert!(took > MOST / 2 && took < MOST * 3 / 2, "{took:?}");
        let again = Instant::now();
        page.settle(MOST).unwrap();
        let took_again = again.elapsed();
        assert!(took_again < MOST / 2, "{took_again:?}");
        page.goto(&format!("{site}/moves")).unwrap();
        assert!(page.may_change().unwrap());
        page.wait(Duration::from_millis(1_500)).unwrap();
        let missing = page.goto(&format!("{site}/missing")).unwrap();
        assert_eq!(missing.status, 404, "took an earlier page's answer");
        page.goto(&format!("{site}/fixed")).unwrap();
        assert!(!page.may_change().unwrap());
    }

    #[test]
    fn only_a_document_without_code_cannot_change_itself() {
        assert!(holds_no_code(
            "<h1>Example</h1><a href='/more?a=1'>More</a>"
        ));
        for moving in [
            "<SCRIPT>1</SCRIPT>",
            "<body class=a\nonLoad = 'go()'>",
            "<img src='x'onerror=go()>",
            "<iframe src=/ad></iframe>",
        ] {
            assert!(!holds_no_code(moving), "{moving}");
        }
    }
}

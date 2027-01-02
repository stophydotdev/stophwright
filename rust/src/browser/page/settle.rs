//! Waiting until a page shows what it is going to show.

use std::time::{Duration, Instant};

use super::Page;
use crate::cdp::read;
use crate::error::{ErrorKind, Result, deadline_after};
use crate::read::{Requests, THIN, has_timer};

/// How often a page that may still change is looked at.
const LOOK: Duration = Duration::from_millis(250);

/// How long a page that set a timer, or still has something open, is looked at.
const LEAST: Duration = Duration::from_millis(750);

/// How many looks in a row must find the text of the look before.
const STILL: u32 = 2;

impl Page<'_> {
    /// Waits until the page shows some text that stayed the same for half a second. One that shows
    /// little also waits for the data and scripts it asked its own site for, but not for an address
    /// it asked before. One that set no timer and has nothing open ends after a quarter second.
    /// Ends after `most` all the same, as some pages never stop asking or changing.
    ///
    /// What a timer adds later than that is missed: no browser tells how long one still runs. To
    /// wait for something you know of, use [`Page::wait_for`].
    ///
    /// # Errors
    /// Returns an error if the page cannot be read or the browser is gone.
    pub fn settle(&self, most: Duration) -> Result<()> {
        let began = Instant::now();
        let ends = deadline_after(most)?;
        let (mut last, mut same) = (String::new(), 0);
        loop {
            let shown = match self.text() {
                Err(failure) if failure.code == ErrorKind::TooLarge => return Ok(()),
                Err(failure) if failure.code == ErrorKind::Protocol => String::new(),
                shown => shown?,
            };
            let still = !shown.trim().is_empty() && shown == last;
            same = (same + 1) * u32::from(still);
            let looked = same >= STILL && began.elapsed() >= LEAST;
            let left = ends.saturating_duration_since(Instant::now());
            if left.is_zero() || looked && !self.fills(&shown) || same > 0 && self.is_idle()? {
                return Ok(());
            }
            last = shown;
            self.wait(LOOK.min(left))?;
        }
    }

    /// Whether a page that shows only `shown` waits for more of its own.
    fn fills(&self, shown: &str) -> bool {
        let thin = (shown.chars().count() as u64) < THIN;
        thin && self.requests.as_ref().is_some_and(Requests::bring_text)
    }

    /// Whether nothing is left that could change the page: no request, timer or frame.
    fn is_idle(&self) -> Result<bool> {
        if !self.requests.as_ref().is_some_and(Requests::quiet) {
            return Ok(false);
        }
        let mut connection = self.browser.connection.clone();
        let tab = (self.attached.session.as_str(), self.attached.id.as_str());
        let frames = read::isolated(&mut connection, tab, "window.length");
        let alone = frames.is_ok_and(|count| count.as_u64() == Some(0));
        Ok(alone && !has_timer(&mut connection, &self.attached)?)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::browser::launch;
    use crate::testing;

    const MOST: Duration = Duration::from_secs(4);

    /// `/late` and `/slow` ask for data that takes a while, `/timer` sets one, `/hangs` asks for data
    /// that never comes, `/full` does too but shows much text, and `/polls` asks again and again.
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
            "/full" => asks("/after/9000") + &"<p>A long story</p>".repeat(100),
            "/polls" => "<p>Shop</p><script>setInterval(() => fetch('/after/200?' + \
                         Math.random()), 100)</script>"
                .to_owned(),
            "/timer" => "<p>Shop</p><p id=out></p><script>\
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
        page.wait(Duration::from_millis(1_500)).unwrap();
        let missing = page.goto(&format!("{site}/missing")).unwrap();
        assert_eq!(missing.status, 404, "took an earlier page's answer");
    }

    #[test]
    fn a_page_settles_soon_when_nothing_more_can_come_or_it_shows_much() {
        let site = format!("http://127.0.0.1:{}", testing::serve(pages));
        let browser = launch().unwrap();
        let mut page = browser.new_page().unwrap();
        for (path, soon) in [("/fixed", 700), ("/full", 2_000), ("/polls", 2_000)] {
            page.goto(&format!("{site}{path}")).unwrap();
            let started = Instant::now();
            page.settle(MOST).unwrap();
            let took = started.elapsed();
            assert!(took < Duration::from_millis(soon), "{path} {took:?}");
        }
    }
}

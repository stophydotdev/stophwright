//! Acting on a page as a person does, and waiting for what comes of it.

use std::time::Duration;

use serde_json::{Value, json};

use super::Page;
use crate::cdp::keys;
use crate::cdp::read::moved_on;
use crate::error::{Error, ErrorKind, Result};
use crate::poll;

const LOOK_EVERY: Duration = Duration::from_millis(50);
/// How far one notch of a mouse wheel scrolls, in CSS pixels.
const NOTCH: f64 = 100.0;
const MOST_NOTCHES: u32 = 50;

impl Page<'_> {
    /// Clicks the middle of the first element `selector` matches, once scrolled into view,
    /// with the mouse's press and release.
    ///
    /// # Errors
    /// Returns `not_found` if no element matches, `hidden` if it has no size, or an error if the
    /// browser cannot click.
    pub fn click(&self, selector: &str) -> Result<()> {
        self.doing(format!("clicking {selector}"));
        let selector = serde_json::to_string(selector).unwrap_or_default();
        let center = self.look(&format!(
            "(() => {{ const found = document.querySelector({selector}); if (!found) return null; \
             found.scrollIntoView({{behavior: 'instant', block: 'center', inline: 'center'}}); \
             const box = found.getBoundingClientRect(); \
             if (box.width === 0 || box.height === 0) return false; \
             return [box.x + box.width / 2, box.y + box.height / 2]; }})()"
        ))?;
        if center == Value::Bool(false) {
            let message = format!("{selector} matches an element that has no size");
            return Err(Error::new(ErrorKind::Hidden, message));
        }
        let at = |index: usize| center.get(index).and_then(Value::as_f64);
        let (Some(x), Some(y)) = (at(0), at(1)) else {
            return Err(Error::new(
                ErrorKind::NotFound,
                format!("{selector} matches nothing"),
            ));
        };
        let mut connection = self.browser.connection.clone();
        for (kind, button, clicks) in [
            ("mouseMoved", "none", 0),
            ("mousePressed", "left", 1),
            ("mouseReleased", "left", 1),
        ] {
            let event =
                json!({"type": kind, "x": x, "y": y, "button": button, "clickCount": clicks});
            let session = Some(self.attached.session.as_str());
            connection.call("Input.dispatchMouseEvent", event, session)?;
        }
        Ok(())
    }

    /// Presses a key, with any modifiers before it, such as `Enter` or `Control+a`.
    ///
    /// # Errors
    /// Returns `usage` for a key it does not know, or an error if the browser cannot take it.
    pub fn press(&self, keys: &str) -> Result<()> {
        self.doing(format!("pressing {keys}"));
        let mut connection = self.browser.connection.clone();
        connection.pipeline(keys::press(keys)?, Some(&self.attached.session))
    }

    /// Turns the mouse wheel in the middle of the viewport by `pixels`, down when positive, in
    /// steps as a hand turns it: what loads more of a list that grows as it is scrolled. One call
    /// turns it by 5,000 at most.
    ///
    /// # Errors
    /// Returns an error if the browser cannot take the input.
    pub fn scroll(&self, pixels: f64) -> Result<()> {
        self.doing("scrolling");
        let middle = self.look("[innerWidth / 2, innerHeight / 2]")?;
        let at = |index: usize| middle.get(index).and_then(Value::as_f64).unwrap_or(1.0);
        let mut connection = self.browser.connection.clone();
        let session = Some(self.attached.session.as_str());
        let (x, y) = (at(0).round(), at(1).round());
        let mut mouse = |event: Value| {
            connection
                .call("Input.dispatchMouseEvent", event, session)
                .map(drop)
        };
        mouse(json!({"type": "mouseMoved", "x": x, "y": y, "button": "none"}))?;
        for notch in notches(pixels) {
            mouse(json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": 0, "deltaY": notch}))?;
        }
        Ok(())
    }

    /// Lets the page run for `time`. Use it in place of [`std::thread::sleep`]: the frames and
    /// workers that a page starts, and the requests [`crate::Launch::block`] looks at, wait for
    /// this crate, which serves them while one of its calls runs.
    ///
    /// # Errors
    /// Returns an error if the browser is gone.
    pub fn wait(&self, time: Duration) -> Result<()> {
        self.doing("waiting");
        let mut connection = self.browser.connection.clone();
        connection.read_until(time, "waiting", || false)
    }

    /// Waits until an element `selector` matches is on the page and has a size.
    ///
    /// # Errors
    /// Returns `timeout` when none shows within `limit`, or an error if the selector is wrong
    /// or the page cannot be read.
    pub fn wait_for(&self, selector: &str, limit: Duration) -> Result<()> {
        self.doing(format!("waiting for {selector}"));
        let quoted = serde_json::to_string(selector).unwrap_or_default();
        let shown = format!(
            "[...document.querySelectorAll({quoted})].some(found => {{ \
             const box = found.getBoundingClientRect(); return box.width > 0 && box.height > 0; }})"
        );
        let found = poll::until(limit, LOOK_EVERY, || match self.look(&shown) {
            Ok(Value::Bool(true)) => Some(Ok(())),
            Ok(_) => None,
            Err(failure) if moved_on(&failure) => None,
            Err(failure) => Some(Err(failure)),
        });
        found.unwrap_or_else(|| {
            let message = format!("nothing visible matched {selector} within {limit:?}");
            Err(Error::new(ErrorKind::Timeout, message))
        })
    }
}

/// How far each turn of the wheel goes to scroll by about `pixels`, at least one notch. Chromium
/// merges wheel events that queue up, so each turn is a call of its own.
fn notches(pixels: f64) -> impl Iterator<Item = f64> {
    let wanted = if pixels == 0.0 {
        0.0
    } else {
        (pixels.abs() / NOTCH).round().max(1.0)
    };
    (0..MOST_NOTCHES)
        .take_while(move |turned| f64::from(*turned) < wanted)
        .map(move |_| NOTCH.copysign(pixels))
}

#[cfg(test)]
mod tests {
    use super::notches;

    #[test]
    fn the_wheel_turns_whole_notches() {
        let turns = |pixels| notches(pixels).sum::<f64>();
        for (pixels, turned) in [
            (0.0, 0.0),
            (30.0, 100.0),
            (250.0, 300.0),
            (-300.0, -300.0),
            (99_999.0, 5_000.0),
        ] {
            assert!((turns(pixels) - turned).abs() < 0.5, "{pixels}");
        }
    }
}

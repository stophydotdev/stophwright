//! Acting on a page as a person does, and waiting for what comes of it.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::Page;
use crate::browser::Input;
use crate::browser::input::{self, Point};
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
        self.move_mouse((x, y))?;
        let mut connection = self.browser.connection.clone();
        let session = Some(self.attached.session.as_str());
        let mut button = |kind: &str| {
            let event = json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1});
            connection
                .call("Input.dispatchMouseEvent", event, session)
                .map(drop)
        };
        button("mousePressed")?;
        self.hold()?;
        button("mouseReleased")
    }

    fn move_mouse(&self, to: Point) -> Result<()> {
        let mut connection = self.browser.connection.clone();
        let session = Some(self.attached.session.as_str());
        let moved = |(x, y): Point| json!({"type": "mouseMoved", "x": x, "y": y, "button": "none"});
        let from = self.mouse.replace(to);
        let path = self.is_human().then(|| input::path(from, to));
        let mut time = Instant::now();
        for point in path.into_iter().flatten() {
            connection.send("Input.dispatchMouseEvent", moved(point), session)?;
            time += input::step();
            let left = time.saturating_duration_since(Instant::now());
            connection.read_until(left, "moving the mouse", || false)?;
        }
        connection.call("Input.dispatchMouseEvent", moved(to), session)?;
        Ok(())
    }

    /// Waits as long as a hand keeps a key or a button down.
    fn hold(&self) -> Result<()> {
        if !self.is_human() {
            return Ok(());
        }
        let mut connection = self.browser.connection.clone();
        connection.read_until(input::hold(), "holding", || false)
    }

    fn is_human(&self) -> bool {
        self.browser.stock.input == Input::Human
    }

    /// Presses a key, with any modifiers before it, such as `Enter` or `Control+a`.
    ///
    /// # Errors
    /// Returns `usage` for a key it does not know, or an error if the browser cannot take it.
    pub fn press(&self, keys: &str) -> Result<()> {
        self.doing(format!("pressing {keys}"));
        let mut connection = self.browser.connection.clone();
        let session = Some(self.attached.session.as_str());
        let mut down = keys::press(keys)?;
        let up = down.split_off(down.len() / 2);
        let pressed = connection
            .pipeline(down, session)
            .and_then(|()| self.hold());
        let let_go = connection.pipeline(up, session);
        pressed.and(let_go)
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
        let (x, y) = (at(0).round(), at(1).round());
        self.move_mouse((x, y))?;
        let mut connection = self.browser.connection.clone();
        let session = Some(self.attached.session.as_str());
        let mut mouse = |event: Value| {
            connection
                .call("Input.dispatchMouseEvent", event, session)
                .map(drop)
        };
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

//! Typing into a page, and keeping what is typed out of the embedded pages of other sites.

use serde_json::{Value, json};

use super::Page;
use crate::error::{Error, ErrorKind, Result};

/// The focused element, through shadow roots and embedded pages of the same site, the document
/// that holds it, and whether it is an embedded page of another site.
const FOCUSED: &str = "let at = document, home = document, focused; \
    while (at?.activeElement) { focused = at.activeElement; home = focused.ownerDocument; \
    at = focused.shadowRoot ?? focused.contentDocument; } \
    const lost = /^i?frame$/i.test(focused?.localName) && !focused.contentDocument;";

impl Page<'_> {
    /// Types `text` into the element that has the focus, all at once and without the presses of
    /// keys, as an input method does. An embedded page of another site can take the focus to read
    /// a password, so none is typed into there.
    ///
    /// The page sees `beforeinput`, `textInput` and `input`. While it embeds a page of another
    /// site, `text` goes straight into the document that holds the focus, where no other page can
    /// take it, and the page sees only `input`.
    ///
    /// # Errors
    /// Returns `hidden` when an embedded page of another site has the focus. When it took the
    /// focus while the text went in, [`Error::may_have_run`] is true, as it may hold the text.
    /// Returns an error if the browser cannot take the input.
    pub fn type_text(&self, text: &str) -> Result<()> {
        self.doing("typing");
        if self.embeds_another_site()? {
            let text = serde_json::to_string(text).unwrap_or_default();
            let insert = format!("home.execCommand('insertText', false, {text});");
            return self.unless_lost(&insert, Error::new);
        }
        self.unless_lost("", Error::new)?;
        let mut connection = self.browser.connection.clone();
        let session = Some(self.attached.session.as_str());
        connection.call("Input.insertText", json!({"text": text}), session)?;
        self.unless_lost("", Error::maybe_ran)
    }

    /// Runs `then` in the same turn of the page as the look at its focus, so nothing moves the
    /// focus between them.
    fn unless_lost(&self, then: &str, failure: fn(ErrorKind, String) -> Error) -> Result<()> {
        let script = format!("(() => {{ {FOCUSED} if (!lost) {{ {then} }} return lost; }})()");
        if self.look(&script)? == Value::Bool(true) {
            let message = "an embedded page of another site has the focus".to_owned();
            return Err(failure(ErrorKind::Hidden, message));
        }
        Ok(())
    }

    /// Whether any page of the context embeds one of another site, which Chromium runs in a
    /// process and a target of its own, inside a closed shadow root too.
    fn embeds_another_site(&self) -> Result<bool> {
        let mut connection = self.browser.connection.clone();
        let listed = connection.call("Target.getTargets", json!({}), None)?;
        let targets = listed.get("targetInfos").and_then(Value::as_array);
        let targets = targets.map_or_default(Vec::as_slice);
        let is = |target: &Value, key: &str, value: &str| {
            target.get(key).and_then(Value::as_str) == Some(value)
        };
        let own = targets
            .iter()
            .find(|target| is(target, "targetId", &self.attached.id));
        let context = own.and_then(|own| own.get("browserContextId"));
        Ok(targets.iter().any(|target| {
            is(target, "type", "iframe") && target.get("browserContextId") == context
        }))
    }
}

#[cfg(test)]
mod tests;

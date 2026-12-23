use serde_json::{Value, json};

use crate::cdp::{Connection, failed};
use crate::error::{Error, ErrorKind, Result};

/// In DevTools' JSON each non-ASCII UTF-16 unit and most control characters take six bytes, as
/// `\uXXXX`.
pub(crate) const SIZE: &str = "const size = (s, cap) => { if (s.length > cap) return s.length; \
    let n = 0; for (let i = 0; i < s.length && n <= cap; i++) { const c = s.charCodeAt(i); \
    n += c >= 0x20 && c < 0x7f ? (c === 34 || c === 92 ? 2 : 1) : \
    ([8, 9, 10, 12, 13].includes(c) ? 2 : 6); } return n; };";

/// Chromium keeps one world per name in a document, so asking for this one on every read makes no
/// new one.
pub(crate) const READ_WORLD: &str = "stophwright-read";

const NO_CONTEXT: &str = "Cannot find context with specified id";

pub(crate) fn world(
    connection: &mut Connection,
    (session, frame): (&str, &str),
    name: &str,
) -> Result<i64> {
    let asked = json!({"frameId": frame, "worldName": name});
    let made = connection.call("Page.createIsolatedWorld", asked, Some(session))?;
    let id = made.get("executionContextId").and_then(Value::as_i64);
    id.ok_or_else(|| failed("Page.createIsolatedWorld", "no context came back"))
}

pub(crate) fn isolated(
    connection: &mut Connection,
    tab: (&str, &str),
    expression: &str,
) -> Result<Value> {
    let reply = evaluate_in_read_world(connection, tab, expression, false)?;
    if let Some(thrown) = thrown(&reply) {
        let message = format!("a read threw: {thrown}");
        return Err(Error::maybe_ran(ErrorKind::Protocol, message));
    }
    Ok(value(reply.get("result").unwrap_or(&Value::Null)))
}

/// [`isolated`], with the page's user activation, and a throw is a `usage` failure: what a caller
/// passed, such as a wrong selector.
pub(crate) fn by_visitor(
    connection: &mut Connection,
    tab: (&str, &str),
    script: &str,
) -> Result<Value> {
    finished(&evaluate_in_read_world(connection, tab, script, true)?)
}

fn evaluate_in_read_world(
    connection: &mut Connection,
    tab: (&str, &str),
    expression: &str,
    user_gesture: bool,
) -> Result<Value> {
    let cached = connection.cached_world(tab.0, tab.1);
    let context = if let Some(id) = cached {
        id
    } else {
        let id = world(connection, tab, READ_WORLD)?;
        connection.cache_world(tab.0, tab.1, id);
        id
    };
    let ask = |id| {
        if user_gesture {
            json!({"expression": expression, "contextId": id, "returnByValue": true, "userGesture": true})
        } else {
            json!({"expression": expression, "contextId": id, "returnByValue": true})
        }
    };
    match connection.call("Runtime.evaluate", ask(context), Some(tab.0)) {
        Ok(reply) => Ok(reply),
        Err(failure) if cached.is_some() && never_ran(&failure) => {
            connection.forget_world(tab.0, tab.1);
            let id = world(connection, tab, READ_WORLD)?;
            connection.cache_world(tab.0, tab.1, id);
            connection.call("Runtime.evaluate", ask(id), Some(tab.0))
        }
        Err(failure) => Err(failure),
    }
}

/// Pages cannot tell `Runtime.evaluate` on a session without the `Runtime` domain from no
/// DevTools at all, so nothing turns that domain on.
pub(crate) fn evaluate(connection: &mut Connection, session: &str, script: &str) -> Result<Value> {
    let asked = json!({"expression": script, "awaitPromise": true, "returnByValue": true});
    let reply = connection.call("Runtime.evaluate", asked, Some(session));
    let reply = reply.map_err(|failure| Error {
        ran: true,
        ..failure
    })?;
    finished(&reply)
}

fn finished(reply: &Value) -> Result<Value> {
    if let Some(thrown) = thrown(reply) {
        let message = format!("the script threw: {thrown}");
        return Err(Error::maybe_ran(ErrorKind::Usage, message));
    }
    Ok(value(reply.get("result").unwrap_or(&Value::Null)))
}

fn value(result: &Value) -> Value {
    let plain = result.get("value");
    let value = plain.or_else(|| result.get("unserializableValue"));
    value.cloned().unwrap_or_default()
}

fn thrown(reply: &Value) -> Option<String> {
    let exception = reply.get("exceptionDetails")?;
    let said = ["/exception/description", "/exception/value", "/text"]
        .iter()
        .find_map(|at| exception.pointer(at)?.as_str());
    let first = said.and_then(|text| text.lines().next());
    Some(first.unwrap_or("script threw").to_owned())
}

/// Whether the page moved on to another document in the middle of a look, which took the world the
/// look ran in.
pub(crate) fn moved_on(failure: &Error) -> bool {
    let gone = [
        NO_CONTEXT,
        "Execution context was destroyed.",
        "Inspected target navigated or closed",
    ];
    failure.code == ErrorKind::Protocol && gone.iter().any(|gone| failure.message.ends_with(gone))
}

/// Whether the document was replaced before a script ran in it at all.
pub(crate) fn never_ran(failure: &Error) -> bool {
    failure.code == ErrorKind::Protocol && failure.message.ends_with(NO_CONTEXT)
}

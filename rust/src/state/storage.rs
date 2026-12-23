use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::browser::tab;
use crate::cdp::{Connection, Event};
use crate::error::{Error, ErrorKind, Result};
use crate::poll;
use crate::state::Item;

const CLOSE_POLL: Duration = Duration::from_millis(5);

pub(crate) struct Place<'a> {
    tab: &'a str,
    origin: &'a str,
}

impl<'a> Place<'a> {
    pub(crate) const fn new(tab: &'a str, origin: &'a str) -> Self {
        Self { tab, origin }
    }

    pub(crate) fn call(
        &self,
        connection: &mut Connection,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let id = json!({"securityOrigin": self.origin, "isLocalStorage": true});
        let mut params = params;
        if let Some(fields) = params.as_object_mut() {
            fields.insert("storageId".to_owned(), id);
        }
        connection.call(&format!("DOMStorage.{method}"), params, Some(self.tab))
    }

    pub(crate) fn items(&self, connection: &mut Connection) -> Result<Vec<Item>> {
        let reply = self.call(connection, "getDOMStorageItems", json!({}))?;
        let entries = reply.get("entries").cloned().unwrap_or_default();
        let failed = |error: serde_json::Error| format!("DOMStorage.getDOMStorageItems: {error}");
        serde_json::from_value(entries)
            .map_err(|error| Error::new(ErrorKind::Protocol, failed(error)))
    }

    pub(crate) fn set(&self, connection: &mut Connection, key: &str, value: &str) -> Result<()> {
        let item = json!({"key": key, "value": value});
        self.call(connection, "setDOMStorageItem", item).map(drop)
    }
}

/// An origin becomes a Fetch pattern, where `*` and `?` would match others, so only plain hosts
/// pass.
pub(crate) fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" => ":80",
        "https" => ":443",
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = host
        .strip_suffix(default_port)
        .unwrap_or(host)
        .to_ascii_lowercase();
    plain_host(&host).then(|| format!("{scheme}://{host}"))
}

fn plain_host(authority: &str) -> bool {
    let (name, port) = match authority.rsplit_once(':') {
        Some((name, port)) if !name.contains(':') || name.ends_with(']') => (name, Some(port)),
        _ => (authority, None),
    };
    let digits =
        port.is_none_or(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    let literal = name.strip_prefix('[').and_then(|v6| v6.strip_suffix(']'));
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.';
    let host = match literal {
        Some(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
        None => !name.is_empty() && name.bytes().all(allowed),
    };
    digits && host
}

/// `DOMStorage` only reaches origins that a frame shows.
pub(crate) fn at_origin<T>(
    connection: &mut Connection,
    (within, until): (Option<&str>, Instant),
    origin: &str,
    work: impl FnOnce(&mut Connection, &str) -> Result<T>,
) -> Result<T> {
    if origin_of(origin).as_deref() != Some(origin) {
        return Err(Error::new(
            ErrorKind::Usage,
            format!("not a web origin: {origin}"),
        ));
    }
    let blank = tab::create(connection, "about:blank", within, false)?;
    let outcome = serve_empty_page(connection, (&blank.id, origin), until);
    let outcome = outcome.and_then(|session| {
        let done = work(connection, &session);
        connection
            .call("Fetch.disable", json!({}), Some(&session))
            .ok();
        done
    });
    connection.cleanup("Target.closeTarget", json!({"targetId": blank.id}), None)?;
    let what = format!("close the empty page of {origin}");
    poll::wait(left(until), CLOSE_POLL, &what, || {
        let open = tab::list(connection, None)?;
        Ok(open.iter().all(|shown| shown.id != blank.id).then_some(()))
    })?;
    outcome
}

fn left(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}

fn serve_empty_page(
    connection: &mut Connection,
    (target, origin): (&str, &str),
    until: Instant,
) -> Result<String> {
    let session = connection.attach(target)?;
    let ours = Some(session.as_str());
    let pattern = json!({"patterns": [{"urlPattern": format!("{origin}/*")}]});
    connection.call("Fetch.enable", pattern, ours)?;
    connection.call("Page.enable", json!({}), ours)?;
    let url = format!("{origin}/");
    let navigating = connection.send("Page.navigate", json!({"url": url}), ours)?;
    let paused = |event: &Event| {
        let document = event.params.get("resourceType").and_then(Value::as_str) == Some("Document");
        event.method == "Fetch.requestPaused" && event.session.as_deref() == ours && document
    };
    let request = connection.wait_for(paused, left(until), "an empty page")?;
    let id = request.params.get("requestId").cloned().unwrap_or_default();
    let html = json!([{"name": "Content-Type", "value": "text/html"}]);
    let page = json!({"requestId": id, "responseCode": 200, "responseHeaders": html, "body": ""});
    connection.call("Fetch.fulfillRequest", page, ours)?;
    connection.reply(navigating, "Page.navigate", left(until))?;
    let loaded =
        |event: &Event| event.method == "Page.loadEventFired" && event.session.as_deref() == ours;
    connection.wait_for(loaded, left(until), "an empty page")?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::{at_origin, origin_of};
    use crate::browser::tab;
    use crate::poll;
    use crate::testing;

    #[test]
    fn the_tab_at_an_origin_is_gone_from_the_tab_list_when_the_work_is_done() {
        let browser = crate::launch().unwrap();
        let mut connection = browser.connection.clone();
        let before = tab::list(&mut connection, None).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        at_origin(
            &mut connection,
            (None, until),
            "http://127.0.0.1:1",
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(tab::list(&mut connection, None).unwrap(), before);
    }

    #[test]
    fn restoring_an_origin_pauses_no_request_of_another_tab_to_it() {
        let asked = Arc::new(AtomicUsize::new(0));
        let counting = Arc::clone(&asked);
        let site = testing::listen(move |stream| {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).ok();
            counting.fetch_add(
                usize::from(line.starts_with("GET /other")),
                Ordering::SeqCst,
            );
        });
        let origin = format!("http://127.0.0.1:{}", site.port());
        let browser = crate::launch().unwrap();
        let mut connection = browser.connection.clone();
        let until = Instant::now() + Duration::from_secs(10);
        let reached = at_origin(&mut connection, (None, until), &origin, |cdp, _| {
            let other = tab::create(cdp, &format!("{origin}/other"), None, false)?;
            let came = || (asked.load(Ordering::SeqCst) > 0).then_some(());
            let reached = poll::until(Duration::from_secs(5), Duration::from_millis(20), came);
            tab::close(cdp, &other)?;
            Ok(reached.is_some())
        });
        assert!(
            reached.unwrap(),
            "another tab's request was held by the restore"
        );
        at_origin(&mut connection, (None, until), "https://*", |_, _| Ok(())).unwrap_err();
    }

    #[test]
    fn origins_are_scheme_host_and_any_other_port() {
        let origin = |url| origin_of(url);
        let https = Some("https://shop.example".to_owned());
        assert_eq!(origin("https://Shop.Example/a?b#c"), https);
        assert_eq!(origin("https://shop.example:443/"), https);
        let port = origin("http://user:pw@127.0.0.1:8080/x");
        assert_eq!(port.as_deref(), Some("http://127.0.0.1:8080"));
        let v6 = origin("http://[::1]:8080/");
        assert_eq!(v6.as_deref(), Some("http://[::1]:8080"));
        let patterns = [
            "https://*",
            "https://*.shop.test/",
            "http://a b/",
            "http://shop\n.test/",
        ];
        let odd = ["http://shop.test:8o/", "https://[nope]/"];
        for other in ["about:blank", "data:text/html,x", "file:///tmp/x"]
            .iter()
            .chain(&patterns)
            .chain(&odd)
        {
            assert_eq!(origin(other), None);
        }
    }
}

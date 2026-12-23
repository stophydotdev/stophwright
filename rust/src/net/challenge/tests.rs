use serde_json::{Value, json};

use super::{Page, markers};

/// Every marker but those only the document can tell has a sign known before it is read: a
/// status, a header or a title. The rest name an element no ordinary page holds.
#[test]
fn every_marker_shows_in_the_response_or_title_or_is_a_gate() {
    let within = markers().into_iter().filter(super::Marker::within);
    let within: Vec<String> = within
        .map(|marker| format!("{} {}", marker.vendor, marker.kind))
        .collect();
    assert_eq!(
        within,
        ["cloudflare turnstile", "perimeterx press-and-hold"]
    );
    assert!(!super::may_show(
        "Shop",
        &json!({"status": 200, "headers": {}})
    ));
}

/// Signs count only with their statuses and each other; before the document is read, only a
/// page whose response and title leave a marker possible needs it read.
#[test]
fn markers_need_every_sign() {
    let table = markers();
    assert_eq!(table.len(), 22);
    let shown = |headers: Value, status, cookies: &str, selector: &str| {
        let at = table
            .iter()
            .position(|marker| marker.element.as_deref() == Some(selector));
        let mut page = Page::default();
        (page.headers, page.status, page.cookies) = (headers, status, cookies.to_owned());
        page.matched = (0..table.len()).map(|index| Some(index) == at).collect();
        page.marker().map_or_else(
            || "none".to_owned(),
            |marker| format!("{} ({})", marker.vendor, marker.kind),
        )
    };
    let turnstile = ".cf-turnstile, input[name='cf-turnstile-response']";
    let incapsula = "iframe[src*='/_Incapsula_Resource']";
    let cloudflare = json!({"Server": "cloudflare", "CF-RAY": "8f0-AMS"});
    let akamai = "ak_bmsc=1; bm_sz=ABCD~1";
    let found = [
        shown(json!({}), 403, "", turnstile),
        shown(json!({}), 200, "", turnstile),
        shown(cloudflare.clone(), 200, "", ""),
        shown(cloudflare, 503, "", ""),
        shown(json!({"cf-mitigated": "challenge"}), 403, "", ""),
        shown(json!({}), 200, "", incapsula),
        shown(json!({"X-Iinfo": "12-345 0NNN"}), 200, "", incapsula),
        shown(json!({}), 403, akamai, ""),
        shown(json!({}), 200, akamai, ""),
    ];
    let expected = "cloudflare (turnstile), none, none, cloudflare (block), cloudflare \
                    (challenge), none, imperva (block), akamai (block), none";
    assert_eq!(found.join(", "), expected);

    let outside = |headers: Value, status: u16, title: &str| {
        super::may_show(title, &json!({"headers": headers, "status": status}))
    };
    let server = json!({"server": "cloudflare"});
    assert!(!outside(server.clone(), 200, "Shop") && outside(server, 403, "Shop"));
    assert!(outside(json!({}), 200, "Just a moment...") && outside(json!({}), 202, "Shop"));
    assert!(outside(json!({"x-iinfo": "1"}), 200, "Shop"));
}

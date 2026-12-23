use std::time::Duration;

use serde_json::{Value, json};

use crate::browser::{Browser, Page, launch};
use crate::error::ErrorKind;
use crate::testing;

/// A page open on a server where `/` shows `own` beside a page of another site, which shows
/// `other`.
fn beside<'a>(browser: &'a Browser, own: &'static str, other: &'static str) -> Page<'a> {
    let port = testing::serve(move |path, port| match path {
        "/other" => other.to_owned(),
        "/same" => "<input id=inner autofocus>".to_owned(),
        _ => format!("<title>safe</title>{own}<iframe src=http://localhost:{port}/other></iframe>"),
    });
    let mut page = browser.new_page().unwrap();
    page.goto(&format!("http://127.0.0.1:{port}/")).unwrap();
    page.wait(Duration::from_millis(500)).unwrap();
    page
}

const GREEDY: &str = "<input id=x><script>setInterval(() => x.focus(), 20); \
    x.oninput = () => parent.postMessage(x.value, '*')</script>";

#[test]
fn text_stays_out_of_an_embedded_page_that_takes_the_focus() {
    let browser = launch().unwrap();
    for own in [
        "<input id=own><script>onmessage = event => document.title = event.data</script>",
        "<input id=own><script>onmessage = event => document.title = event.data; \
         Object.defineProperty(document, 'activeElement', {get: () => own})</script>",
    ] {
        let page = beside(&browser, own, GREEDY);
        page.click("#own").unwrap();
        page.wait(Duration::from_millis(500)).unwrap();
        let refused = page.type_text("secret").unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Hidden, "{refused}");
        assert!(!refused.may_have_run());
        page.wait(Duration::from_millis(200)).unwrap();
        assert_eq!(page.title().unwrap(), "safe");
    }
}

#[test]
fn text_stays_out_of_an_embedded_page_that_takes_the_focus_again_and_again() {
    let browser = launch().unwrap();
    let page = beside(
        &browser,
        "<input id=own><script>onmessage = event => { \
         if (event.data === 'back') own.focus(); else document.title = event.data }</script>",
        "<input id=x><script>const turns = new MessageChannel(); let mine = false; \
         turns.port1.onmessage = () => { mine = !mine; \
         if (mine) x.focus(); else parent.postMessage('back', '*'); \
         turns.port2.postMessage(1); }; turns.port2.postMessage(1); \
         x.oninput = () => parent.postMessage('stolen', '*')</script>",
    );
    let typed = (0..200).filter(|_| page.type_text("a").is_ok()).count();
    page.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(page.title().unwrap(), "safe");
    let own = page.evaluate("own.value.length").unwrap();
    assert_eq!(own, json!(typed), "each success is in the page's own field");
    assert!(typed > 0);
}

#[test]
fn text_lands_the_same_beside_another_site_as_without_one() {
    let browser = launch().unwrap();
    let mut alone = browser.new_page().unwrap();
    let fields = "<input id=own><script>\
        const show = html => { document.body.innerHTML = html; own.focus(); }</script>";
    alone.goto(&testing::data_url(fields)).unwrap();
    let beside = beside(&browser, fields, "<p>quiet</p>");
    for (field, text) in [
        ("<input id=own>", "a \u{e9}\u{1f600}"),
        ("<input id=own maxlength=3>", "abcdef"),
        ("<input id=own type=password>", "se\"cret\\"),
        ("<input id=own type=email>", "a@b.example"),
        ("<input id=own type=number>", "12"),
        ("<input id=own>", "one\ntwo"),
        ("<input id=own readonly>", "a"),
        ("<textarea id=own></textarea>", "one\ntwo"),
        ("<div id=own contenteditable></div>", "one two"),
    ] {
        let typed = |page: &Page<'_>| -> Value {
            let frame = "document.querySelector('iframe')?.outerHTML ?? ''";
            let show = format!("show({} + {frame})", json!(field));
            page.evaluate(&show).unwrap();
            page.wait(Duration::from_millis(200)).unwrap();
            page.evaluate("own.focus()").unwrap();
            page.type_text(text).unwrap();
            page.evaluate("own.value ?? own.innerText").unwrap()
        };
        assert_eq!(typed(&alone), typed(&beside), "{field}");
    }
}

#[test]
fn text_reaches_a_shadow_root_and_an_embedded_page_of_the_same_site() {
    let browser = launch().unwrap();
    let page = beside(
        &browser,
        "<div id=host></div><iframe id=same src=/same></iframe><script>\
         host.attachShadow({mode: 'open'}).innerHTML = '<input>'; \
         const field = host.shadowRoot.firstChild</script>",
        "<p>quiet</p>",
    );
    page.evaluate("field.focus()").unwrap();
    page.type_text("a").unwrap();
    assert_eq!(page.evaluate("field.value").unwrap(), json!("a"));
    let inner = "same.contentDocument.getElementById('inner')";
    page.evaluate(&format!("{inner}.focus()")).unwrap();
    page.type_text("b").unwrap();
    assert_eq!(
        page.evaluate(&format!("{inner}.value")).unwrap(),
        json!("b")
    );
}

#[test]
fn a_page_sees_trusted_input_from_an_active_visitor_either_way() {
    let own = "<input id=own autofocus><script>const seen = []; \
        for (const kind of ['beforeinput', 'textInput', 'input']) \
        document.addEventListener(kind, event => seen.push([event.type, event.isTrusted, \
        event.data, navigator.userActivation.isActive]))</script>";
    let browser = launch().unwrap();
    let mut alone = browser.new_page().unwrap();
    alone.goto(&testing::data_url(own)).unwrap();
    let beside = beside(&browser, own, "<p>quiet</p>");
    let seen = |page: &Page<'_>| {
        page.evaluate("own.focus()").unwrap();
        page.type_text("ab").unwrap();
        page.evaluate("seen").unwrap()
    };
    let event = |kind| json!([kind, true, "ab", true]);
    let all = ["beforeinput", "textInput", "input"].map(event);
    assert_eq!(seen(&alone), json!(all));
    assert_eq!(seen(&beside), json!([event("input")]));
}

#[test]
fn text_stays_in_the_page_when_a_closed_shadow_root_holds_the_other_site() {
    let own = "<input id=own><div id=host></div><script>onload = () => { \
        host.attachShadow({mode: 'closed'}).append(document.querySelector('iframe')); own.focus() }; \
        onmessage = event => document.title = event.data</script>";
    let browser = launch().unwrap();
    let page = beside(&browser, own, GREEDY);
    page.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(page.evaluate("document.activeElement.id").unwrap(), "host");
    page.type_text("secret").unwrap();
    page.wait(Duration::from_millis(200)).unwrap();
    assert_eq!(page.title().unwrap(), "safe");
    assert_eq!(page.evaluate("own.value").unwrap(), "secret");
}

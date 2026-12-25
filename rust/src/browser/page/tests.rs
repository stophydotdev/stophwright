use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::browser::{Browser, Context, Input, Launch, launch, tab};
use crate::cdp::Event;
use crate::cdp::read::{READ_WORLD, world};
use crate::error::ErrorKind;
use crate::testing;

#[test]
fn html_and_storage_are_measured_as_devtools_sends_them() {
    let mut browser = launch().unwrap();
    browser.caps.message = 64 << 20;
    browser.caps.html = 1 << 20;
    let mut page = browser.new_page().unwrap();
    page.goto("data:text/html,<p></p>").unwrap();
    let control = "document.querySelector('p').textContent = '\\u0001'.repeat(400000); 1";
    page.evaluate(control).unwrap();
    assert_eq!(
        page.html().err().map(|failure| failure.code),
        Some(ErrorKind::TooLarge)
    );
    drop(page);

    let stores = |_: &str, _: u16| {
        "<script>localStorage.setItem('k', '\\u00e9'.repeat(300000))</script>".to_owned()
    };
    let site = format!("http://127.0.0.1:{}/", testing::serve(stores));
    let context = browser.context(Context::default()).unwrap();
    let read = context.read_with(&site, Duration::from_secs(20), true);
    assert_eq!(
        read.err().map(|failure| failure.code),
        Some(ErrorKind::TooLarge)
    );
    assert_eq!(
        context.state().err().map(|failure| failure.code),
        Some(ErrorKind::TooLarge)
    );
}

#[test]
fn fifty_reads_share_one_named_isolated_world() {
    let browser = launch().unwrap();
    let mut page = browser.new_page().unwrap();
    page.goto("data:text/html,<p>hi").unwrap();
    let mut connection = browser.connection.clone();
    let tab = (page.attached.session.as_str(), page.tab.id.as_str());
    let first = world(&mut connection, tab, READ_WORLD).unwrap();
    for _ in 0..50 {
        page.html().unwrap();
    }
    assert_eq!(world(&mut connection, tab, READ_WORLD).unwrap(), first);
    let attached = json!({"targetId": page.tab.id, "flatten": true});
    let attached = connection
        .call("Target.attachToTarget", attached, None)
        .unwrap();
    let session = attached["sessionId"].as_str().unwrap().to_owned();
    connection
        .call("Runtime.enable", json!({}), Some(&session))
        .unwrap();
    let created = |event: &Event| {
        event.method == "Runtime.executionContextCreated"
            && event.session.as_deref() == Some(session.as_str())
    };
    let mut isolated = 0;
    while let Ok(event) = connection.wait_for(created, Duration::from_millis(500), "a world") {
        let default = event
            .params
            .pointer("/context/auxData/isDefault")
            .and_then(Value::as_bool);
        isolated += usize::from(default == Some(false));
    }
    assert_eq!(isolated, 1, "reads made a world each");
}

#[test]
fn a_page_waits_for_what_a_key_shows_and_captures_past_the_viewport() {
    let browser = launch().unwrap();
    let mut page = browser.new_page().unwrap();
    page.goto(&testing::data_url(
        "<input autofocus><div style='height:5000px'></div><p id=out hidden>done</p>\
         <script>document.querySelector('input').onkeydown = event => { \
         if (event.key === 'Enter') setTimeout(() => out.hidden = false, 200); }</script>",
    ))
    .unwrap();
    let hidden = page.wait_for("#out", Duration::from_millis(100));
    assert_eq!(
        hidden.err().map(|failure| failure.kind()),
        Some(ErrorKind::Timeout)
    );
    page.click("input").unwrap();
    page.press("Enter").unwrap();
    page.wait_for("#out", Duration::from_secs(10)).unwrap();
    let height = |png: Vec<u8>| u32::from_be_bytes(png[20..24].try_into().unwrap());
    assert!(height(page.screenshot_full().unwrap()) > height(page.screenshot().unwrap()));
}

#[test]
fn a_click_moves_the_mouse_there_first() {
    let browser = launch().unwrap();
    let mut page = browser.new_page().unwrap();
    page.goto(&testing::data_url(
        "<title></title><button>x</button><script>\
         for (const kind of ['mousemove', 'mousedown', 'mouseup', 'click']) \
         document.addEventListener(kind, () => document.title += kind + ',')</script>",
    ))
    .unwrap();
    page.click("button").unwrap();
    let seen = page.title().unwrap();
    let after = seen.trim_start_matches("mousemove,");
    assert!(after.len() < seen.len(), "{seen}");
    assert_eq!(after, "mousedown,mouseup,click,");
}

#[test]
fn the_mouse_and_keys_act_as_a_hand_does_unless_asked_to_be_fast() {
    let site = testing::data_url(
        "<input><button style='position:absolute;left:900px;top:600px'>x</button><script>\
         let moves = 0, down; const shortest = { p: Infinity, k: Infinity }; onpointermove = () => { moves++; }; \
         onpointerdown = onkeydown = event => { down = event.timeStamp; }; \
         onpointerup = onkeyup = event => { const of = event.type[0]; \
         shortest[of] = Math.min(shortest[of], event.timeStamp - down); };</script>",
    );
    for input in [Input::Human, Input::Fast] {
        let browser = Browser::launch(&Launch {
            input,
            ..Launch::default()
        });
        let browser = browser.unwrap();
        let mut page = browser.new_page().unwrap();
        page.goto(&site).unwrap();
        page.click("input").unwrap();
        for _ in 0..5 {
            page.press("a").unwrap();
        }
        page.click("button").unwrap();
        let human = input == Input::Human;
        let seen = page.evaluate("[shortest.p >= 38, shortest.k >= 38, moves > 5]");
        assert_eq!(seen.unwrap(), json!([human, human, human]), "{input:?}");
        assert_eq!(
            page.evaluate("document.querySelector('input').value")
                .unwrap(),
            "aaaaa"
        );
    }
}

#[test]
fn a_dropped_page_has_its_tab_and_its_own_context_gone_before_the_next_opens() {
    let browser = launch().unwrap();
    let mut connection = browser.connection.clone();
    let mut contexts = || {
        let listed = connection.call("Target.getBrowserContexts", json!({}), None);
        listed.unwrap()["browserContextIds"].clone()
    };
    let tabs = || {
        let open = tab::list(&mut browser.connection.clone(), None).unwrap();
        open.into_iter().map(|tab| tab.id).collect::<Vec<_>>()
    };
    let (kept, open) = (contexts(), tabs());

    let mut page = browser.new_page().unwrap();
    let leaving = "<script>onbeforeunload = () => 'stay'</script><button>x</button>";
    page.goto(&testing::data_url(leaving)).unwrap();
    page.click("button").unwrap();
    page.guard();
    let dropping = Instant::now();
    drop(page);
    let took = dropping.elapsed();
    assert!(
        took < Duration::from_millis(5),
        "closing held the caller {took:?}"
    );
    let next = browser.new_page().unwrap();
    assert_eq!(tabs().len(), open.len() + 1);
    drop(next);
    browser.connection.clone().closed(Duration::from_secs(2));
    assert_eq!(tabs(), open);
    assert_eq!(contexts(), kept);

    let context = browser.context(Context::default()).unwrap();
    let shared = contexts();
    let tabbed = context.new_page().unwrap();
    tabbed.guard();
    drop(tabbed);
    assert_eq!(tabs(), open);
    assert_eq!(contexts(), shared);
    assert_eq!(context.new_page().unwrap().title().unwrap(), "");
}

#[test]
fn a_page_whose_script_moves_it_on_while_it_is_parsed_loads_where_it_lands() {
    let site = testing::serve(|path, _| match path {
        "/" => "<script>location.replace('/next')</script><p>on the way</p>".to_owned(),
        _ => "<title>Next</title>".to_owned(),
    });
    let browser = launch().unwrap();
    let mut page = browser.new_page().unwrap();
    page.goto(&format!("http://127.0.0.1:{site}/")).unwrap();
    assert_eq!(page.title().unwrap(), "Next");
}

#[test]
fn a_page_reports_what_came_scrolls_and_refuses_to_click_what_has_no_size() {
    let site = format!(
        "http://127.0.0.1:{}/",
        testing::serve(|_, _| {
            "<p id=none style='display:none'>x</p><p style='height:5000px'>tall</p>".to_owned()
        })
    );
    let browser = launch().unwrap();
    let mut page = browser.new_page().unwrap();
    let blank = page.goto("data:text/html,<p>hi</p>").unwrap();
    assert_eq!(blank.content_type, "text/html");
    let came = page.goto(&site).unwrap();
    assert_eq!(
        (came.status, came.content_type.as_str()),
        (200, "text/html")
    );
    assert_eq!(page.challenge(Duration::ZERO).unwrap(), None);
    let hidden = page.click("#none").unwrap_err();
    assert_eq!(hidden.kind(), ErrorKind::Hidden, "{hidden}");
    let missing = page.click("#gone").unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound, "{missing}");
    page.scroll(600.0).unwrap();
    let limit = Duration::from_secs(5);
    let scrolled = crate::poll::until(limit, Duration::from_millis(50), || {
        let top = page.evaluate("scrollY").ok()?.as_f64()?;
        (top > 300.0).then_some(top)
    });
    assert!(scrolled.is_some());
}

#[test]
fn a_click_lands_on_a_page_that_scrolls_smoothly_and_the_page_cannot_see_the_look() {
    let browser = launch().unwrap();
    let mut page = browser.new_page().unwrap();
    page.goto(&testing::data_url(
        "<title>none</title><style>html { scroll-behavior: smooth } div { height: 4000px }</style>\
         <div></div><button onclick=\"document.title = 'hit'\">x</button><div></div><script>\
         document.querySelector = () => { document.title = 'seen'; return null }</script>",
    ))
    .unwrap();
    page.click("button").unwrap();
    assert_eq!(page.title().unwrap(), "hit");
    let wrong = page.click("[").unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Usage, "{wrong}");
    let far = page.wait(Duration::MAX).unwrap_err();
    assert_eq!(far.kind(), ErrorKind::Usage, "{far}");
}

#[test]
fn a_wait_lasts_through_the_pages_a_click_leads_to() {
    let port = testing::serve(|path, _| match path {
        "/end" => "<p id=done>x</p>".to_owned(),
        _ => "<a href=/hop>go</a><script>if (location.pathname === '/hop') \
              setTimeout(() => location = '/end', 30)</script>"
            .to_owned(),
    });
    let browser = launch().unwrap();
    for _ in 0..10 {
        let mut page = browser.new_page().unwrap();
        page.goto(&format!("http://127.0.0.1:{port}/")).unwrap();
        page.click("a").unwrap();
        page.wait_for("#done", Duration::from_secs(10)).unwrap();
    }
}

#[test]
fn a_page_has_a_mouse_and_its_popup_the_size_it_asked_for() {
    let pages = |_: &str, _: u16| {
        "<button onclick=\"popup = open('/', '', 'width=400,height=300,left=100,top=120')\">\
         </button>"
            .to_owned()
    };
    let site = format!("http://127.0.0.1:{}/", testing::serve(pages));
    let browser = launch().unwrap();
    let mut page = browser.new_page().unwrap();
    page.goto(&site).unwrap();
    let mouse = "matchMedia('(hover: hover) and (pointer: fine)').matches";
    assert_eq!(page.evaluate(mouse).unwrap(), true);
    page.click("button").unwrap();
    let seen = "[outerWidth, outerHeight, popup.outerWidth, popup.screenX, popup.screenY]";
    let expected = json!([1920, 1032, 400, 100, 120]);
    let opened = Instant::now();
    while page.evaluate(seen).ok().as_ref() != Some(&expected) {
        let shown = page.evaluate(seen);
        assert!(opened.elapsed() < Duration::from_secs(5), "{shown:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

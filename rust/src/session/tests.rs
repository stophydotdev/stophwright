use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::error::ErrorKind;
use crate::testing;
use crate::{Admission, Browser, Context, Launch};

const SECONDS: Duration = Duration::from_secs(20);

/// Shows the cookie and localStorage it found in its title, then sets both.
fn pages(_: &str, _: u16) -> String {
    "<title></title><script>document.title = (document.cookie || 'none') + ' ' + \
     (localStorage.getItem('k') || 'none'); document.cookie = 'sid=1'; \
     localStorage.setItem('k', 'v')</script>"
        .to_owned()
}

fn contexts(browser: &Browser) -> usize {
    let mut connection = browser.connection.clone();
    let listed = connection.call("Target.getBrowserContexts", json!({}), None);
    listed.unwrap()["browserContextIds"]
        .as_array()
        .map_or(0, Vec::len)
}

fn title(html: &str) -> &str {
    html.split("<title>")
        .nth(1)
        .unwrap()
        .split("</title>")
        .next()
        .unwrap()
}

#[test]
fn a_parked_session_holds_no_context_and_wakes_with_its_cookies_storage_and_page() {
    let page = format!("http://127.0.0.1:{}/app", testing::serve(pages));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let before = contexts(&browser);

    let mut far = browser.session(Context::default(), Duration::ZERO);
    let too_far = far.read(&page, Duration::MAX).err().unwrap();
    assert_eq!(too_far.code, ErrorKind::Usage, "{too_far}");
    assert!(far.wake(Duration::MAX).is_err() && far.parked());
    let context = browser.context(Context::default()).unwrap();
    context.read(&page, Duration::MAX).unwrap_err();
    drop(context);

    let mut busy = browser.session(Context::default(), Duration::from_secs(600));
    busy.read(&page, SECONDS).unwrap();
    assert!(!busy.park_if_idle().unwrap());

    let mut idle = browser.session(Context::default(), Duration::ZERO);
    assert_eq!(title(&idle.read(&page, SECONDS).unwrap().html), "none none");
    assert!(idle.park_if_idle().unwrap());
    assert_eq!(contexts(&browser), before + 1);
    assert_eq!(idle.saved().cookies[0].name, "sid");

    let woken = idle.wake(SECONDS).unwrap();
    let html = woken.state().unwrap();
    assert_eq!(html.origins[0].items[0].value, "v");
    assert_eq!(contexts(&browser), before + 2);
    let again = idle.read(&page, SECONDS).unwrap();
    assert_eq!(title(&again.html), "sid=1 v");
    assert_eq!(Value::from(idle.parked()), json!(false));
}

#[test]
fn a_session_waits_for_an_admission_slot_and_opens_nothing_without_one() {
    let page = format!("http://127.0.0.1:{}/app", testing::serve(pages));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let before = contexts(&browser);
    let admission = Admission::with_slots(1, 0, 0);
    let _taken = admission
        .enter(Instant::now() + Duration::from_secs(1))
        .unwrap();
    let mut session = browser
        .session(Context::default(), Duration::from_secs(600))
        .admitted_by(&admission);
    let refused = session
        .read(&page, Duration::from_millis(300))
        .err()
        .unwrap();
    assert!(refused.to_string().contains("no CPU slot"), "{refused}");
    assert_eq!(contexts(&browser), before);
}

static SLOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SERVED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn slow_pages(_: &str, _: u16) -> String {
    use std::sync::atomic::Ordering;
    if SLOW.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_secs(3));
    }
    SERVED.fetch_add(1, Ordering::SeqCst);
    "<title>App</title><p>ok</p>".to_owned()
}

#[test]
fn a_wake_that_failed_leaves_the_session_parked_and_the_retry_loads_the_page() {
    use std::sync::atomic::Ordering;
    let page = format!("http://127.0.0.1:{}/app", testing::serve(slow_pages));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let mut session = browser.session(Context::default(), Duration::ZERO);
    session.read(&page, SECONDS).unwrap();
    assert!(session.park_if_idle().unwrap());
    SLOW.store(true, Ordering::SeqCst);
    let late = session.wake(Duration::from_millis(800)).err().unwrap();
    assert_eq!(late.code, ErrorKind::Timeout);
    assert!(
        session.parked(),
        "a failed wake left a context with no page in it"
    );
    SLOW.store(false, Ordering::SeqCst);
    let before = SERVED.load(Ordering::SeqCst);
    session.wake(SECONDS).unwrap();
    assert!(
        SERVED.load(Ordering::SeqCst) > before,
        "the retry did not load the page"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_session_does_not_wake_without_room_in_memory() {
    let page = format!("http://127.0.0.1:{}/app", testing::serve(pages));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let before = contexts(&browser);
    let full = Admission::with_slots(3, 0, u64::MAX);
    let mut session = browser
        .session(Context::default(), Duration::from_secs(600))
        .admitted_by(&full);
    let refused = session
        .read(&page, Duration::from_millis(300))
        .err()
        .unwrap();
    assert!(refused.to_string().contains("no memory"), "{refused}");
    let woken = session.wake(Duration::from_millis(300)).err().unwrap();
    assert_eq!(woken.code, ErrorKind::Busy);
    assert_eq!(contexts(&browser), before);
}

#[test]
fn a_session_restores_and_reads_by_its_deadline_on_a_page_that_never_settles() {
    let never = |_: &str, _: u16| {
        std::thread::sleep(Duration::from_secs(60));
        String::new()
    };
    let page = format!("http://127.0.0.1:{}/", testing::serve(never));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let mut parked = crate::Parked::new(Context::default());
    parked.state.origins = (0..200)
        .map(|n| crate::Origin {
            origin: format!("http://127.0.0.1:{}", 20_000 + n),
            items: vec![crate::Item {
                name: "k".to_owned(),
                value: "v".to_owned(),
            }],
        })
        .collect();
    let deadline = Duration::from_secs(2);
    let mut session = browser.resume(parked, Duration::ZERO);
    let started = Instant::now();
    session.read(&page, deadline).unwrap_err();
    let took = started.elapsed();
    assert!(took < deadline + Duration::from_millis(250), "{took:?}");
}

#[test]
fn a_parked_session_keeps_the_storage_of_every_site_it_parked_on() {
    let port = testing::serve(pages);
    let browser = Browser::launch(&Launch::default()).unwrap();
    let mut session = browser.session(Context::default(), Duration::ZERO);
    let sites = ["127.0.0.1", "localhost"].map(|host| format!("http://{host}:{port}/"));
    for site in &sites {
        session.read(site, SECONDS).unwrap();
        session.park().unwrap();
    }
    assert_eq!(session.saved().origins.len(), 2);
    let again = session.read(&sites[0], SECONDS).unwrap();
    assert!(title(&again.html).ends_with(" v"), "{}", again.html);
}

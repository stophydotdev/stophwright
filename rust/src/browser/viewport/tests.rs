use serde_json::json;

use super::Viewport;
use crate::testing::proxies::Origin;
use crate::{Browser, Context, ErrorKind, Launch, testing};

const LOOK: &str = "const look = () => [navigator.userAgent.includes('; Android 10; K) '), \
    navigator.platform, navigator.maxTouchPoints, matchMedia('(pointer: coarse)').matches, \
    screen.width, screen.height, devicePixelRatio];";

/// Keeps what its first script and that of a cross-site iframe see.
fn site(path: &str, port: u16) -> String {
    if path == "/frame" {
        return format!("<script>{LOOK} parent.postMessage(look(), '*')</script>");
    }
    format!(
        "<!doctype html><meta name=viewport content='width=device-width'><script>{LOOK}
        const page = look(), size = [innerWidth, innerHeight];
        const frame = new Promise(done => onmessage = event => done(event.data));
        </script><body style='margin: 0; height: 3000px'>
        <iframe src=http://localhost:{port}/frame></iframe>"
    )
}

fn context((width, height): (u32, u32), mobile: bool) -> Context {
    Context {
        viewport: Some(Viewport {
            width,
            height,
            mobile,
        }),
        ..Context::default()
    }
}

fn size(png: &[u8]) -> [u32; 2] {
    [16, 20].map(|at| u32::from_be_bytes(png[at..at + 4].try_into().unwrap()))
}

#[test]
fn a_desktop_viewport_sizes_the_page_and_its_screenshots() {
    let site = format!("http://127.0.0.1:{}/", testing::serve(site));
    let browser = Browser::launch(&Launch::default()).unwrap();
    for (width, height) in [(1280, 720), (2560, 1440)] {
        let sized = context((width, height), false);
        let sized = browser.context(sized).unwrap();
        let mut page = sized.new_page().unwrap();
        page.goto(&site).unwrap();
        assert_eq!(page.evaluate("size").unwrap(), json!([width, height]));
        let screen = [width.max(1920), height.max(1080)];
        let desktop = json!([false, "Linux x86_64", 0, false, screen[0], screen[1], 1]);
        if cfg!(target_os = "linux") {
            assert_eq!(page.evaluate("page").unwrap(), desktop);
        }
        let beside_scrollbar = page.evaluate("document.documentElement.clientWidth");
        let full = size(&page.screenshot_full().unwrap());
        assert_eq!(json!(full), json!([beside_scrollbar.unwrap(), 3000]));
        assert_eq!(size(&page.screenshot().unwrap()), [width, height]);
        let after = page.evaluate("[innerWidth, innerHeight]").unwrap();
        assert_eq!(after, json!([width, height]), "a capture lost the size");
    }
}

#[test]
fn a_mobile_viewport_is_a_phone_to_the_server_and_to_every_script() {
    let origin = Origin::start();
    let site = format!("http://127.0.0.1:{}/", testing::serve(site));
    let browser = Browser::launch(&Launch::default()).unwrap();
    let phone = browser.context(context((412, 915), true)).unwrap();
    let mut page = phone.new_page().unwrap();
    page.goto(&format!("http://{}/", origin.address)).unwrap();
    let agent = page.evaluate("navigator.userAgent").unwrap();
    let agent = agent.as_str().unwrap();
    let desktop = &browser.stock.agent.as_ref().unwrap().name;
    let version = |name: &str| {
        let (_, after) = name.split_once(" Chrome/").unwrap();
        after.split(' ').next().unwrap().to_owned()
    };
    assert!(agent.ends_with(" Mobile Safari/537.36"), "{agent}");
    assert_eq!(version(agent), version(desktop));
    let head = origin.requests().remove(0);
    for sent in [
        format!("User-Agent: {agent}\r\n"),
        "sec-ch-ua-mobile: ?1\r\n".to_owned(),
        "sec-ch-ua-platform: \"Android\"\r\n".to_owned(),
    ] {
        assert!(head.contains(&sent), "{sent} is not in {head}");
    }
    let hints = "navigator.userAgentData.getHighEntropyValues(['model', 'uaFullVersion'])\
        .then(({mobile, platform, model, uaFullVersion}) => \
        [mobile, platform, model, uaFullVersion.split('.')[0] + '.0.0.0'])";
    assert_eq!(
        page.evaluate(hints).unwrap(),
        json!([true, "Android", "Pixel 8", version(agent)])
    );

    page.goto(&site).unwrap();
    let seen = json!([true, "Linux armv81", 5, true, 412, 915, 1]);
    assert_eq!(page.evaluate("page").unwrap(), seen);
    let frame = page.evaluate("frame").unwrap();
    assert_eq!(
        frame.as_array().unwrap()[..4],
        seen.as_array().unwrap()[..4]
    );
    assert_eq!(page.evaluate("size").unwrap(), json!([412, 915]));
    assert_eq!(size(&page.screenshot_full().unwrap()), [412, 3000]);
    assert_eq!(size(&page.screenshot().unwrap()), [412, 915]);
    let after = page.evaluate("[innerWidth, innerHeight, devicePixelRatio]");
    assert_eq!(after.unwrap(), json!([412, 915, 1]));
}

#[test]
fn a_viewport_without_a_size_is_refused() {
    let browser = Browser::launch(&Launch::default()).unwrap();
    let flat = context((1280, 0), false);
    let refused = browser.context(flat).err().unwrap();
    assert_eq!(refused.kind(), ErrorKind::Usage);
}

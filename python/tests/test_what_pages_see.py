from __future__ import annotations

import json
import re
from typing import TYPE_CHECKING, cast

import pytest

from stophwright.sync_api import BrowserContext, Page, sync_playwright

if TYPE_CHECKING:
    from pathlib import Path

WINDOW = """() => ({
  inner: [innerWidth, innerHeight],
  windowFitsScreen: outerWidth <= screen.width && outerHeight <= screen.height,
  frame: outerHeight > innerHeight && [0, 16].includes(outerWidth - innerWidth),
  screen: [screen.width, screen.height, screen.availHeight],
  scrollbar: innerWidth - document.documentElement.clientWidth,
  webdriver: navigator.webdriver,
  headless: /Headless/.test(navigator.userAgent),
})"""
DESKTOP = {
    "inner": [1280, 720],
    "windowFitsScreen": True,
    "frame": True,
    "screen": [1920, 1080, 1032],
    "scrollbar": 15,
    "webdriver": False,
    "headless": False,
}
CHROME_159 = """() => [
  'hrefTranslate' in HTMLAnchorElement.prototype,
  'globalPrivacyControl' in Navigator.prototype,
  ['fence', 'Fence', 'FencedFrameConfig', 'HTMLFencedFrameElement'].some((name) => name in window),
]"""
MANY_RENDERERS = 4
FRAME_MS = """() => new Promise((done) => {
  const start = performance.now();
  let frames = 0;
  const next = () => ++frames < 10
    ? requestAnimationFrame(next) : done((performance.now() - start) / 10);
  next();
})"""
SLOW_FRAME_MS = 200
STACK = """<h1>x</h1><script>
const find = document.querySelector.bind(document);
document.querySelector = (tag) => { window.stack = new Error().stack; return find(tag); };
</script>"""
RENDERER = """() => {
  const gl = document.createElement('canvas').getContext('webgl');
  return gl.getParameter(gl.getExtension('WEBGL_debug_renderer_info').UNMASKED_RENDERER_WEBGL);
}"""
LOGS = """<script>
window.reads = 0;
const watched = new Error();
Object.defineProperty(watched, 'name', { get() { window.reads += 1; return 'Error'; } });
console.debug(watched);
window.leaks = Object.keys(window).filter((name) => /playwright|binding/i.test(name));
</script>"""
FRAMES = """<title>All</title><iframe src="/next"></iframe>
<iframe srcdoc="<title>Inline</title>"></iframe><iframe></iframe>
<script>new Worker('/w.js')</script>"""
HINTS = """async () => {
  const asked = ['architecture', 'fullVersionList', 'uaFullVersion'];
  const { architecture, fullVersionList, uaFullVersion } =
    await navigator.userAgentData.getHighEntropyValues(asked);
  const full = fullVersionList.find(({ brand }) => brand === 'Chromium')?.version;
  return { architecture, full, uaFullVersion, userAgent: navigator.userAgent };
}"""
UNASKED = """<script>
const popup = open('about:blank');
for (let n = 0; n < 1000; n++) history.replaceState(n, '');
window.seen = [popup === null, history.state < 999];
</script>"""


def test_a_script_leaves_nothing_a_page_can_find(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.expose_function("double", lambda number: number * 2)
        page.route("**/logs", lambda route: route.fulfill(body=LOGS, content_type="text/html"))
        page.goto(f"{site}/logs")
        assert page.evaluate("[window.reads, window.leaks]") == [1, []]
        assert page.evaluate("double(21)") == 42
        page.set_content("<h1>Set</h1>")
        assert page.inner_text("h1") == "Set"
        browser.close()


def test_an_exposed_function_works_beside_a_message_listener(site: str) -> None:
    with sync_playwright() as p:
        p.chromium.launch().new_page().on("console", lambda _message: None)
        page = p.chromium.launch().new_page()
        page.expose_function("double", lambda number: number * 2)
        page.goto(site)
        assert page.evaluate("double(21)") == 42


def test_every_frame_and_worker_runs_a_script(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.route("**/w.js", lambda route: route.fulfill(body="self.stock = 5"))
        page.route("**/all", lambda route: route.fulfill(body=FRAMES, content_type="text/html"))
        with page.expect_worker() as worker:
            page.goto(f"{site}/all")
        assert worker.value.evaluate("stock") == 5
        titles = [frame.evaluate("document.title") for frame in page.frames]
        assert titles == ["All", "Next", "Inline", ""]
        browser.close()


def test_client_hints_agree_with_the_user_agent(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        for context in (browser.new_context(), browser.new_context(locale="de-DE")):
            page = context.new_page()
            page.goto(site)
            hints = cast("dict[str, str]", page.evaluate(HINTS))
            assert hints["full"] == hints["uaFullVersion"] == browser.version
            assert hints["full"].split(".")[0] in hints["userAgent"]
            assert hints["architecture"] in {"arm", "x86"}
        page = browser.new_context(user_agent="Mine/1.0").new_page()
        page.goto(site)
        hints = cast("dict[str, str]", page.evaluate(HINTS))
        assert hints["full"] == hints["uaFullVersion"] == browser.version
        browser.close()


def test_a_shared_worker_sees_what_its_page_sees(site: str) -> None:
    look = """async () => [
      (await navigator.userAgentData.getHighEntropyValues(['architecture'])).architecture,
      navigator.languages.join(), Intl.DateTimeFormat().resolvedOptions().timeZone,
    ]"""
    ask = "() => new Promise((done) => { new SharedWorker('/shared.js').port.onmessage = done })"
    with sync_playwright() as p:
        browser = p.chromium.launch()
        for locale, zone in (("de-DE", "Europe/Berlin"), ("ja-JP", "Asia/Tokyo")):
            page = browser.new_context(locale=locale, timezone_id=zone).new_page()
            page.goto(site)
            shared = cast("list[str]", page.evaluate(f"({ask})().then(({{ data }}) => data)"))
            assert shared == page.evaluate(look)
            assert shared[0]
            assert shared[1:] == [locale, zone]
        browser.close()


def test_every_kind_of_page_has_a_window_that_fits_its_screen(site: str, tmp_path: Path) -> None:
    def check(page: Page) -> None:
        page.goto(site)
        assert page.evaluate(WINDOW) == DESKTOP

    with sync_playwright() as p:
        browser = p.chromium.launch()
        check(browser.new_page())
        context = browser.new_context(locale="de-DE")
        check(context.new_page())
        check(context.new_page())
        browser.close()
        persistent = p.chromium.launch_persistent_context(tmp_path / "profile")
        check(persistent.pages[0])
        persistent.close()


def test_every_page_of_a_context_draws_at_full_speed_after_clicks(
    site: str, tmp_path: Path
) -> None:
    def check(context: BrowserContext) -> None:
        pages = [context.new_page() for _ in range(3)]
        for page in pages:
            page.goto(site)
        for page in pages:
            page.click("button")
            page.click("h1")
        assert max(cast("float", page.evaluate(FRAME_MS)) for page in pages) < SLOW_FRAME_MS
        pages[0].evaluate("document.cookie = 'a=b'")
        assert pages[2].evaluate("document.cookie") == "a=b"
        context.close()

    with sync_playwright() as p:
        browser = p.chromium.launch()
        check(browser.new_context())
        browser.close()
        check(p.chromium.launch(args=["--window-size=900,700"]).new_context())
        check(p.chromium.launch_persistent_context(tmp_path / "profile"))


def test_a_page_finds_the_names_that_chrome_has_and_none_that_it_dropped(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.goto(site)
        assert page.evaluate(CHROME_159) == [True, True, False]
        browser.close()


def test_a_closed_page_leaves_no_renderer_behind(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        context = browser.new_context()
        for _ in range(5):
            page = context.new_page()
            page.goto(site)
            page.close()
        session = browser.new_browser_cdp_session()
        running = json.dumps(session.send("SystemInfo.getProcessInfo"))
        assert running.count('"renderer"') < MANY_RENDERERS
        browser.close()


def test_a_popup_has_the_size_and_place_its_page_asked_for(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.goto(site)
        with page.expect_popup() as opened:
            page.evaluate("void open('/next', '', 'width=400,height=300,left=100,top=120')")
        assert opened.value.evaluate("[innerWidth, screenX, screenY]") == [400, 100, 120]
        browser.close()


def test_popups_and_floods_are_stopped(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.route(
            "**/unasked", lambda route: route.fulfill(body=UNASKED, content_type="text/html")
        )
        page.goto(f"{site}/unasked")
        assert page.evaluate("window.seen") == [True, True]
        browser.close()


def test_a_site_embedded_in_another_gets_its_own_storage(site: str) -> None:
    other = site.replace("127.0.0.1", "localhost")
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.goto(site)
        page.evaluate("localStorage.setItem('id', '1')")
        page.goto(other)
        page.set_content(f"<iframe src='{site}/next'></iframe>")
        frame = page.frame_locator("iframe").locator("html")
        assert frame.evaluate("() => localStorage.getItem('id')") is None
        browser.close()


@pytest.mark.parametrize("args", [[], ["--window-size=900,700"]])
def test_the_callers_viewport_and_switches_win(site: str, args: list[str]) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch(args=args)
        page = browser.new_page(viewport={"width": 800, "height": 600})
        page.goto(site)
        assert page.viewport_size == {"width": 800, "height": 600}
        assert cast("int", page.evaluate("innerWidth")) == 800
        page = browser.new_page()
        assert cast("int", page.evaluate("outerWidth")) in ({900} if args else {1280, 1296})
        page.set_viewport_size({"width": 700, "height": 500})
        assert cast("int", page.evaluate("innerWidth")) == 700
        browser.close()


def test_evaluate_looks_like_the_pages_own_script(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.route("**/stack", lambda route: route.fulfill(body=STACK, content_type="text/html"))
        page.goto(f"{site}/stack")
        page.evaluate("tag => document.querySelector(tag).textContent", "h1")
        stack = cast("str", page.evaluate("window.stack"))
        assert set(re.findall(r"\((.+?):\d+:\d+\)", stack)) == {f"{site}/stack"}
        browser.close()

from __future__ import annotations

from typing import TYPE_CHECKING

import pytest

from stophwright.sync_api import Page, Route, sync_playwright

if TYPE_CHECKING:
    from collections.abc import Iterator

SHOWN = """<title>Left</title><h1>Left</h1><iframe name=near src="/near"></iframe>
<iframe name=far src="http://example.test/far"></iframe><script>
window.loads = (window.loads || 0) + 1;
addEventListener('pageshow', (event) => { window.restored = event.persisted; });
const source = 'onmessage = () => postMessage(navigator.languages.join())';
window.worker = new Worker(URL.createObjectURL(new Blob([source])));
</script>"""
PAGES = {
    "shown": SHOWN,
    "near": "<p>near</p><iframe name=inner srcdoc='<p>inner</p>'></iframe>",
    "far": "<p>far</p>",
}
ASK_WORKER = """new Promise((resolve) => {
  worker.onmessage = ({ data }) => resolve(data);
  worker.postMessage('');
})"""

pytestmark = pytest.mark.parametrize("listens", [False, True], ids=["quiet", "listening"])


@pytest.fixture
def left(site: str, *, listens: bool) -> Iterator[Page]:
    """Shows a page that was opened, left and is ready to be gone back to."""

    def serve(route: Route) -> None:
        route.fulfill(body=PAGES[route.request.url.rpartition("/")[2]], content_type="text/html")

    with sync_playwright() as p:
        browser = p.chromium.launch(args=["--site-per-process"])
        page = browser.new_page(locale="de-DE")
        if listens:
            page.on("console", lambda _message: None)
        for name in PAGES:
            page.route(f"**/{name}", serve)
        page.expose_function("double", lambda number: number * 2)
        page.goto(f"{site}/shown")
        page.goto(f"{site}/next")
        yield page
        browser.close()


def test_going_back_shows_the_page_as_it_was_left(left: Page) -> None:
    assert left.go_back() is None
    assert left.evaluate("[loads, restored]") == [1, True]
    assert left.inner_text("h1") == "Left"
    left.go_forward()
    assert left.title() == "Next"
    left.evaluate("history.back()")
    left.wait_for_url("**/shown")
    left.wait_for_load_state("networkidle")
    assert left.evaluate("loads") == 1
    left.reload()
    assert left.evaluate("[loads, restored]") == [1, False]


def test_a_restored_page_has_its_iframes(left: Page) -> None:
    left.go_back()
    assert {frame.name for frame in left.frames} == {"", "near", "inner", "far"}
    for name in ("near", "inner", "far"):
        frame = left.frame(name=name)
        assert frame is not None
        assert frame.locator("p").first.inner_text() == name
        assert frame.evaluate("double(3)") == 6


def test_a_restored_page_has_functions_exposed_since(left: Page) -> None:
    left.expose_function("triple", lambda number: number * 3)
    left.go_back()
    assert left.evaluate("Promise.all([double(5), triple(5)])") == [10, 15]


def test_a_restored_worker_keeps_the_pages_language(left: Page) -> None:
    left.go_back()
    assert left.evaluate(ASK_WORKER) == left.evaluate("navigator.languages.join()") == "de-DE"
    assert left.workers[0].evaluate("1 + 1") == 2

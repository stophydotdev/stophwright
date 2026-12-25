from __future__ import annotations

import asyncio
from pathlib import Path
from typing import TYPE_CHECKING, cast

import pytest

import stophwright
from stophwright.async_api import async_playwright
from stophwright.sync_api import Error, Page, Route, sync_playwright

if TYPE_CHECKING:
    from collections.abc import Iterator

NOISY = """<!doctype html><title>Noisy</title><p>text</p><script>
console.log('early'); console.log(document.querySelector('p'));
const real = document.querySelector;
Document.prototype.querySelector = function (...args) {
  window.stack = new Error().stack; return real.apply(this, args);
};
setTimeout(() => {
  window.clicked = navigator.userActivation.hasBeenActive; console.log('late');
  throw new Error('broken');
}, 100);
</script>"""


@pytest.fixture
def noisy(site: str) -> Iterator[Page]:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        context = browser.new_context()
        context.set_default_timeout(5000)
        context.route(
            "**/noisy*", lambda route: route.fulfill(body=NOISY, content_type="text/html")
        )
        page = context.new_page()
        page.goto(f"{site}/noisy")
        yield page
        browser.close()


def _globals(page: Page) -> set[str]:
    return set(cast("list[str]", page.evaluate("Object.getOwnPropertyNames(window)")))


def test_an_exposed_function_is_all_that_a_page_gets(noisy: Page, site: str) -> None:
    noisy.goto(site)
    before = _globals(noisy)
    noisy.expose_function("double", lambda number: number * 2)
    assert _globals(noisy) - before == {"double"}
    assert noisy.evaluate("double(21)") == 42
    assert "[native code]" in noisy.evaluate("double.toString()")
    noisy.set_content("<p>new</p>")
    assert noisy.evaluate("double(4)") == 8
    noisy.reload()
    assert noisy.evaluate("double(5)") == 10


def test_playwright_leaves_no_name_and_no_click_in_a_page(noisy: Page) -> None:
    noisy.on("console", lambda _message: None)
    noisy.reload()
    noisy.wait_for_timeout(300)
    assert noisy.evaluate("window.clicked") is False
    noisy.evaluate("document.querySelector('p').id")
    stack = cast("str", noisy.evaluate("window.stack"))
    assert "UtilityScript" not in stack
    assert "evaluate" not in stack


def test_going_back_brings_iframes_and_exposed_functions(noisy: Page, site: str) -> None:
    noisy.context.route("**/framed", _framed)
    noisy.goto(f"{site}/framed")
    noisy.goto(site)
    noisy.expose_function("double", lambda number: number * 2)
    noisy.go_back()
    assert len(noisy.frames) == 3
    assert noisy.evaluate("double(3)") == 6


def _framed(route: Route) -> None:
    route.fulfill(body="<iframe src=/></iframe><iframe src=/></iframe>", content_type="text/html")


def test_popups_have_exposed_functions_from_their_first_script(noisy: Page, site: str) -> None:
    noisy.context.expose_function("double", lambda number: number * 2)
    noisy.context.add_init_script("window.early = typeof double")
    noisy.goto(site)
    for address in ("/", "", "about:blank"):
        with noisy.expect_popup() as popup:
            noisy.evaluate("address => { window.open(address) }", address)
        opened = popup.value
        assert opened.evaluate("[window.early, typeof double]") == ["function", "function"]
        assert opened.evaluate("double(4)") == 8


def test_a_call_from_a_popups_first_script_gets_its_answer(noisy: Page, site: str) -> None:
    calls = "<script>double(21).then(answer => document.title = answer)</script>"
    noisy.context.route(
        "**/calls", lambda route: route.fulfill(body=calls, content_type="text/html")
    )
    noisy.context.expose_function("double", lambda number: number * 2)
    noisy.goto(site)
    noisy.evaluate("document.querySelector('button').onclick = () => { window.open('/calls') }")
    with noisy.context.expect_page() as opened:
        noisy.click("button")
    opened.value.wait_for_function("document.title === '42'")


def test_a_function_reaches_every_page_that_just_opened(site: str) -> None:
    async def exposed_on(count: int) -> list[str]:
        async with async_playwright() as p:
            context = await (await p.chromium.launch()).new_context()

            async def kind_of_double() -> str:
                page = await context.new_page()
                await page.goto(site)
                await page.expose_function("double", lambda number: number * 2)
                return cast("str", await page.evaluate("typeof double"))

            return await asyncio.gather(*(kind_of_double() for _ in range(count)))

    assert set(asyncio.run(exposed_on(20))) == {"function"}


def test_a_page_cannot_reach_what_carries_exposed_functions(noisy: Page, site: str) -> None:
    noisy.goto(site)
    noisy.evaluate(
        """() => {
            window.caught = [];
            const real = EventTarget.prototype.dispatchEvent;
            EventTarget.prototype.dispatchEvent = function (event) {
                caught.push(event.type); return real.call(this, event);
            };
        }"""
    )
    noisy.expose_function("double", lambda number: number * 2)
    assert noisy.evaluate("double(4)") == 8
    assert noisy.evaluate("caught") == []


def test_the_next_site_cannot_read_the_last_address(noisy: Page, site: str) -> None:
    noisy.on("console", lambda _message: None)
    noisy.goto(f"{site}/noisy?token=abc")
    noisy.goto(site)
    noisy.evaluate("() => { window.probe = () => new Error().stack }")
    assert "token" not in noisy.evaluate("probe()")


def test_a_session_of_the_scripts_own_keeps_the_user_agent(noisy: Page, site: str) -> None:
    assert noisy.context.browser is not None
    page = noisy.context.browser.new_context(user_agent="Mine/1.0").new_page()
    page.goto(site)
    page.context.new_cdp_session(page)
    page.reload()
    assert page.evaluate("navigator.userAgent") == "Mine/1.0"


def test_a_session_of_the_scripts_own_hears_any_call_of_its_binding(noisy: Page) -> None:
    heard: list[str] = []
    session = noisy.context.new_cdp_session(noisy)
    session.on("Runtime.bindingCalled", lambda call: heard.append(call["payload"]))
    session.send("Runtime.enable")
    session.send("Runtime.addBinding", {"name": "tell"})
    noisy.evaluate("tell('plain text')")
    noisy.wait_for_timeout(100)
    assert heard == ["plain text"]


def test_content_that_names_playwrights_tag_is_set_like_any_other(noisy: Page) -> None:
    text = "--playwright--set--content--x--"
    noisy.set_content(f"<p>{text}</p>")
    assert noisy.inner_text("p") == text


def test_a_listener_never_hears_playwrights_own_messages(noisy: Page) -> None:
    heard: list[str] = []
    noisy.goto("about:blank")
    noisy.set_content("<p>one</p>")
    noisy.on("console", lambda message: heard.append(message.text))
    noisy.set_content("<script>console.log('two')</script>")
    noisy.wait_for_timeout(300)
    assert heard == ["two"]


def test_a_listener_does_not_hide_messages_from_before(noisy: Page) -> None:
    heard: list[str] = []
    noisy.wait_for_timeout(300)
    noisy.on("console", lambda message: heard.append(message.text))
    assert noisy.console_messages()[0].text == "early"
    assert heard == []


def test_messages_and_errors_from_before_anyone_listened_can_be_read(noisy: Page) -> None:
    noisy.wait_for_timeout(300)
    texts = [message.text for message in noisy.console_messages()]
    assert (texts[0], texts[-1]) == ("early", "late")
    assert [error.message for error in noisy.page_errors()] == ["broken"]


def test_errors_from_before_a_console_listener_can_still_be_read(noisy: Page) -> None:
    noisy.wait_for_timeout(300)
    noisy.on("console", lambda _message: None)
    assert [error.message for error in noisy.page_errors()] == ["broken"]


def test_an_error_listener_hears_a_page_that_loads_right_after(noisy: Page) -> None:
    noisy.wait_for_timeout(300)
    heard: list[str] = []
    noisy.on("pageerror", lambda error: heard.append(error.message))
    noisy.reload()
    noisy.wait_for_timeout(300)
    assert heard == ["broken"]


def test_a_console_listener_hears_a_page_that_loads_right_after(noisy: Page) -> None:
    noisy.wait_for_timeout(300)
    heard: list[str] = []
    noisy.on("console", lambda message: heard.append(message.text))
    noisy.reload()
    noisy.wait_for_timeout(300)
    assert (len(heard), heard[0], heard[-1]) == (3, "early", "late")


def test_frames_popups_and_workers_run_scripts_with_nobody_listening(noisy: Page) -> None:
    noisy.set_content("<iframe name=inner srcdoc='<b>inside</b>'></iframe>")
    frame = noisy.frame("inner")
    assert frame is not None
    assert frame.locator("b").inner_text() == "inside"
    with noisy.expect_popup() as popup:
        noisy.evaluate("() => { open('about:blank') }")
    assert popup.value.evaluate("1 + 1") == 2
    with noisy.expect_worker() as worker:
        noisy.evaluate("() => { new Worker(URL.createObjectURL(new Blob(['self.v = 5']))) }")
    assert worker.value.evaluate("self.v") == 5


def test_both_packages_ship_the_same_driver() -> None:
    ours = Path(stophwright.__file__).with_name("driver")
    theirs = Path(__file__).parents[2] / "node" / "driver"
    if not theirs.is_dir():
        pytest.skip("only in the repository")
    assert {file.name: file.read_bytes() for file in ours.iterdir()} == {
        file.name: file.read_bytes() for file in theirs.iterdir()
    }


def test_a_page_closed_while_its_mouse_moves_leaves_the_others_working(site: str) -> None:
    async def title_after_closing() -> str:
        async with async_playwright() as p:
            context = await (await p.chromium.launch()).new_context()
            closing, page = await context.new_page(), await context.new_page()
            await page.goto(site)
            moving = asyncio.ensure_future(closing.mouse.move(1200, 700))
            await asyncio.sleep(0.05)
            await closing.close()
            with pytest.raises(Error, match="closed"):
                await moving
            await page.click("button")
            return await page.title()

    assert asyncio.run(title_after_closing()) == "Clicked"

from __future__ import annotations

import platform
from typing import TYPE_CHECKING

import pytest

from stophwright.sync_api import Error, Route, TimeoutError, expect, sync_playwright

if TYPE_CHECKING:
    from pathlib import Path


def test_a_page_is_read_clicked_and_captured(site: str, tmp_path: Path) -> None:
    messages: list[str] = []
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.on("console", lambda message: messages.append(message.text))
        page.goto(site)
        assert page.evaluate("window.stock") == 3
        page.get_by_role("button", name="Buy").click()
        expect(page).to_have_title("Clicked")
        page.screenshot(path=tmp_path / "page.png")
        page.goto(f"{site}/next")
        page.go_back()
        expect(page.locator("h1")).to_have_text("Welcome")
        with pytest.raises(TimeoutError):
            page.click("#missing", timeout=100)
        browser.close()
    assert messages[0] == "ready"
    width, height = (1904, 937) if platform.system() == "Windows" else (1920, 945)
    size = (tmp_path / "page.png").read_bytes()[16:24]
    assert size == width.to_bytes(4) + height.to_bytes(4)


def test_two_contexts_keep_their_cookies_apart(site: str) -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch(headless=True)
        first, second = browser.new_context(), browser.new_context(user_agent="Mine/1.0")
        first.add_cookies([{"name": "who", "value": "first", "url": site}])
        pages = [first.new_page(), second.new_page()]
        for page in pages:
            page.goto(site)
        assert [page.evaluate("document.cookie") for page in pages] == ["who=first", ""]
        assert pages[1].evaluate("navigator.userAgent") == "Mine/1.0"
        browser.close()


def test_a_persistent_context_keeps_its_storage(site: str, tmp_path: Path) -> None:
    with sync_playwright() as p:
        for expected in (None, "kept"):
            context = p.chromium.launch_persistent_context(tmp_path / "profile", headless=True)
            page = context.pages[0]
            page.goto(site)
            assert page.evaluate("localStorage.getItem('note')") == expected
            page.evaluate("localStorage.setItem('note', 'kept')")
            context.close()


def test_downloads_routes_init_scripts_and_exposed_functions_work(
    site: str, tmp_path: Path
) -> None:
    def fulfill(route: Route) -> None:
        route.fulfill(body="routed")

    with sync_playwright() as p:
        browser = p.chromium.launch()
        context = browser.new_context(accept_downloads=True)
        context.add_init_script("window.early = 1")
        page = context.new_page()
        page.route("**/api", fulfill)
        page.expose_function("double", lambda number: number * 2)
        page.goto(site)
        assert page.evaluate("fetch('/api').then(answer => answer.text())") == "routed"
        assert page.evaluate("double(21)") == 42
        assert page.evaluate("window.early") == 1
        with page.expect_download() as download:
            page.get_by_text("Report").click()
        download.value.save_as(tmp_path / "report.txt")
        browser.close()
    assert (tmp_path / "report.txt").read_text(encoding="utf-8") == "total 12"


def test_start_and_stop_work_without_a_with_block(site: str) -> None:
    p = sync_playwright().start()
    browser = p.chromium.launch()
    page = browser.new_page(**p.devices["Pixel 7"])
    page.goto(site)
    assert page.viewport_size == p.devices["Pixel 7"]["viewport"]
    browser.close()
    p.stop()


def test_playwrights_own_errors_keep_their_words() -> None:
    with (
        sync_playwright() as p,
        pytest.raises(Error, match=r"^BrowserType\.launch: .* executable doesn't exist at /none"),
    ):
        p.chromium.launch(executable_path="/none")


def test_a_missing_browser_is_one_line_that_names_the_command(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    monkeypatch.setenv("PLAYWRIGHT_BROWSERS_PATH", str(tmp_path))
    missing = "^Chromium is not installed. Run this once: stophwright install$"
    with sync_playwright() as p, pytest.raises(Error, match=missing):
        p.chromium.launch()


def test_browsers_that_are_not_a_chromium_refuse_to_launch() -> None:
    with sync_playwright() as p:
        for other in (p.firefox, p.webkit):
            with pytest.raises(Error, match=f"For {other.name}, import from playwright"):
                other.launch()
            with pytest.raises(Error, match=f"For {other.name}, import from playwright"):
                other.launch_persistent_context("")
        with pytest.raises(Error, match="For channel 'moz-firefox', import from playwright"):
            p.chromium.launch(channel="moz-firefox")

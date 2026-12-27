from __future__ import annotations

import asyncio
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import TYPE_CHECKING, ClassVar, cast

import pytest

from stophwright import _profiles
from stophwright.async_api import async_playwright
from stophwright.async_api import open_profile as open_profile_async
from stophwright.sync_api import Error, open_profile, sync_playwright

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

    from stophwright.sync_api import ProxySettings

LOOKUP = "http://geo.test/geo.json"
SEEN = """() => [
  Intl.DateTimeFormat().resolvedOptions().timeZone, navigator.language,
  screen.width, screen.height, outerWidth, outerHeight, screenX, screenY,
]"""


class _Proxy(BaseHTTPRequestHandler):
    """Answers for every site itself. Playwright's own requests come through a tunnel."""

    protocol_version: str = "HTTP/1.1"
    asked: ClassVar[list[str]] = []
    place: ClassVar[bytes] = b""
    status: ClassVar[int] = 200

    def do_CONNECT(self) -> None:
        self.send_response(200)
        self.end_headers()

    def do_GET(self) -> None:
        looks = self.headers["host"].startswith("geo.test")
        if looks:
            self.asked.append(self.path)
        body = self.place if looks else b"<!doctype html><title>Shop</title>"
        self.send_response(self.status if looks else 200)
        self.send_header("content-type", "text/html")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002 the base's name
        pass


@pytest.fixture
def proxy(monkeypatch: pytest.MonkeyPatch) -> Iterator[ProxySettings]:
    monkeypatch.setattr(_profiles, "GEOJS", LOOKUP)
    monkeypatch.setattr(_Proxy, "asked", [])
    berlin = b'{"timezone": "Europe/Berlin", "country_code": "DE"}'
    monkeypatch.setattr(_Proxy, "place", berlin)
    monkeypatch.setattr(_Proxy, "status", 200)
    with ThreadingHTTPServer(("127.0.0.1", 0), _Proxy) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        yield {"server": f"http://127.0.0.1:{server.server_port}"}
        server.shutdown()


def _kept(folder: Path) -> dict[str, object]:
    text = (folder / _profiles.KEPT).read_text(encoding="utf-8")
    return cast("dict[str, object]", json.loads(text))


@pytest.mark.usefixtures("site")
def test_a_profile_keeps_its_place_screen_and_logins(proxy: ProxySettings, tmp_path: Path) -> None:
    with sync_playwright() as p:
        for run in range(2):
            context = open_profile(p, tmp_path / "me", proxy)
            page = context.pages[0]
            page.goto("http://shop.test/")
            kept = _kept(tmp_path / "me")
            width, height = cast("int", kept["width"]), cast("int", kept["height"])
            screen = [width, height, width, height - _profiles.TASKBAR, 0, 0]
            assert page.evaluate(SEEN) == ["Europe/Berlin", "de-DE", *screen]
            assert page.evaluate("localStorage.run ?? null") == (str(run - 1) if run else None)
            page.evaluate("(run) => { localStorage.run = run }", run)
            context.close()
        assert len(_Proxy.asked) == 1


@pytest.mark.usefixtures("site")
def test_another_user_name_is_another_place(proxy: ProxySettings, tmp_path: Path) -> None:
    async def visit(proxy: ProxySettings, **options: object) -> object:
        async with async_playwright() as p:
            context = await open_profile_async(p, tmp_path, proxy, **options)
            await context.pages[0].goto("http://shop.test/")
            seen = cast("list[object]", await context.pages[0].evaluate(SEEN))
            await context.close()
            return seen[:2]

    assert asyncio.run(visit(proxy)) == ["Europe/Berlin", "de-DE"]
    _Proxy.place = b'{"timezone": "Asia/Tokyo", "country_code": "JP"}'
    other: ProxySettings = {**proxy, "username": "jp", "password": "secret"}
    assert asyncio.run(visit(other)) == ["Asia/Tokyo", "ja-JP"]
    assert "secret" not in str(_kept(tmp_path))
    third: ProxySettings = {**proxy, "username": "fr"}
    own = asyncio.run(visit(third, locale="fr-FR", timezone_id="Europe/Paris"))
    assert own == ["Europe/Paris", "fr-FR"]
    assert len(_Proxy.asked) == 2


def test_an_answer_without_a_place_opens_nothing(proxy: ProxySettings, tmp_path: Path) -> None:
    folder = tmp_path / "new"
    with sync_playwright() as p:
        berlin = _Proxy.place
        for status, answer in (
            (200, b"<h1>Blocked</h1>"),
            (200, b"[]"),
            (200, b'{"timezone": "", "country_code": "DE"}'),
            (200, b'{"timezone": null, "country_code": "DE"}'),
            (503, berlin),
        ):
            _Proxy.status, _Proxy.place = status, answer
            with pytest.raises(Error, match="did not say where the proxy is"):
                open_profile(p, folder, proxy)
    assert not folder.exists()


@pytest.mark.usefixtures("site")
def test_a_failed_open_keeps_the_running_profile(proxy: ProxySettings, tmp_path: Path) -> None:
    with sync_playwright() as p:
        context = open_profile(p, tmp_path, proxy)
        kept = _kept(tmp_path)
        with pytest.raises(Error):
            open_profile(p, tmp_path, {**proxy, "username": "other"})
        assert _kept(tmp_path) == kept
        context.close()


@pytest.mark.usefixtures("site")
def test_the_place_is_asked_through_a_bypassed_proxy(proxy: ProxySettings, tmp_path: Path) -> None:
    with sync_playwright() as p:
        open_profile(p, tmp_path, {**proxy, "bypass": "geo.test"}).close()
    assert len(_Proxy.asked) == 1


@pytest.mark.usefixtures("site")
def test_a_password_in_the_server_is_not_kept(proxy: ProxySettings, tmp_path: Path) -> None:
    server = proxy.get("server", "").replace("//", "//user:secret@")
    with sync_playwright() as p:
        for _ in range(2):
            open_profile(p, tmp_path, {"server": server}).close()
    assert _kept(tmp_path)["server"] == proxy.get("server")
    assert len(_Proxy.asked) == 1


def test_the_callers_options_win() -> None:
    profile = _profiles.Profile(1600, 900)
    ready = profile.options(None, {"args": ["--window-size=800,600"], "locale": "nl-NL"})
    assert cast("list[str]", ready["args"])[-1] == "--window-size=800,600"
    assert ready["locale"] == "nl-NL"
    assert "timezone_id" not in ready
    assert "args" not in profile.options(None, {"headless": False})

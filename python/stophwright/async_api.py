"""Playwright's async API, starting a browser that looks like a person's.

Everything here is ``playwright.async_api``, except that ``chromium`` launches with the
filter in ``driver/`` and that ``firefox`` and ``webkit``, which it cannot filter, refuse to.
"""

from __future__ import annotations

from pathlib import Path
from typing import TYPE_CHECKING, NoReturn, cast

from playwright import async_api as _playwright
from playwright.async_api import *
from playwright.async_api import Expect
from playwright.async_api._context_manager import PlaywrightContextManager
from playwright.async_api._generated import (
    APIResponseAssertions,
    LocatorAssertions,
    PageAssertions,
)

from stophwright import _driver, _options, _profiles

if TYPE_CHECKING:
    from collections.abc import Awaitable, Callable

__all__: list[str] = []
__all__ += _playwright.__all__
__all__ += [
    "APIResponseAssertions",
    "Expect",
    "LocatorAssertions",
    "PageAssertions",
    "PlaywrightContextManager",
    "open_profile",
]


class _Browser(_playwright.Browser):
    async def new_context(self, **options: object) -> _playwright.BrowserContext:
        start = cast("Callable[..., Awaitable[_playwright.BrowserContext]]", super().new_context)
        return await start(**_options.context_options(options))

    async def new_page(self, **options: object) -> _playwright.Page:
        start = cast("Callable[..., Awaitable[_playwright.Page]]", super().new_page)
        return await start(**_options.context_options(options))


class _Chromium(_playwright.BrowserType):
    async def launch(self, **options: object) -> _playwright.Browser:
        start = cast("Callable[..., Awaitable[_playwright.Browser]]", super().launch)
        ready = _options.launch_options(options)
        try:
            browser = await start(**ready)
        except _playwright.Error as error:
            _options.raise_explained(error, ready)
        browser.__class__ = _Browser
        return browser

    async def launch_persistent_context(
        self, user_data_dir: object, **options: object
    ) -> _playwright.BrowserContext:
        start = cast(
            "Callable[..., Awaitable[_playwright.BrowserContext]]",
            super().launch_persistent_context,
        )
        ready = _options.context_options(_options.launch_options(options))
        try:
            return await start(user_data_dir, **ready)
        except _playwright.Error as error:
            _options.raise_explained(error, ready)


class _OtherBrowser(_playwright.BrowserType):
    async def launch(self, **options: object) -> NoReturn:
        _options.refuse(self.name)

    async def launch_persistent_context(self, user_data_dir: object, **options: object) -> NoReturn:
        _options.refuse(self.name)


_Browser.__name__, _Chromium.__name__ = "Browser", "BrowserType"


class _ContextManager(PlaywrightContextManager):
    async def __aenter__(self) -> _playwright.Playwright:
        with _driver.filtered():
            playwright = await super().__aenter__()
        playwright.chromium.__class__ = _Chromium
        playwright.firefox.__class__ = _OtherBrowser
        playwright.webkit.__class__ = _OtherBrowser
        return playwright


def async_playwright() -> PlaywrightContextManager:
    """Return Playwright's own context manager, with ``chromium`` filtered."""
    return _ContextManager()


async def open_profile(
    playwright: _playwright.Playwright,
    folder: str | Path,
    proxy: _playwright.ProxySettings | None = None,
    **options: object,
) -> _playwright.BrowserContext:
    """Open a profile that keeps its logins, its screen, and the place of its proxy.

    The first time, and when the proxy's server or user name changes, this asks GeoJS, an
    outside service, through the proxy where it is. ``locale`` and ``timezone_id`` together skip
    that. The options are those of ``launch_persistent_context``, and win over what this picks.
    """
    folder = Path(folder)
    profile = _profiles.read(folder)
    if proxy is not None and profile.needs_place(proxy, options):
        request = await playwright.request.new_context(proxy={**proxy, "bypass": ""})
        try:
            answer = await request.get(_profiles.GEOJS)
            profile = profile.moved(proxy, answer.status, await answer.body())
        finally:
            await request.dispose()
    ready = profile.options(proxy, options)
    start = cast(
        "Callable[..., Awaitable[_playwright.BrowserContext]]",
        playwright.chromium.launch_persistent_context,
    )
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    context = await start(folder, **ready)
    try:
        profile.write(folder)
    except OSError:
        await context.close()
        raise
    return context

"""Playwright's sync API, starting a browser that looks like a person's.

Everything here is ``playwright.sync_api``, except that ``chromium`` launches with the
filter in ``driver/`` and that ``firefox`` and ``webkit``, which it cannot filter, refuse to.
"""

from __future__ import annotations

from typing import TYPE_CHECKING, NoReturn, cast

from playwright import sync_api as _playwright
from playwright.sync_api import *
from playwright.sync_api import Expect
from playwright.sync_api._context_manager import PlaywrightContextManager
from playwright.sync_api._generated import (
    APIResponseAssertions,
    LocatorAssertions,
    PageAssertions,
)

from stophwright import _driver, _options

if TYPE_CHECKING:
    from collections.abc import Callable

__all__: list[str] = []
__all__ += _playwright.__all__
__all__ += [
    "APIResponseAssertions",
    "Expect",
    "LocatorAssertions",
    "PageAssertions",
    "PlaywrightContextManager",
]


class _Browser(_playwright.Browser):
    def new_context(self, **options: object) -> _playwright.BrowserContext:
        start = cast("Callable[..., _playwright.BrowserContext]", super().new_context)
        return start(**_options.context_options(options))

    def new_page(self, **options: object) -> _playwright.Page:
        start = cast("Callable[..., _playwright.Page]", super().new_page)
        return start(**_options.context_options(options))


class _Chromium(_playwright.BrowserType):
    def launch(self, **options: object) -> _playwright.Browser:
        start = cast("Callable[..., _playwright.Browser]", super().launch)
        ready = _options.launch_options(options)
        try:
            browser = start(**ready)
        except _playwright.Error as error:
            _options.raise_explained(error, ready)
        browser.__class__ = _Browser
        return browser

    def launch_persistent_context(
        self, user_data_dir: object, **options: object
    ) -> _playwright.BrowserContext:
        start = cast("Callable[..., _playwright.BrowserContext]", super().launch_persistent_context)
        ready = _options.context_options(_options.launch_options(options))
        try:
            return start(user_data_dir, **ready)
        except _playwright.Error as error:
            _options.raise_explained(error, ready)


class _OtherBrowser(_playwright.BrowserType):
    def launch(self, **options: object) -> NoReturn:
        _options.refuse(self.name)

    def launch_persistent_context(self, user_data_dir: object, **options: object) -> NoReturn:
        _options.refuse(self.name)


_Browser.__name__, _Chromium.__name__ = "Browser", "BrowserType"


class _ContextManager(PlaywrightContextManager):
    def __enter__(self) -> _playwright.Playwright:
        with _driver.filtered():
            playwright = super().__enter__()
        playwright.chromium.__class__ = _Chromium
        playwright.firefox.__class__ = _OtherBrowser
        playwright.webkit.__class__ = _OtherBrowser
        return playwright


def sync_playwright() -> PlaywrightContextManager:
    """Return Playwright's own context manager, with ``chromium`` filtered."""
    return _ContextManager()

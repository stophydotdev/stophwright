"""Filters what Playwright's driver sends the browser. The filter itself is in ``driver/``."""

from __future__ import annotations

import os
from contextlib import contextmanager
from pathlib import Path
from typing import TYPE_CHECKING, cast

from playwright._impl import transport
from playwright._impl.channel_owner import ChannelOwner

if TYPE_CHECKING:
    from collections.abc import Callable, Generator

ERROR_EVENTS = ("pageerror", "weberror")
"""Playwright sends these events unasked, so its driver never learns that a script listens."""

YOUNG_HEAP_MB = 1
"""Node.js lets this grow to 16 MB, which a process that only forwards messages never needs."""

DRIVER_ENV = "get_driver_env"
SUBSCRIBE = "_update_subscription"
"""Private parts of Playwright, replaced below."""

_open_blocks: list[None] = []
"""Not a ``ContextVar``: Playwright's sync API starts the driver in a greenlet, which sees none."""

_playwright_env = cast("Callable[[], dict[str, str]]", getattr(transport, DRIVER_ENV))
_subscribe = cast("Callable[[ChannelOwner, str, bool], None]", getattr(ChannelOwner, SUBSCRIBE))


@contextmanager
def filtered() -> Generator[None]:
    """Filter the driver that starts in this block, and no other: a script may use both."""
    _open_blocks.append(None)
    try:
        yield
    finally:
        _open_blocks.pop()


def cache_dir() -> Path:
    """Return the folder for what can be made again."""
    xdg = Path(os.environ.get("XDG_CACHE_HOME", ""))
    return (xdg if xdg.is_absolute() else Path.home() / ".cache") / "stophwright"


def driver_env() -> dict[str, str]:
    """Replace Playwright's ``get_driver_env``."""
    env = _playwright_env()
    if not _open_blocks:
        return env
    start = Path(__file__).with_name("driver") / "start.cjs"
    own = f'--require "{start.as_posix()}" --max-semi-space-size={YOUNG_HEAP_MB}'
    theirs = env.get("NODE_OPTIONS", "")
    return {
        **env,
        "NODE_OPTIONS": f"{own} {theirs}".strip(),
        "STOPHWRIGHT_NODE_OPTIONS": theirs,
        "STOPHWRIGHT_DRIVER_CACHE": os.fspath(cache_dir() / "driver"),
    }


def subscribe(owner: ChannelOwner, event: str, enabled: bool) -> None:  # noqa: FBT001
    """Subscribe error listeners to the console as well, which the driver does learn of."""
    if enabled and str(event) in ERROR_EVENTS:
        _subscribe(owner, "console", enabled)
    _subscribe(owner, event, enabled)


setattr(transport, DRIVER_ENV, driver_env)
setattr(ChannelOwner, SUBSCRIBE, subscribe)

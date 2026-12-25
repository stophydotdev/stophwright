"""Changes to the options a caller gives Playwright."""

from __future__ import annotations

import os
from typing import TYPE_CHECKING, NoReturn, TypeAlias, cast

from playwright.sync_api import Error

from stophwright import _sandbox, _switches

if TYPE_CHECKING:
    from collections.abc import Mapping

Options: TypeAlias = "dict[str, object]"

EMULATION = ("viewport", "no_viewport", "screen", "device_scale_factor", "is_mobile")
"""Context options that set the size of a page."""

VIDEO_SIZE = {"width": 800, "height": 450}
"""The size of Playwright's videos, which a page with no viewport would change."""

INPUTS = ("human", "fast")
"""How the mouse and the keys act: as a hand does, or as fast as the browser takes them."""

CHANNELS = ("chrome", "chromium")
"""How the names of the channels start that are a Chromium."""


def launch_options(options: Mapping[str, object]) -> Options:
    """Make Playwright's launch options start a browser that looks like a person's.

    The caller's ``args`` come last, as Chromium lets the last of two switches win. Playwright
    leaves out an ignored switch even where the caller gives it, so those are not ignored.
    """
    channel = cast("str | None", options.get("channel"))
    if channel is not None and not channel.startswith(CHANNELS):
        refuse(f"channel {channel!r}")
    given_input = options.get("input", "human")
    if given_input not in INPUTS:
        message = f"input is {given_input!r}, but it can only be 'human' or 'fast'."
        raise Error(message)
    headless = options.get("headless") is not False
    ignored = options.get("ignore_default_args")
    sandbox = options.get("chromium_sandbox")
    given = cast("list[str]", options.get("args") or [])
    chosen = ignored is True or any(arg.startswith(_switches.WEBRTC_POLICY) for arg in given)
    return {
        **{name: value for name, value in options.items() if name != "input"},
        **_chromium(options),
        "args": [
            *_switches.switches(headless=headless, human=given_input == "human"),
            *([] if chosen else _switches.WEBRTC_PROXY_ONLY),
            *given,
        ],
        "ignore_default_args": ignored is True
        or [
            *(switch for switch in _switches.OBSERVABLE if switch not in given),
            *cast("list[str]", ignored or []),
        ],
        "chromium_sandbox": True if sandbox is None else sandbox,
    }


def context_options(options: Mapping[str, object]) -> Options:
    """Drop Playwright's default viewport, which emulates a screen smaller than the window on it.

    The window that ``launch_options`` opens has the same page area for real.
    """
    if any(options.get(name) is not None for name in EMULATION):
        return {**options}
    films = options.get("record_video_dir") is not None
    size = {"record_video_size": options.get("record_video_size") or VIDEO_SIZE} if films else {}
    return {**options, **size, "no_viewport": True}


def raise_explained(error: Error, options: Mapping[str, object]) -> NoReturn:
    """Raise an error that says what to change on this machine, else ``error`` itself."""
    sandboxed = options["chromium_sandbox"] is True
    explained = _missing_browser(error, options) or (
        _sandbox.sandbox_error(error, _sandbox.this_host()) if sandboxed else None
    )
    if explained is not None:
        raise explained from error
    raise error


def _missing_browser(error: Error, options: Mapping[str, object]) -> Error | None:
    """Leave Playwright's own error where ``stophwright install`` would not help."""
    missing = options.get("channel") == "chromium" and "Executable doesn't exist" in error.message
    return (
        Error("Chromium is not installed. Run this once: stophwright install") if missing else None
    )


def refuse(browser: str) -> NoReturn:
    """Refuse to launch a browser that is not a Chromium."""
    message = (
        "stophwright starts Chromium and Google Chrome."
        f" For {browser}, import from playwright instead."
    )
    raise Error(message)


def _chromium(options: Mapping[str, object]) -> Options:
    """Start all of Chromium: Playwright's default without a window is a smaller browser."""
    if options.get("channel") or options.get("executable_path"):
        return {}
    given = cast("Mapping[str, object] | None", options.get("env"))
    env = os.environ if given is None else given
    return {"channel": "chromium", "env": {**env, **_switches.BRAND_KEYS}}

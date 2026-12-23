"""Explains why Chromium's sandbox could not start."""

from __future__ import annotations

import os
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING

from playwright.sync_api import Error

if TYPE_CHECKING:
    from collections.abc import Callable


@dataclass(frozen=True)
class Host:
    """The parts of a machine that decide whether Chromium's sandbox can start."""

    platform: str
    uid: int | None
    read_setting: Callable[[str], str | None]


def this_host() -> Host:
    """Describe this machine."""
    uid = os.geteuid() if hasattr(os, "geteuid") else None
    return Host(platform=sys.platform, uid=uid, read_setting=_read_setting)


def _read_setting(path: str) -> str | None:
    try:
        return Path(path).read_text(encoding="utf-8").strip()
    except OSError:
        return None


_NAMESPACE_BLOCKERS = (
    (
        "/proc/sys/kernel/unprivileged_userns_clone",
        "0",
        "unprivileged user namespaces are off (kernel.unprivileged_userns_clone = 0)",
    ),
    (
        "/proc/sys/user/max_user_namespaces",
        "0",
        "user namespaces are off (user.max_user_namespaces = 0)",
    ),
    (
        "/proc/sys/kernel/apparmor_restrict_unprivileged_userns",
        "1",
        "AppArmor blocks unprivileged user namespaces (apparmor_restrict_unprivileged_userns = 1)",
    ),
)


def sandbox_blocker(host: Host) -> str | None:
    """Name what stops Chromium's sandbox on ``host``, if anything does."""
    if not host.platform.startswith("linux"):
        return None
    if host.uid == 0:
        return "this process runs as root, and Chromium refuses to sandbox a root browser"
    for path, value, cause in _NAMESPACE_BLOCKERS:
        if host.read_setting(path) == value:
            return cause
    return None


class SandboxError(Error):
    """Chromium reported that its sandbox could not start."""


_SANDBOX_FAILURES = (
    "Running as root without --no-sandbox is not supported",
    "No usable sandbox!",
    "The SUID sandbox helper binary was found, but is not configured correctly",
    "The SUID sandbox helper binary is missing",
    "Failed to move to new namespace",
)


def sandbox_error(error: BaseException, host: Host) -> SandboxError | None:
    """Turn a sandbox failure into an error that says how to fix it. Ignore any other."""
    text = str(error)
    if not any(failure in text for failure in _SANDBOX_FAILURES):
        return None
    blocker = sandbox_blocker(host)
    cause = "" if blocker is None else f": {blocker}"
    message = (
        f"Chromium could not start its sandbox{cause}. Run as a non-root user with user"
        " namespaces enabled, or pass chromium_sandbox=False to launch without the sandbox."
    )
    return SandboxError(message)

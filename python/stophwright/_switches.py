"""The Chromium switches that undo what Playwright's defaults show a page."""

from __future__ import annotations

import platform

BRAND_KEYS = {
    "GOOGLE_API_KEY": "no",
    "GOOGLE_DEFAULT_CLIENT_ID": "no",
    "GOOGLE_DEFAULT_CLIENT_SECRET": "no",
}
"""Without these variables Chromium turns translation off, and links lose ``hrefTranslate``.

The caller's own would do too, but the browser would send them to Google. Google Chrome has them
built in.
"""

OBSERVABLE = (
    "--disable-back-forward-cache",
    "--disable-component-extensions-with-background-pages",
    "--disable-field-trial-config",
    "--disable-ipc-flooding-protection",
    "--disable-popup-blocking",
    "--hide-scrollbars",
)
"""Playwright's default switches that a page can measure."""

FEATURES_OFF = (
    "AvoidUnnecessaryBeforeUnloadCheckSync",
    "DestroyProfileOnBrowserClose",
    "HttpsUpgrades",
    "HttpsFirstBalancedModeAutoEnable",
    "LensOverlay",
    "MediaRouter",
    "PaintHolding",
    "AvoidCorsURLLoaderRestartOnRedirect",
    "TcpPortRandomizationWin",
    "OptimizationHints",
    "NetworkTimeServiceQuerying",
    "AimEnabled",
    "PreconnectToSearch",
    "SpareRendererForSitePerProcess",
    "ApiContextualTasksPrivate",
    "NetworkServiceSandbox",
    "TrackEmptyRendererProcessesForReuse",
)
"""Chromium reads only the last ``--disable-features``, so this list replaces Playwright's.

It leaves out ``ThirdPartyStoragePartitioning``, which a page can measure, and adds three that cost
a renderer each: ``SpareRendererForSitePerProcess``, kept ready for a site nobody asked for,
``ApiContextualTasksPrivate``, an extension page of its own for every context, and
``TrackEmptyRendererProcessesForReuse``, which keeps the renderer of every closed page.
``NetworkServiceSandbox``, a trial on Windows and off in Chromium's releases, cancels the first load
of a new profile.
"""

UNSEEN_TOOLBAR = ("WebUIOmniboxPopup", "WebUIReloadButton")
"""Parts of the toolbar that take a renderer of their own, off where nobody sees the window."""

SCREEN = "--screen-info={0,0 1920x1080 workAreaBottom=48}"
"""A common desktop screen with a taskbar. Headless Chromium's own is 800 by 600."""

WHOLE_SCREEN = "--window-size=1920,1032"
"""All of ``SCREEN`` but its taskbar, as in a maximized window.

Its page is 1920 by 945, and on Windows 1904 by 937.
"""

WINDOW = f"--window-size={'1296,808' if platform.system() == 'Windows' else '1280,800'}"
"""A window for a screen of unknown size.

Its page is 1280 by 713, as detection pages know 1280 by 720 for Playwright's own. Windows counts an
unseen border of 8 pixels at the sides and the bottom.
"""

FILTERED = "--stophwright"
"""Asks the filter in ``driver/`` to take this browser. It removes the switch before the start."""

NOT_AUTOMATED = "--disable-blink-features=AutomationControlled"
"""Leaves ``navigator.webdriver`` false, as in a browser that a person started."""

WEBRTC_POLICY = ("--webrtc-ip-handling-policy=", "--force-webrtc-ip-handling-policy=")
WEBRTC_PROXY_ONLY = [f"{policy}disable_non_proxied_udp" for policy in WEBRTC_POLICY]
"""Keeps WebRTC from going around a proxy, which would show a page the machine's own address.

It is on without a proxy too, as a context may bring one after the browser has started. The second
is for ``chrome-headless-shell``, which takes no notice of the first.
"""


def switches(*, headless: bool) -> list[str]:
    """Return the switches to add to one launch."""
    features = [*FEATURES_OFF, *(UNSEEN_TOOLBAR if headless else ())]
    return [
        FILTERED,
        NOT_AUTOMATED,
        f"--disable-features={','.join(features)}",
        *([WHOLE_SCREEN, SCREEN] if headless else [WINDOW]),
    ]

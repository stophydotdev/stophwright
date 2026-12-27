"""What ``open_profile`` picks for a profile, and keeps in its folder."""

from __future__ import annotations

import json
import random
import re
from dataclasses import asdict, dataclass, replace
from http import HTTPStatus
from typing import TYPE_CHECKING, TypedDict, cast

from playwright.sync_api import Error

if TYPE_CHECKING:
    from collections.abc import Mapping
    from pathlib import Path

    from playwright.sync_api import ProxySettings

    from stophwright._options import Options

GEOJS = "https://get.geojs.io/v1/ip/geo.json"
"""Answers with the time zone and country of the address that asks.

It is the service of the Rust package. It serves only HTTPS, so the proxy cannot change the answer.
"""

SCREENS = (
    (1366, 768),
    (1440, 900),
    (1600, 900),
    (1680, 1050),
    (1920, 1080),
    (1920, 1200),
    (2560, 1440),
)
"""Common desktop screens at a scale of 100%."""

TASKBAR = 48
"""The height that ``_switches.SCREEN`` leaves for a taskbar as well."""

COUNTRIES = {
    "ar": "AE BH DZ EG IQ JO KW LB QA SA TN",
    "az": "AZ",
    "bg": "BG",
    "bn": "BD",
    "cs": "CZ",
    "da": "DK",
    "de": "AT CH DE",
    "el": "CY GR",
    "es": "AR BO CL CO CR DO EC ES GT HN MX NI PA PE PR PY SV UY VE",
    "et": "EE",
    "fa": "IR",
    "fi": "FI",
    "fr": "FR LU MA",
    "he": "IL",
    "hr": "HR",
    "hu": "HU",
    "hy": "AM",
    "id": "ID",
    "is": "IS",
    "it": "IT",
    "ja": "JP",
    "ka": "GE",
    "ko": "KR",
    "lt": "LT",
    "lv": "LV",
    "mk": "MK",
    "ms": "MY",
    "nb": "NO",
    "nl": "BE NL",
    "pl": "PL",
    "pt": "BR PT",
    "ro": "MD RO",
    "ru": "BY KZ RU",
    "sk": "SK",
    "sl": "SI",
    "sq": "AL",
    "sr": "RS",
    "sv": "SE",
    "th": "TH",
    "tr": "TR",
    "uk": "UA",
    "uz": "UZ",
    "vi": "VN",
    "zh": "CN HK TW",
}
"""Where most browsers use each language, as in the Rust package. Others use English."""

LANGUAGES = {country: name for name, places in COUNTRIES.items() for country in places.split()}

KEPT = "stophwright.json"
ZONE = re.compile(r"[\w+-]+(?:/[\w+-]+)*", re.ASCII)
COUNTRY = re.compile(r"[A-Z]{2}")


class _Kept(TypedDict):
    width: int
    height: int
    server: str
    username: str
    timezone: str
    locale: str


@dataclass(frozen=True)
class Profile:
    """A screen, and the place of the proxy that ``server`` and ``username`` name."""

    width: int
    height: int
    server: str = ""
    username: str = ""
    timezone: str = ""
    locale: str = ""

    def write(self, folder: Path) -> None:
        """Keep the profile beside Chromium's own files."""
        draft = folder / f"{KEPT}.tmp"
        draft.write_text(json.dumps(asdict(self)), encoding="utf-8")
        draft.replace(folder / KEPT)

    def fits(self, proxy: ProxySettings) -> bool:
        """Say whether the place is this proxy's. A user name often picks the country."""
        return (self.server, self.username) == _login(proxy)

    def needs_place(self, proxy: ProxySettings, options: Mapping[str, object]) -> bool:
        """Say whether to ask where the proxy is. A caller who names both has no need to."""
        return not self.fits(proxy) and not (options.get("locale") and options.get("timezone_id"))

    def moved(self, proxy: ProxySettings, status: int, body: bytes) -> Profile:
        """Take the place of a proxy from the answer of ``GEOJS``."""
        try:
            place = cast("dict[str, object]", json.loads(body))
            zone, country = place["timezone"], place["country_code"]
        except (ValueError, KeyError, TypeError):
            zone = country = None
        if not (
            status == HTTPStatus.OK
            and isinstance(zone, str)
            and isinstance(country, str)
            and ZONE.fullmatch(zone)
            and COUNTRY.fullmatch(country)
        ):
            message = f"{GEOJS} did not say where the proxy is. It answered with status {status}."
            raise Error(message)
        server, username = _login(proxy)
        return replace(
            self,
            server=server,
            username=username,
            timezone=zone,
            locale=f"{LANGUAGES.get(country, 'en')}-{country}",
        )

    def options(self, proxy: ProxySettings | None, options: Mapping[str, object]) -> Options:
        """Add the profile to the caller's options, which win."""
        ready: Options = {}
        if proxy is not None:
            ready["proxy"] = proxy
            if self.fits(proxy):
                ready |= {"timezone_id": self.timezone, "locale": self.locale}
        ready |= options
        if options.get("headless") is not False:
            ready["args"] = [
                "--window-position=0,0",
                f"--screen-info={{0,0 {self.width}x{self.height} workAreaBottom={TASKBAR}}}",
                f"--window-size={self.width},{self.height - TASKBAR}",
                *cast("list[str]", options.get("args") or []),
            ]
        return ready


def _login(proxy: ProxySettings) -> tuple[str, str]:
    server = re.sub(r"^([\w+.-]+://)?.*@", r"\1", proxy.get("server", ""))
    return server, proxy.get("username") or ""


def read(folder: Path) -> Profile:
    """Read the profile of a folder, or pick a new one."""
    try:
        kept = (folder / KEPT).read_text(encoding="utf-8")
    except FileNotFoundError:
        return Profile(*random.choice(SCREENS))  # noqa: S311 nothing secret depends on it
    return Profile(**cast("_Kept", json.loads(kept)))

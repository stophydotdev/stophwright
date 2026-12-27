from __future__ import annotations

from typing import cast

import pytest

from stophwright import _sandbox
from stophwright._options import context_options, launch_options, raise_explained
from stophwright._sandbox import Host, SandboxError
from stophwright._switches import BRAND_KEYS, OBSERVABLE, WEBRTC_PROXY_ONLY
from stophwright.sync_api import Error


def test_the_callers_launch_options_stay_and_their_switches_come_last() -> None:
    given = {
        "proxy": {"server": "http://127.0.0.1:1"},
        "env": {"TZ": "Asia/Tokyo", "TMPDIR": "/mine", "GOOGLE_API_KEY": "mine"},
        "headless": False,
        "args": ["--lang=de"],
        "ignore_default_args": ["--mute-audio"],
    }
    ready = launch_options(given)
    args = cast("list[str]", ready["args"])
    assert args[-3:] == [*WEBRTC_PROXY_ONLY, "--lang=de"]
    assert not any(arg.startswith("--screen-info") for arg in args)
    assert ready["ignore_default_args"] == [*OBSERVABLE, "--mute-audio"]
    assert ready["chromium_sandbox"] is True
    assert ready["env"] == {**BRAND_KEYS, "TZ": "Asia/Tokyo", "TMPDIR": "/mine"}
    assert {name: ready[name] for name in ("proxy", "headless")} == {
        name: given[name] for name in ("proxy", "headless")
    }
    everything = launch_options({"executable_path": "/chrome", "ignore_default_args": True})
    assert everything["ignore_default_args"] is True
    own = launch_options({"args": ["--webrtc-ip-handling-policy=default"]})
    for ready in (everything, own):
        assert not set(WEBRTC_PROXY_ONLY) & set(cast("list[str]", ready["args"]))
    observable = launch_options({"args": [OBSERVABLE[0]]})
    assert observable["ignore_default_args"] == [*OBSERVABLE[1:]]


def test_without_a_browser_of_their_own_the_caller_gets_all_of_chromium() -> None:
    plain = launch_options({})
    args = cast("list[str]", plain["args"])
    assert plain["channel"] == "chromium"
    assert BRAND_KEYS.items() <= cast("dict[str, str]", plain["env"]).items()
    assert "--disable-blink-features=AutomationControlled" in args
    assert launch_options({"env": {}})["env"] == BRAND_KEYS
    for own in ({"channel": "chrome"}, {"executable_path": "/chrome"}):
        ready = launch_options(own)
        assert {name: ready.get(name) for name in own} == own
        assert "env" not in ready
    with pytest.raises(Error, match="import from playwright instead"):
        launch_options({"channel": "moz-firefox"})


def test_only_a_context_with_no_size_of_its_own_uses_the_real_window() -> None:
    assert context_options({"locale": "de-DE"}) == {"locale": "de-DE", "no_viewport": True}
    films = {"record_video_dir": "/films"}
    assert context_options(films)["record_video_size"] == {"width": 800, "height": 450}
    given: list[dict[str, object]] = [
        {"viewport": {"width": 1, "height": 1}},
        {"device_scale_factor": 2},
        {"no_viewport": False},
    ]
    for sized in given:
        assert context_options(sized) == sized


@pytest.mark.parametrize(("own", "fps"), [({}, 60), ({"record_video_fps": 25}, 25)])
def test_a_video_has_60_pictures_a_second_unless_the_caller_chose(
    own: dict[str, object], fps: int
) -> None:
    films: dict[str, object] = {"record_video_dir": "/films", **own}
    assert context_options(films)["record_video_fps"] == fps
    sized = {**films, "viewport": {"width": 1, "height": 1}}
    assert context_options(sized) == {**sized, "record_video_fps": fps}


def test_a_sandbox_failure_names_the_opt_out_unless_the_caller_took_it(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(_sandbox, "this_host", lambda: Host("linux", 0, lambda _path: None))
    failure = Error("No usable sandbox!")
    with pytest.raises(SandboxError, match=r"runs as root.*chromium_sandbox=False") as raised:
        raise_explained(failure, launch_options({"executable_path": "/chrome"}))
    assert raised.value.__cause__ is failure
    off = launch_options({"executable_path": "/chrome", "chromium_sandbox": False})
    with pytest.raises(Error, match="No usable sandbox!") as unchanged:
        raise_explained(failure, off)
    assert unchanged.value is failure


def test_only_a_missing_chromium_names_our_command() -> None:
    missing = Error("Executable doesn't exist at /x")
    with pytest.raises(Error, match="Run this once: stophwright install"):
        raise_explained(missing, launch_options({}))
    with pytest.raises(Error, match="at /x"):
        raise_explained(missing, launch_options({"channel": "chromium-headless-shell"}))

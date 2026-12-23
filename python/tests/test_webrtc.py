from __future__ import annotations

import contextlib
import socket
import threading
from typing import TYPE_CHECKING, cast

import pytest

from stophwright.sync_api import BrowserContext, Playwright, sync_playwright

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

GATHER = """async (port) => {
  const iceServers = [{ urls: `stun:127.0.0.1:${port}` }];
  const connection = new RTCPeerConnection({ iceServers });
  const found = [];
  const done = new Promise((resolve) => {
    connection.onicecandidate = ({ candidate }) => {
      if (candidate) found.push(candidate.candidate);
      else resolve();
    };
    setTimeout(resolve, 3000);
  });
  connection.createDataChannel('data');
  await connection.setLocalDescription();
  await done;
  return found;
}"""


@pytest.fixture
def stun() -> Iterator[tuple[int, list[bytes]]]:
    heard: list[bytes] = []
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as server:
        server.bind(("127.0.0.1", 0))
        server.settimeout(0.1)
        ended = threading.Event()

        def listen() -> None:
            while not ended.is_set():
                with contextlib.suppress(TimeoutError):
                    heard.append(server.recv(2048))

        thread = threading.Thread(target=listen)
        thread.start()
        yield cast("tuple[str, int]", server.getsockname())[1], heard
        ended.set()
        thread.join()


def _open(p: Playwright, where: str, proxy: str, profile: Path) -> BrowserContext:
    if where == "launch":
        return p.chromium.launch(proxy={"server": proxy}).new_context()
    if where == "context":
        return p.chromium.launch().new_context(proxy={"server": proxy})
    return p.chromium.launch_persistent_context(profile, proxy={"server": proxy})


@pytest.mark.parametrize("where", ["launch", "context", "persistent"])
def test_webrtc_never_goes_around_a_proxy(
    site: str, stun: tuple[int, list[bytes]], tmp_path: Path, where: str
) -> None:
    port, heard = stun
    with sync_playwright() as p:
        page = _open(p, where, site, tmp_path / "profile").new_page()
        page.goto("http://shop.test/")
        assert page.evaluate(GATHER, port) == []
    assert heard == []


def test_the_caller_can_give_webrtc_its_own_policy(
    site: str, stun: tuple[int, list[bytes]]
) -> None:
    port, heard = stun
    with sync_playwright() as p:
        page = p.chromium.launch(args=["--webrtc-ip-handling-policy=default"]).new_page()
        page.goto(site)
        assert page.evaluate(GATHER, port) != []
    assert heard != []

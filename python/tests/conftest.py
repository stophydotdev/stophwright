from __future__ import annotations

import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import TYPE_CHECKING
from urllib.parse import urlsplit

import pytest

from stophwright.sync_api import sync_playwright

if TYPE_CHECKING:
    from collections.abc import Iterator

PAGES = {
    "/": b"""<!doctype html><title>Shop</title><body style="height:3000px">
<h1>Welcome</h1><button onclick="document.title='Clicked'">Buy</button>
<a href="/report.txt" download>Report</a><script>console.log('ready'); window.stock = 3</script>""",
    "/report.txt": b"total 12",
    "/next": b"<!doctype html><title>Next</title>",
    "/shared.js": b"""onconnect = async ({ ports: [port] }) => port.postMessage([
  (await navigator.userAgentData.getHighEntropyValues(['architecture'])).architecture,
  navigator.languages.join(), Intl.DateTimeFormat().resolvedOptions().timeZone])""",
}
TYPES = {".txt": "text/plain", ".js": "text/javascript"}


class _Pages(BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        """Answer as a proxy too, which is asked for a whole address."""
        body = PAGES.get(urlsplit(self.path).path)
        self.send_response(404 if body is None else 200)
        self.send_header("content-type", TYPES.get(Path(self.path).suffix, "text/html"))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002 the base's name
        pass


@pytest.fixture(scope="session")
def site() -> Iterator[str]:
    server = ThreadingHTTPServer(("127.0.0.1", 0), _Pages)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{server.server_port}"
    server.shutdown()


def pytest_collection_modifyitems(items: list[pytest.Item]) -> None:
    with sync_playwright() as p:
        has_chromium = Path(p.chromium.executable_path).is_file()
    for item in items:
        if "site" in getattr(item, "fixturenames", ()) and not has_chromium:
            item.add_marker(pytest.mark.skip(reason="needs `stophwright install`"))

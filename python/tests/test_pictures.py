from __future__ import annotations

import base64
from typing import cast

from stophwright.sync_api import CDPSession, sync_playwright

COLOURS = "".join(
    f"<p style='background:linear-gradient(90deg,hsl({row * 9} 70% 60%),white)'>{row}</p>"
    for row in range(40)
)
SETTLES_MS = 1000
"""On macOS a page can hear one ``resize`` up to 0.2 seconds after its window opened."""

WATCH = """() => {
  window.seen = [];
  for (const type of ['resize', 'blur', 'focus']) addEventListener(type, () => seen.push(type));
  document.addEventListener('visibilitychange', () => seen.push('visibility'));
}"""
SAME_PIXELS = """async (pictures) => {
  const [one, other] = await Promise.all(pictures.map(async (data) => {
    const image = new Image();
    image.src = 'data:image/png;base64,' + data;
    await image.decode();
    const canvas = new OffscreenCanvas(image.width, image.height).getContext('2d');
    canvas.drawImage(image, 0, 0);
    return canvas.getImageData(0, 0, image.width, image.height).data;
  }));
  return one.length === other.length && one.every((value, at) => value === other[at]);
}"""


def test_a_fast_picture_has_the_same_pixels_and_its_page_hears_nothing() -> None:
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page()
        page.set_content(COLOURS)
        page.wait_for_timeout(SETTLES_MS)
        page.evaluate(WATCH)
        session = page.context.new_cdp_session(page)
        small = _capture(session, {"optimizeForSpeed": False})
        fast = _capture(session, {})
        assert len(fast) == len(_capture(session, {"optimizeForSpeed": True}))
        picture = base64.b64encode(page.screenshot()).decode()
        assert min(len(fast), len(picture)) > len(small)
        assert page.evaluate("window.seen") == []
        assert page.evaluate(SAME_PIXELS, [small, fast]) is True
        assert page.evaluate(SAME_PIXELS, [small, picture]) is True
        browser.close()


def _capture(session: CDPSession, choice: dict[str, bool]) -> str:
    reply = cast(
        "dict[str, str]", session.send("Page.captureScreenshot", {"format": "png", **choice})
    )
    return reply["data"]

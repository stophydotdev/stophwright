from __future__ import annotations

from typing import TYPE_CHECKING, cast

from stophwright.sync_api import Browser, sync_playwright

if TYPE_CHECKING:
    from collections.abc import Callable

SHORTEST_HOLD_MS = 38
"""A hold is 40 ms or more, less what the clocks round off."""
HAND = """<style>div { position: absolute; width: 60px; height: 60px }</style>
<div id=near style="left:20px;top:20px" draggable=true>a</div>
<a id=link href=/ style="position:absolute;left:20px;top:200px">link</a>
<div id=far style="left:900px;top:600px">b</div><input style="position:absolute;top:300px">
<script>
const shortest = { poi: Infinity, key: Infinity }, down = {}; let moves = 0;
onpointermove = () => { moves++; };
onpointerdown = onkeydown = (e) => { down[e.type.slice(0, 3)] = e.timeStamp; };
onpointerup = onkeyup = ({ type, timeStamp }) => {
  const of = type.slice(0, 3);
  shortest[of] = Math.min(shortest[of], timeStamp - down[of]);
};
far.ondragover = (e) => e.preventDefault();
far.ondrop = () => { document.title = "dropped"; };
</script>"""


def _use_hand(site: str, **options: object) -> tuple[list[float], int]:
    with sync_playwright() as p:
        launch = cast("Callable[..., Browser]", p.chromium.launch)
        page = launch(**options).new_page()
        page.route("**/hand", lambda route: route.fulfill(body=HAND, content_type="text/html"))
        page.goto(f"{site}/hand")
        page.click("#near")
        page.click("#far")
        page.locator("input").press_sequentially("Hello")
        assert page.input_value("input") == "Hello"
        held = cast("list[float]", page.evaluate("[shortest.poi, shortest.key]"))
        moves = cast("int", page.evaluate("moves"))
        for dragged in ("#near", "#link"):
            page.evaluate("document.title = ''")
            page.drag_and_drop(dragged, "#far")
            page.wait_for_function("document.title === 'dropped'", timeout=5000)
        return held, moves


def test_the_mouse_and_keys_act_as_a_hand_does_unless_asked_to_be_fast(site: str) -> None:
    held, moves = _use_hand(site)
    assert min(held) >= SHORTEST_HOLD_MS
    assert moves > 5
    held, moves = _use_hand(site, input="fast")
    assert max(held) < SHORTEST_HOLD_MS
    assert moves <= 5

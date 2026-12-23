from __future__ import annotations

import asyncio
from typing import TYPE_CHECKING

import pytest

from stophwright.async_api import Error, async_playwright, expect

if TYPE_CHECKING:
    from pathlib import Path


def test_two_pages_load_at_once_in_two_contexts(site: str) -> None:
    async def main() -> tuple[str, str]:
        async with async_playwright() as p:
            browser = await p.chromium.launch()

            async def title(path: str) -> str:
                context = await browser.new_context()
                page = await context.new_page()
                await page.goto(site + path)
                return await page.title()

            titles = await asyncio.gather(title("/"), title("/next"))
            page = await browser.new_page()
            await page.goto(site)
            await page.get_by_role("button", name="Buy").click()
            await expect(page).to_have_title("Clicked")
            await browser.close()
            return titles[0], titles[1]

    assert asyncio.run(main()) == ("Shop", "Next")


def test_a_persistent_context_opens_a_page(site: str, tmp_path: Path) -> None:
    async def main() -> str:
        async with async_playwright() as p:
            context = await p.chromium.launch_persistent_context(tmp_path / "profile")
            page = await context.new_page()
            await page.goto(site)
            title = await page.title()
            await context.close()
            return title

    assert asyncio.run(main()) == "Shop"


def test_other_browsers_fail_clearly() -> None:
    async def main() -> None:
        p = await async_playwright().start()
        with pytest.raises(Error, match="import from playwright"):
            await p.firefox.launch()
        with pytest.raises(Error, match="import from playwright"):
            await p.webkit.launch_persistent_context("")
        await p.stop()

    asyncio.run(main())

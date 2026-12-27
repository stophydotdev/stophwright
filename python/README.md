# stophwright

[![PyPI](https://img.shields.io/pypi/v/stophwright)](https://pypi.org/project/stophwright/) [![Python 3.11.4+](https://img.shields.io/badge/python-3.11.4%2B-blue)](https://pypi.org/project/stophwright/) [![MIT license](https://img.shields.io/badge/license-MIT-blue)](https://github.com/stophydotdev/stophwright/blob/main/LICENSE)

A fast browser library for scraping and AI agents: Playwright's API on normal Chromium or Google Chrome, without the signs that give a script away.

- **Harder to detect.** Our test page finds 1 of 21 signs of a script. It finds 16 with Playwright and 5 with Patchright.
- **Cheaper to run.** 1.7 times the pages per second of Patchright, for half the browser CPU and 30% less browser memory.
- **All of Playwright.** Console messages, the page's own variables and init scripts keep working.
- **Safer by default.** Chromium's sandbox stays on, and WebRTC never goes around your proxy.

![Pages per second, browser CPU per page and browser memory of stophwright, Playwright and Patchright](https://raw.githubusercontent.com/stophydotdev/stophwright/main/docs/speed.svg)

Eight pages at once, on the same Chrome and the same machine. Playwright and Patchright are their Python packages. [Performance](#performance) has the numbers.

## Quick start

```bash
pip install stophwright
stophwright install
```

The second command downloads Chromium, once. A fresh Linux server also needs `stophwright install-deps`.

```python
from stophwright.sync_api import sync_playwright

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page()
    page.goto("https://quotes.toscrape.com")
    print(page.title())
    browser.close()
```

`stophwright.async_api` is the same for `asyncio`.

**Coming from Playwright or Patchright?** Change the name in the import. [Switching](https://github.com/stophydotdev/stophwright/blob/main/docs/switching.md) lists what else behaves differently.

## What it hides

Our test page looks for 21 signs. These are the ones that tell the libraries apart most:

| What a page can check | stophwright | Patchright | Playwright |
|---|---|---|---|
| `navigator.webdriver` is true | **hidden** | hidden | seen |
| DevTools reads what the page logs | **hidden** | hidden | seen |
| The names of the driver in `evaluate` stacks | **hidden** | hidden | seen |
| Globals left by `expose_function` | **hidden** | hidden | seen |
| Popups open without a click | **hidden** | hidden | seen |
| `Headless` in the user agent | **hidden** | seen | seen |
| The page is as large as the screen | **hidden** | seen | seen |
| No scrollbars | **hidden** | seen | seen |
| Embedded sites share storage | **hidden** | seen | seen |
| Going back loads the page again | **hidden** | hidden | seen |
| Two tabs both have focus | seen | seen | seen |
| **Signs found in all** | **1 of 21** | 5 of 21 | 16 of 21 |

These are our own checks, headless, with each library's default settings. With a visible window, as its guide advises, Patchright shows 2. We have not measured protected websites yet.

## Examples

These use the `p`, `browser` and `page` from above, before the browser closes. Every method is Playwright's, so [its documentation](https://playwright.dev/python/docs/intro) covers the rest.

### Scraping a page

Wait for what you need, then read it. This page builds its content with JavaScript:

```python
page.goto("https://quotes.toscrape.com/js/")
page.wait_for_selector(".quote")

for quote in page.locator(".quote").all():
    print(quote.locator(".author").inner_text(), quote.locator(".text").inner_text())
```

### Clicking and typing

Fill in a form and wait for what comes next:

```python
page.goto("https://quotes.toscrape.com/login")
page.fill("#username", "demo")
page.fill("#password", "demo")
page.click("input[type=submit]")
page.get_by_text("Logout").wait_for()
```

### Staying logged in

Save the cookies and storage once, then start from them next time:

```python
page.context.storage_state(path="login.json")

context = browser.new_context(storage_state="login.json")
page = context.new_page()
page.goto("https://quotes.toscrape.com")
```

`login.json` holds a login. Keep it as private as a password.

### Using a proxy

Match the language and time zone to the proxy's country:

```python
context = browser.new_context(
    proxy={"server": "http://proxy.example:8080", "username": "user", "password": "pass"},
    locale="de-DE",
    timezone_id="Europe/Berlin",
)
```

### Opening many pages at once

Give each page a context, so none shares cookies with another:

```python
import asyncio
from stophwright.async_api import async_playwright


async def title(browser, url):
    context = await browser.new_context()
    page = await context.new_page()
    await page.goto(url)
    text = await page.title()
    await context.close()
    return text


async def main():
    async with async_playwright() as p:
        browser = await p.chromium.launch()
        urls = [f"https://quotes.toscrape.com/page/{n}/" for n in range(1, 5)]
        print(await asyncio.gather(*(title(browser, url) for url in urls)))
        await browser.close()


asyncio.run(main())
```

## What differs from Playwright

- **Sandbox.** Chromium's sandbox is on. Playwright turns it off.
- **Page size.** A page fills a real window, so `page.viewport_size` is `None`. Headless it is 1920 by 945, as in Chrome maximized on a 1920 by 1080 screen (1904 by 937 on Windows), and in a visible window 1280 by 713. For Playwright's size, in screenshots too, set `viewport={"width": 1280, "height": 720}`. Playwright emulates it as always, which a page can notice.
- **Scrollbars, popups and embedded sites** behave as in Chrome: 15 pixels wide, only after a click, and with storage of their own.
- **WebRTC** never goes around a proxy, which would show your own address. To test a WebRTC app, pass `args=["--webrtc-ip-handling-policy=default"]`.
- **Going back** shows the page as you left it, as in Chrome. Nothing loads, so `go_back()` returns `None`. To load it again, pass `args=["--disable-back-forward-cache"]`.
- **Firefox and WebKit** refuse to launch. Import those from `playwright`.
- **Joining a browser** with `connect()` or `connect_over_cdp()` is Playwright's own, and hides nothing.

## Error handling

Errors are Playwright's own:

```python
from stophwright.sync_api import TimeoutError

try:
    page.goto("https://quotes.toscrape.com", timeout=10_000)
except TimeoutError:
    print("the page took too long")
```

| `launch()` says | What to do |
|---|---|
| Chromium is not installed | Run `stophwright install` |
| The sandbox cannot start | You run as root, or your system blocks it. Use another user, or pass `chromium_sandbox=False` |

## Performance

| | stophwright | Patchright | Playwright |
|---|---:|---:|---:|
| Pages per second, 8 at once | **11.5** | 6.8 | 7.4 |
| Browser CPU per page | **0.22 s** | 0.43 s | 0.38 s |
| Browser memory, peak | **517 MiB** | 741 MiB | 646 MiB |
| Library memory, peak | 197 MiB | 219 MiB | 203 MiB |
| Launch | 102 ms | 92 ms | 89 ms |
| Launch and load the first page | 265 ms | 305 ms | 265 ms |

Medians on local pages, with the same normal Chrome, on a server with 4 cores and no graphics card. Launching is where we lose: a few milliseconds more.

## Documentation

- [Reading pages](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/reading-pages.md): waiting for content, taking JSON, knowing when a site blocked you
- [Clicking, typing and screenshots](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/using-pages.md): forms, keys and images of a page
- [Staying logged in](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/logins.md): saved logins, profiles, sessions that sleep
- [Proxies](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/proxies.md): a proxy per context, with its language and time zone
- [Opening many pages at once](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/many-pages.md): contexts, the Rust pool, tokio
- [Blocking requests](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/blocking.md): images, ads, and addresses you do not trust
- [Choosing the browser](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/browsers.md): Chromium, Google Chrome, your own, with or without a window
- [Errors](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/errors.md): what can fail, and what to do
- [Running on a server](https://github.com/stophydotdev/stophwright/blob/main/docs/guide/servers.md): Linux, the sandbox, Docker
- [Playwright's guide and API reference](https://playwright.dev/python/docs/intro): stophwright has the same methods
- [Switching](https://github.com/stophydotdev/stophwright/blob/main/docs/switching.md) from Playwright or Patchright
- [Benchmarks](https://github.com/stophydotdev/stophwright/blob/main/docs/benchmarks.md): every number, how we measured it, where we lose and what a page can still notice
- [llms-full.txt](https://raw.githubusercontent.com/stophydotdev/stophwright/main/llms-full.txt): all of it in one file, for AI tools
- The other packages: [Node.js](https://github.com/stophydotdev/stophwright/blob/main/node/README.md) and [Rust](https://github.com/stophydotdev/stophwright/blob/main/rust/README.md)

Runs on Linux, macOS and Windows with Python 3.11.4 or later. Every change is tested on all three systems.

## License

MIT. Playwright is Microsoft's, under Apache-2.0; stophwright is not affiliated with it. Please respect the terms of the websites you visit.

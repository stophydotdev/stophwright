# stophwright for Python

A browser library for scraping and AI agents. It has Playwright's API, drives Chromium or Google
Chrome, and hides the signs that a script is in control.

```sh
pip install stophwright
stophwright install
```

The second command downloads Chromium once. Python 3.11.4 or later.

```python
from stophwright.sync_api import sync_playwright

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page()
    page.set_content("<h1>Welcome</h1>")
    print(page.locator("h1").inner_text(), browser.version)
    browser.close()
```

This prints `Welcome` and Chromium's version, such as `159.0.8154.112`. `stophwright.async_api` is the same for `asyncio`.

In our local checks a page finds 2 of 21 signs of a bot, against 5 with Patchright and 16 with Playwright,
and all nine Playwright features we tried work. [Benchmarks](https://github.com/stophydotdev/stophwright/blob/main/docs/benchmarks.md)
has every number, and where we lose. [Switching](https://github.com/stophydotdev/stophwright/blob/main/docs/switching.md)
lists what to change in a Playwright or Patchright script.

## Which browser starts

Chromium, unless you pass `channel="chrome"` for Google Chrome or `executable_path` for
your own. With none installed, `launch()` fails with one line that names `stophwright install`.
Microsoft Edge starts too, but says that it is headless.

## What differs from Playwright

- **Sandbox.** Chromium's sandbox is on, where Playwright turns it off. As root, or without user
  namespaces, `launch()` raises an error that says so; pass `chromium_sandbox=False` to run without.
- **Window.** A context with no size of its own uses the real window, whose page area is 1280 by
  720 on a 1920 by 1080 screen when headless. `page.viewport_size` is then `None`. Set `viewport`
  and Playwright emulates it as always, on a screen of the same size, which a page can notice.
- **Pages.** Scrollbars take 15 pixels, popups need a click, and a site embedded in another has
  its own storage, as in Chrome.
- **WebRTC** never goes around a proxy, which would show your own address. So a page sees it gather
  no address, with or without a proxy. To test a WebRTC app, turn this off with
  `args=["--webrtc-ip-handling-policy=default"]`.
- **`firefox` and `webkit`** refuse to launch, because stophwright only hides itself in a Chromium.
  Import from `playwright` for those. `connect()` and `connect_over_cdp()` are Playwright's own.

## What a page can still notice

This package filters what Playwright's driver sends the browser. No console is watched until your
script listens to one, and then all of its browsers' are. `expose_function` adds only the name you gave. Call it
before you open the page: a page that is already open can watch it happen.

In our local checks a page could still tell by

- two tabs that both have focus;
- closing a tab of a context with a `locale` or `timezone_id` while another tab of the same site
  stays open, which can then see the browser's own time zone and number format;
- going back, which loads the page again, where Chrome brings it back as it was;
- timing `console.table` on a large object, once your script listens to the console or to page
  errors, or records a trace.

# From Playwright or Patchright

## From Playwright

Change the import, and install the browser once with `stophwright install`.

| | Before | After |
|---|---|---|
| Python | `from playwright.sync_api import sync_playwright` | `from stophwright.sync_api import sync_playwright` |
| Python, asyncio | `from playwright.async_api import async_playwright` | `from stophwright.async_api import async_playwright` |
| Node.js | `import { chromium } from "playwright"` | `import { chromium } from "stophwright"` |

What you may notice:

| | Playwright | stophwright |
|---|---|---|
| Sandbox | off | on. As root, `launch()` fails and says so. `chromium_sandbox=False` turns it off |
| Page size | always 1280 by 720, emulated | a real window: 1920 by 945 headless (1904 by 937 on Windows), 1280 by 713 in a visible window. `viewport_size` is `None` unless you set one |
| Screenshots | 1280 by 720 | the size of the page above. Set `viewport` to 1280 by 720 for the same size as before |
| Scrollbars | hidden | 15 pixels wide, in screenshots too |
| PNG screenshots | packed small | packed for speed: the same pixels in a larger file, in less time |
| Popups | open by themselves | need a click, as in Chrome |
| Embedded sites | share storage across sites | have storage of their own, as in Chrome |
| Going back | loads the page again | shows the page as you left it, as in Chrome. `go_back()` returns `None`, as there is no response, and init scripts do not run again. `args=["--disable-back-forward-cache"]` turns this off |
| Videos | 25 pictures a second | 60, for about a fifth more CPU and a larger file. `record_video_fps=25` turns this off |
| WebRTC | goes around a proxy and shows your own address | never does, so a page sees it gather no address. `args=["--webrtc-ip-handling-policy=default"]` turns this off |
| `firefox`, `webkit` | start that browser | refuse, as stophwright only hides itself in a Chromium |

`@playwright/test` imports Playwright itself, so its tests do not use stophwright.

## From Patchright

Change the import the same way, and take out what Patchright needed:

| With Patchright | With stophwright |
|---|---|
| `channel="chrome"` | Works. Without it, Chromium starts |
| `no_viewport=True` | Not needed, as the window is real. It still works |
| `headless=False` to be hidden | Headless answers our checks as headed does. Keep headed if you want to watch |
| `isolated_context=False` in `evaluate` | Remove it. `evaluate` runs in the page, as in Playwright |
| No console events | `page.on("console")` works. Listening makes `console.table` slower, which a page can time |

`connect_over_cdp()` is Playwright's own, and does not hide the driver as Patchright's does.

Patchright reaches into closed shadow roots. stophwright does not: Playwright's locators do not either.

## Good habits

- Keep one identity per login: the same proxy country, language and profile.
- Set `locale` and `timezone_id` to match your proxy.
- Do not set `user_agent`: it would disagree with the rest of the browser.
- Leave `viewport` alone, unless your script needs pictures or a layout of one size. A size you set is emulated on a screen of that size, which a page can notice, and detection pages know 1280 by 720 for Playwright's own.

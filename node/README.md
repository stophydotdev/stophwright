# stophwright for Node.js

A browser library for scraping and AI agents. It has Playwright's API, drives Chromium or Google
Chrome, and hides the signs that a script is in control.

```sh
npm install stophwright
npx stophwright install
```

The second command downloads Chromium once. Node.js 20.19, or 22.12 and later, with `import` or `require`.

```js
import { chromium } from "stophwright";

const browser = await chromium.launch();
const page = await browser.newPage();
await page.setContent("<h1>Welcome</h1>");
console.log(await page.locator("h1").innerText(), browser.version());
await browser.close();
```

This prints `Welcome` and Chromium's version, such as `159.0.8154.112`.

In our local checks of the Python package, which hides the driver the same way, a page finds 2 of 21 signs of a bot, against 5 with Patchright and 16 with Playwright,
and all nine Playwright features we tried work. [Benchmarks](https://github.com/stophydotdev/stophwright/blob/main/docs/benchmarks.md)
has every number, and where we lose. [Switching](https://github.com/stophydotdev/stophwright/blob/main/docs/switching.md)
lists what to change in a Playwright or Patchright script.

## Which browser starts

Chromium, unless you pass `channel: "chrome"` for Google Chrome or `executablePath` for
your own. With none installed, `launch()` fails with one line that names `npx stophwright install`.
Microsoft Edge starts too, but says that it is headless.

## What differs from Playwright

- **Sandbox.** Chromium's sandbox is on, where Playwright turns it off. As root, or without user
  namespaces, `launch()` fails with an error that says so; pass `chromiumSandbox: false` to run
  without.
- **Window.** A context with no size of its own uses the real window, whose page area is 1280 by
  720 on a 1920 by 1080 screen when headless. `page.viewportSize()` is then `null`. Set `viewport`
  and Playwright emulates it as always, on a screen of the same size, which a page can notice.
- **Pages.** Scrollbars take 15 pixels, popups need a click, and a site embedded in another has
  its own storage, as in Chrome.
- **WebRTC** never goes around a proxy, which would show your own address. So a page sees it gather
  no address, with or without a proxy. To test a WebRTC app, turn this off with
  `args: ["--webrtc-ip-handling-policy=default"]`.
- **`firefox` and `webkit`** refuse to launch, because stophwright only hides itself in a Chromium.
  Import from `playwright` for those. `connect()` and `connectOverCDP()` are Playwright's own.
- **Test runner.** `@playwright/test` imports Playwright itself, so its tests do not use stophwright.

## What a page can still notice

This package filters what Playwright's driver sends the browser. No console is watched until your
script listens to one, and then all of its browsers' are. `exposeFunction` adds only the name you gave. Call it
before you open the page: a page that is already open can watch it happen.

In our local checks a page could still tell by

- two tabs that both have focus;
- closing a tab of a context with a `locale` or `timezoneId` while another tab of the same site
  stays open, which can then see the browser's own time zone and number format;
- going back, which loads the page again, where Chrome brings it back as it was;
- timing `console.table` on a large object, once your script listens to the console or to page
  errors, or records a trace.

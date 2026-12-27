# stophwright

[![npm](https://img.shields.io/npm/v/stophwright)](https://www.npmjs.com/package/stophwright) [![Node.js 20.19+](https://img.shields.io/badge/node-20.19%2B-blue)](https://www.npmjs.com/package/stophwright) [![MIT license](https://img.shields.io/badge/license-MIT-blue)](https://github.com/stophydotdev/stophwright/blob/main/LICENSE)

A fast browser library for scraping and AI agents: Playwright's API on normal Chromium or Google Chrome, without the signs that give a script away.

- **Harder to detect.** Our test page finds 1 of 21 signs of a script. It finds 16 with Playwright and 5 with Patchright.
- **Cheaper to run.** 1.7 times the pages per second of Patchright, for half the browser CPU and 30% less browser memory.
- **All of Playwright.** Console messages, the page's own variables and init scripts keep working.
- **Safer by default.** Chromium's sandbox stays on, and WebRTC never goes around your proxy.

![Pages per second, browser CPU per page and browser memory of stophwright, Playwright and Patchright](https://raw.githubusercontent.com/stophydotdev/stophwright/main/docs/speed.svg)

Eight pages at once, on the same Chrome and the same machine. Playwright and Patchright are their Python packages. [Performance](#performance) has the numbers.

## Quick start

```bash
npm install stophwright
npx stophwright install
```

The second command downloads Chromium, once. A fresh Linux server also needs `npx stophwright install-deps`.

```js
import { chromium } from "stophwright";

const browser = await chromium.launch();
const page = await browser.newPage();
await page.goto("https://quotes.toscrape.com");
console.log(await page.title());
await browser.close();
```

`require("stophwright")` works too, and the types are included.

**Coming from Playwright or Patchright?** Change the name in the import. [Switching](https://github.com/stophydotdev/stophwright/blob/main/docs/switching.md) lists what else behaves differently.

## What it hides

Our test page looks for 21 signs. These are the ones that tell the libraries apart most:

| What a page can check | stophwright | Patchright | Playwright |
|---|---|---|---|
| `navigator.webdriver` is true | **hidden** | hidden | seen |
| DevTools reads what the page logs | **hidden** | hidden | seen |
| The names of the driver in `evaluate` stacks | **hidden** | hidden | seen |
| Globals left by `exposeFunction` | **hidden** | hidden | seen |
| Popups open without a click | **hidden** | hidden | seen |
| `Headless` in the user agent | **hidden** | seen | seen |
| The page is as large as the screen | **hidden** | seen | seen |
| No scrollbars | **hidden** | seen | seen |
| Embedded sites share storage | **hidden** | seen | seen |
| Going back loads the page again | **hidden** | hidden | seen |
| Two tabs both have focus | seen | seen | seen |
| **Signs found in all** | **1 of 21** | 5 of 21 | 16 of 21 |

These are our own checks, headless, with each library's default settings. With a visible window, as its guide advises, Patchright shows 2. We have not measured protected websites yet. The checks ran with the Python package, which hides the script with the same files.

## Examples

These use the `browser` and `page` from above, before the browser closes. Every method is Playwright's, so [its documentation](https://playwright.dev/docs/intro) covers the rest.

### Scraping a page

Wait for what you need, then read it. This page builds its content with JavaScript:

```js
await page.goto("https://quotes.toscrape.com/js/");
await page.waitForSelector(".quote");

for (const quote of await page.locator(".quote").all()) {
  console.log(await quote.locator(".author").innerText(), await quote.locator(".text").innerText());
}
```

### Clicking and typing

Fill in a form and wait for what comes next:

```js
await page.goto("https://quotes.toscrape.com/login");
await page.fill("#username", "demo");
await page.fill("#password", "demo");
await page.click("input[type=submit]");
await page.getByText("Logout").waitFor();
```

### Staying logged in

Save the cookies and storage once, then start from them next time:

```js
await page.context().storageState({ path: "login.json" });

const context = await browser.newContext({ storageState: "login.json" });
const account = await context.newPage();
await account.goto("https://quotes.toscrape.com");
```

`login.json` holds a login. Keep it as private as a password.

### Using a proxy

Match the language and time zone to the proxy's country:

```js
const german = await browser.newContext({
  proxy: { server: "http://proxy.example:8080", username: "user", password: "pass" },
  locale: "de-DE",
  timezoneId: "Europe/Berlin",
});
```

### Opening many pages at once

Give each page a context, so none shares cookies with another:

```js
async function title(url) {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(url);
  const text = await page.title();
  await context.close();
  return text;
}

const urls = [1, 2, 3, 4].map((n) => `https://quotes.toscrape.com/page/${n}/`);
console.log(await Promise.all(urls.map(title)));
```

## What differs from Playwright

- **Sandbox.** Chromium's sandbox is on. Playwright turns it off.
- **Page size.** A page fills a real window, so `page.viewportSize()` is `null`. Headless it is 1920 by 945, as in Chrome maximized on a 1920 by 1080 screen (1904 by 937 on Windows), and in a visible window 1280 by 713. For Playwright's size, in screenshots too, set `viewport: { width: 1280, height: 720 }`. Playwright emulates it as always, which a page can notice.
- **Scrollbars, popups and embedded sites** behave as in Chrome: 15 pixels wide, only after a click, and with storage of their own.
- **WebRTC** never goes around a proxy, which would show your own address. To test a WebRTC app, pass `args: ["--webrtc-ip-handling-policy=default"]`.
- **Going back** shows the page as you left it, as in Chrome. Nothing loads, so `goBack()` returns `null`. To load it again, pass `args: ["--disable-back-forward-cache"]`.
- **Firefox and WebKit** refuse to launch. Import those from `playwright`.
- **Joining a browser** with `connect()` or `connectOverCDP()` is Playwright's own, and hides nothing.
- **Test runner.** `@playwright/test` imports Playwright itself, so its tests do not use stophwright.

## Error handling

Errors are Playwright's own:

```js
import { errors } from "stophwright";

try {
  await page.goto("https://quotes.toscrape.com", { timeout: 10_000 });
} catch (error) {
  if (!(error instanceof errors.TimeoutError)) throw error;
  console.log("the page took too long");
}
```

| `launch()` says | What to do |
|---|---|
| Chromium is not installed | Run `npx stophwright install` |
| The sandbox cannot start | You run as root, or your system blocks it. Use another user, or pass `chromiumSandbox: false` |

## Performance

| | stophwright | Patchright | Playwright |
|---|---:|---:|---:|
| Pages per second, 8 at once | **11.4** | 6.6 | 7.6 |
| Browser CPU per page | **0.22 s** | 0.43 s | 0.38 s |
| Browser memory, peak | **512 MiB** | 726 MiB | 649 MiB |
| Library memory, peak | 175 MiB | 156 MiB | 162 MiB |
| Launch | 105 ms | 99 ms | 101 ms |
| Launch and load the first page | 267 ms | 303 ms | 282 ms |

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
- [Playwright's guide and API reference](https://playwright.dev/docs/intro): stophwright has the same methods
- [Switching](https://github.com/stophydotdev/stophwright/blob/main/docs/switching.md) from Playwright or Patchright
- [Benchmarks](https://github.com/stophydotdev/stophwright/blob/main/docs/benchmarks.md): every number, how we measured it, where we lose and what a page can still notice
- [llms-full.txt](https://raw.githubusercontent.com/stophydotdev/stophwright/main/llms-full.txt): all of it in one file, for AI tools
- The other packages: [Python](https://github.com/stophydotdev/stophwright/blob/main/python/README.md) and [Rust](https://github.com/stophydotdev/stophwright/blob/main/rust/README.md)

Runs on Linux, macOS and Windows with Node.js 20.19, or 22.12 and later. Every change is tested on all three systems.

## License

MIT. Playwright is Microsoft's, under Apache-2.0; stophwright is not affiliated with it. Please respect the terms of the websites you visit.

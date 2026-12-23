# stophwright

stophwright is a browser library for scraping and AI agents. It drives Chromium or Google Chrome from Python, Node.js and Rust, and hides the signs that a script is in control.

- [Installation](#installation)
- [Usage](#usage)
- [Rust](#rust)
- [Error handling](#error-handling)
- [Benchmarks](#benchmarks)
- [Platforms](#platforms)

## Installation

**Python**

```bash
pip install stophwright
stophwright install
```

**Node.js**

```bash
npm install stophwright
npx stophwright install
```

**Rust**

```bash
cargo add stophwright
cargo install stophwright --features cli --locked
stophwright install
```

`stophwright install` downloads Chromium. You run it once.

A fresh Linux server also needs system libraries and fonts:

```bash
stophwright install-deps      # Node.js: npx stophwright install-deps. Rust: npx playwright install-deps chromium
```

## Usage

Python:

```python
from stophwright.sync_api import sync_playwright

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page()
    page.goto("https://quotes.toscrape.com")
    print(page.title())
    browser.close()
```

Node.js:

```js
import { chromium } from "stophwright";

const browser = await chromium.launch();
const page = await browser.newPage();
await page.goto("https://quotes.toscrape.com");
console.log(await page.title());
await browser.close();
```

The next examples are in Python and use the `browser` and `page` from above. Every method is Playwright's, so [its documentation](https://playwright.dev/python/docs/intro) covers the rest, and Node.js has the same methods.

### Scraping a page

Wait for what you need, then read it. This page builds its content with JavaScript:

```python
page.goto("https://quotes.toscrape.com/js/")
page.wait_for_selector(".quote")

for quote in page.locator(".quote").all():
    print(quote.locator(".author").inner_text(), quote.locator(".text").inner_text())
```

### Clicking and typing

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

### Taking a screenshot

```python
page.screenshot(path="page.png", full_page=True)
```

### Reading the data behind a page

Many pages load JSON. Take it directly:

```python
with page.expect_response(lambda r: "/api/quotes" in r.url) as answer:
    page.goto("https://quotes.toscrape.com/scroll")

print(answer.value.json()["quotes"][0]["text"])
```

### Skipping images

```python
page.route("**/*.{png,jpg,jpeg,gif,webp}", lambda route: route.abort())
```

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

### Choosing the browser

```python
p.chromium.launch()                                   # Chromium
p.chromium.launch(channel="chrome")                   # Google Chrome
p.chromium.launch(executable_path="/path/to/chrome")  # your own
```

`stophwright install chrome` installs Google Chrome if the machine has none.

### Moving from Playwright or Patchright

Change `playwright` or `patchright` to `stophwright` in the import. [Switching](docs/switching.md) lists what else behaves differently.

## Rust

A `Pool` starts browsers when they are needed and shares them between threads. Each read has its own cookies, proxy and time limit.

### Reading a page

```rust
use stophwright::{Pool, Read, Settings};

fn main() -> Result<(), stophwright::Error> {
    let pool = Pool::new(Settings::default());
    let read = Read {
        url: "https://quotes.toscrape.com/js/".to_owned(),
        ..Read::default()
    };
    let page = pool.read(&read)?.page;
    println!("{} {}", page.status, page.html);
    Ok(())
}
```

It waits until the page's content is there, so you do not name a selector.

### Knowing when a site blocked you

```rust
match &page.challenge {
    Some(challenge) if !challenge.cleared => println!("blocked by {}", challenge.vendor),
    _ => println!("{} bytes", page.html.len()),
}
```

stophwright reports a challenge. It does not solve CAPTCHAs.

### Using a proxy and a time limit

```rust
let read = Read {
    url: "https://example.com".to_owned(),
    proxy: Some("http://user:pass@proxy.example:8080".to_owned()),
    country: Some("DE".to_owned()),
    deadline: Duration::from_secs(30),
    ..Read::default()
};
```

`country` sets the language and time zone for you.

The [Rust guide](rust/README.md) covers clicking, tokio, saved sessions and running it on a server.

## Error handling

Python and Node.js raise Playwright's own errors:

```python
from stophwright.sync_api import TimeoutError

try:
    page.goto("https://quotes.toscrape.com", timeout=10_000)
except TimeoutError:
    print("the page took too long")
```

In Rust, match on `error.kind()`: `Timeout`, `Proxy`, `Refused`, `Busy` and others.

If `launch()` says the sandbox cannot start, you are running as root or your system blocks it. Use another user, or pass `chromium_sandbox=False`.

## Benchmarks

| | stophwright, Rust | stophwright, Python | Patchright | Playwright |
|---|---:|---:|---:|---:|
| Bot signs a page finds | **0 of 19** | **2 of 21** | 5 of 21 | 16 of 21 |
| Playwright features that work | its own API | **9 of 9** | 5 of 9 | **9 of 9** |
| Pages per second, 8 at once | **12.4** | **11.5** | 6.8 | 7.4 |
| Browser CPU per page | **0.20 s** | **0.22 s** | 0.43 s | 0.38 s |
| Browser memory, peak | **492 MiB** | **517 MiB** | 741 MiB | 646 MiB |
| Library memory, peak | **11 MiB** | 197 MiB | 219 MiB | 203 MiB |
| Launch | 93 ms | 102 ms | 92 ms | 89 ms |
| Launch and load the first page | **250 ms** | 265 ms | 305 ms | 265 ms |

Our own tests on local pages, with the same normal Chrome and each library's default settings, in Python for the last two. Set up as its guide advises, with a visible window, Patchright shows 2 signs. [All results, how we measured them and where we lose](docs/benchmarks.md).

## Platforms

Python and Node.js run on Linux, macOS and Windows, wherever Playwright does. The Rust crate runs on Linux and macOS. We test on Linux x64.

## License

MIT. Playwright is Microsoft's, under Apache-2.0; stophwright is not affiliated with it. Please respect the terms of the websites you visit.

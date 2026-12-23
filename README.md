# stophwright

[![PyPI](https://img.shields.io/pypi/v/stophwright)](https://pypi.org/project/stophwright/) [![npm](https://img.shields.io/npm/v/stophwright)](https://www.npmjs.com/package/stophwright) [![crates.io](https://img.shields.io/crates/v/stophwright)](https://crates.io/crates/stophwright) [![MIT license](https://img.shields.io/badge/license-MIT-blue)](https://github.com/stophydotdev/stophwright/blob/main/LICENSE)

A fast browser library for scraping and AI agents, for Python, Node.js and Rust. It drives normal Chromium or Google Chrome without the signs that give a script away.

- **Harder to detect.** Our test page finds 1 of 21 signs of a script, and none with Rust. It finds 16 with Playwright and 5 with Patchright.
- **Cheaper to run.** 1.7 times the pages per second of Patchright, for half the browser CPU and 30% less browser memory.
- **Playwright's API** in Python and Node.js. Change the import and keep your code.
- **A pool for Rust,** with no Node.js, Python or async runtime. The library itself takes 11 MiB.
- **Safer by default.** Chromium's sandbox stays on, and WebRTC never goes around your proxy.

![Pages per second, browser CPU per page and browser memory of stophwright, Playwright and Patchright](docs/speed.svg)

Eight pages at once, on the same Chrome and the same machine. Playwright and Patchright are their Python packages. [Benchmarks](docs/benchmarks.md) has every number, how we measured it and where we lose.

## Quick start

`install` downloads Chromium, once. A fresh Linux server also needs [its libraries and fonts](docs/guide/quick-start.md#install).

### Python

```bash
pip install stophwright
stophwright install
```

```python
from stophwright.sync_api import sync_playwright

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page()
    page.goto("https://quotes.toscrape.com")
    print(page.title())
    browser.close()
```

### Node.js

```bash
npm install stophwright
npx stophwright install
```

```js
import { chromium } from "stophwright";

const browser = await chromium.launch();
const page = await browser.newPage();
await page.goto("https://quotes.toscrape.com");
console.log(await page.title());
await browser.close();
```

### Rust

```bash
cargo add stophwright
cargo install stophwright --features cli --locked
stophwright install
```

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

**Coming from Playwright or Patchright?** Change the name in the import. [Switching](docs/switching.md) lists what else behaves differently.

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

These are our own checks, headless, with each library's default settings. With a visible window, as its guide advises, Patchright shows 2. We have not measured protected websites yet. The table shows the Python package, and Node.js uses the same files. With Rust, the page finds 0 of the 19 signs that apply to it.

## Documentation

- [Reading pages](docs/guide/reading-pages.md): waiting for content, taking JSON, knowing when a site blocked you
- [Clicking, typing and screenshots](docs/guide/using-pages.md): forms, keys and images of a page
- [Staying logged in](docs/guide/logins.md): saved logins, profiles, sessions that sleep
- [Proxies](docs/guide/proxies.md): a proxy per context, with its language and time zone
- [Opening many pages at once](docs/guide/many-pages.md): contexts, the Rust pool, tokio
- [Blocking requests](docs/guide/blocking.md): images, ads, and addresses you do not trust
- [Choosing the browser](docs/guide/browsers.md): Chromium, Google Chrome, your own, with or without a window
- [Errors](docs/guide/errors.md): what can fail, and what to do
- [Running on a server](docs/guide/servers.md): Linux, the sandbox, Docker
- [Switching](docs/switching.md) from Playwright or Patchright
- [Benchmarks](docs/benchmarks.md): every number, how we measured it, where we lose and what a page can still notice
- [llms-full.txt](llms-full.txt): all of it in one file, for AI tools

More about each package: [Python](python/README.md), [Node.js](node/README.md), [Rust](rust/README.md) and its [API reference](https://docs.rs/stophwright).

## Platforms

Python 3.11.4 or later and Node.js 20.19, or 22.12 and later, on Linux, macOS and Windows. Rust on Linux and macOS. Every change is tested on each of them.

## License

MIT. Playwright is Microsoft's, under Apache-2.0; stophwright is not affiliated with it. Please respect the terms of the websites you visit.

# Quick start

Install the library, download Chromium once, and open a page.

## Install

| | Library | Chromium | Libraries and fonts, on a fresh Linux server |
|---|---|---|---|
| Python | `pip install stophwright` | `stophwright install` | `stophwright install-deps` |
| Node.js | `npm install stophwright` | `npx stophwright install` | `npx stophwright install-deps` |
| Rust | `cargo add stophwright` | `cargo install stophwright --features cli --locked`, then `stophwright install` | `npx playwright install-deps chromium` |

## Open a page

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

Rust:

```rust,no_run
use stophwright::{Pool, Read, Settings};

fn main() -> Result<(), stophwright::Error> {
    let pool = Pool::new(Settings::default());
    let read = Read {
        url: "https://quotes.toscrape.com".to_owned(),
        ..Read::default()
    };
    let page = pool.read(&read)?.page;
    println!("{} {}", page.status, page.html);
    Ok(())
}
```

## Two shapes of the same library

- **Python and Node.js** have Playwright's API. Every method of `page`, `context` and `browser` is Playwright's, so its documentation for [Python](https://playwright.dev/python/docs/intro) and [Node.js](https://playwright.dev/docs/intro) covers what this guide does not.
- **Rust** has an API of its own. A `Pool` starts browsers when they are needed, and `pool.read` opens one address and returns the page. [docs.rs](https://docs.rs/stophwright) lists every item.

In the other pages of this guide, Python and Node.js examples use the `p`, `browser` and `page` from above, before the browser closes. Rust examples take the `pool`.

Next: [Reading pages](reading-pages.md).

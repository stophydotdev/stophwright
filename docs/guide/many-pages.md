# Opening many pages at once

## Python and Node.js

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

Nothing here limits how many run at once. A page uses the CPU while it loads, so past a few per core each one only gets slower. Close every context you open.

Two things to know about tabs:

- **One tab per context.** Tabs of one context share storage, so a site can find that two of its tabs both say they have focus.
- **A new page for each address.** Chromium keeps the last pages of a tab in memory, to show them again when you go back. Twenty large pages one after another in one tab took 1.2 GiB, against 0.9 GiB without that. If you never go back, pass `--disable-back-forward-cache` in `args`.

## Rust

Call `read` from as many threads as you like. The pool runs as many as the machine can take, and the others wait:

```rust,no_run
use std::thread;
use stophwright::{Pool, Read};

fn read_all(pool: &Pool) {
    thread::scope(|scope| {
        for number in 1..=4 {
            scope.spawn(move || {
                let read = Read {
                    url: format!("https://quotes.toscrape.com/page/{number}/"),
                    ..Read::default()
                };
                match pool.read(&read) {
                    Ok(read) => println!("{number}: {} bytes", read.page.html.len()),
                    Err(error) => println!("{number}: {error}"),
                }
            });
        }
    });
}
```

The defaults of `Settings` suit most machines. These are the ones to know:

| Setting | What it does |
|---|---|
| `per_core` | The most reads at once for each core. 3 by default |
| `reserve` | The memory left free for the rest of the machine. Reads wait while less is free |
| `launch.memory` | The most memory one page's process may hold, 1 GiB by default. Linux only |
| `block_heavy` | Whether pages skip images, fonts and media. On by default |
| `warm` | Whether a browser starts with the pool, so the first read does not wait for one |

`pool.capacity()` is how many reads run at once, and `pool.status()` is what the pool does now.

## Rust, from async code

Every call blocks its thread, so hand it to the threads your runtime keeps for that. With tokio:

```rust,no_run
use std::sync::Arc;
use stophwright::{Pool, Read, Settings};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = Arc::new(Pool::new(Settings::default()));
    let read = Read {
        url: "https://quotes.toscrape.com".to_owned(),
        ..Read::default()
    };
    let page = tokio::task::spawn_blocking(move || pool.read(&read)).await??.page;
    println!("{}", page.status);
    Ok(())
}
```

Dropping the task does not stop the read. Its `deadline` does.

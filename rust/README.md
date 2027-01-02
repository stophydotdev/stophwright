# stophwright

[![crates.io](https://img.shields.io/crates/v/stophwright)](https://crates.io/crates/stophwright) [![docs.rs](https://img.shields.io/docsrs/stophwright)](https://docs.rs/stophwright) [![MIT license](https://img.shields.io/badge/license-MIT-blue)](https://github.com/stophydotdev/stophwright/blob/main/LICENSE)

A fast browser library for scraping and AI agents. It drives normal Chromium or Google Chrome without the signs that give a program away, and needs no Node.js, Python or async runtime.

- **Harder to detect.** Our test page finds none of the 19 signs that apply to it. It finds 16 of 21 with Playwright and 5 with Patchright.
- **Cheaper to run.** 1.8 times the pages per second of Patchright, for less than half the browser CPU. The library itself takes 11 MiB.
- **A pool built in.** It starts browsers when they are needed, shares them between threads and makes reads wait while the machine is full.
- **Sessions that sleep.** A login becomes bytes you can store, and wakes on another machine.
- **Safer by default.** Chromium's sandbox stays on, and WebRTC never goes around your proxy.

![Pages per second, browser CPU per page and browser memory of stophwright, Playwright and Patchright](https://raw.githubusercontent.com/stophydotdev/stophwright/main/docs/speed.svg)

Eight pages at once, on the same Chrome and the same machine. Playwright and Patchright are their Python packages. [Performance](#performance) has the numbers.

## Quick start

```bash
cargo add stophwright
cargo install stophwright --features cli --locked
stophwright install
```

The last command downloads Chromium, once. A fresh Linux server also needs `npx playwright install-deps chromium`.

```rust,no_run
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

It waits until the page's content is there, so you do not name a selector. The examples below take the `pool` from above.

## What it hides

Our test page looks for 21 signs. These are the ones that tell the libraries apart most:

| What a page can check | stophwright | Patchright | Playwright |
|---|---|---|---|
| `navigator.webdriver` is true | **hidden** | hidden | seen |
| DevTools reads what the page logs | **hidden** | hidden | seen |
| The names of the driver in `evaluate` stacks | **hidden** | hidden | seen |
| Popups open without a click | **hidden** | hidden | seen |
| `Headless` in the user agent | **hidden** | seen | seen |
| The page is as large as the screen | **hidden** | seen | seen |
| No scrollbars | **hidden** | seen | seen |
| Embedded sites share storage | **hidden** | seen | seen |
| Going back loads the page again | **hidden** | hidden | seen |
| Two tabs both have focus | **hidden** | seen | seen |
| **Signs found in all** | **0 of 19** | 5 of 21 | 16 of 21 |

These are our own checks, headless, with each library's default settings. With a visible window, as its guide advises, Patchright shows 2. We have not measured protected websites yet. Two of the 21 signs need features this crate does not have.

## Examples

### Knowing when a site blocked you

```rust,no_run
use stophwright::{Error, Pool, Read};

fn html(pool: &Pool, read: &Read) -> Result<Option<String>, Error> {
    let page = pool.read(read)?.page;
    match page.challenge {
        Some(challenge) if !challenge.cleared => {
            println!("blocked by {}", challenge.vendor);
            Ok(None)
        }
        _ => Ok(Some(page.html)),
    }
}
```

A read gives a challenge up to 8 seconds to clear by itself, then reports it. stophwright does not solve CAPTCHAs.

### Clicking, typing and screenshots

`with_page` lends you a page for as long as your closure runs:

```rust,no_run
use std::time::Duration;
use stophwright::{Error, PageOptions, Pool};

fn log_in(pool: &Pool) -> Result<String, Error> {
    pool.with_page(Duration::from_secs(60), &PageOptions::default(), |page| {
        page.goto("https://quotes.toscrape.com/login")?;
        page.click("#username")?;
        page.type_text("demo")?;
        page.click("#password")?;
        page.type_text("demo")?;
        page.press("Enter")?;
        page.wait_for("a[href='/logout']", Duration::from_secs(10))?;
        page.text()
    })
}
```

`page.screenshot_full()` returns a PNG of the whole page, and `page.evaluate(script)` returns a script's result as JSON.

To pause, call `page.wait(time)`, not `thread::sleep`: what the page starts waits until you call this library.

To wait until a page is done, call `page.settle(most)`. It ends once the text stays the same and nothing the page asked its own site for is still out. `page.may_change()` is `false` for a document without scripts, frames or animations, so you can skip the wait.

### Using a proxy and a time limit

```rust,no_run
use std::time::Duration;
use stophwright::Read;

let read = Read {
    url: "https://example.com".to_owned(),
    proxy: Some("http://user:pass@proxy.example:8080".to_owned()),
    country: Some("DE".to_owned()),
    deadline: Duration::from_secs(30),
    ..Read::default()
};
```

`http://`, `https://` and `socks5://` work. With `https://`, the login travels inside TLS, and a proxy whose certificate does not match its name is refused. `country` sets the language and time zone. Without it, one request to `GeoJS` through the proxy finds the country, and `no_geo` skips that.

### Opening many pages at once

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

### Using it from async code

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

## Error handling

Match on `kind()`:

```rust,no_run
use stophwright::{ErrorKind, Pool, Read};

fn report(pool: &Pool, read: &Read) {
    match pool.read(read) {
        Ok(read) => println!("{}", read.page.status),
        Err(error) => match error.kind() {
            ErrorKind::Timeout => println!("the page took too long"),
            ErrorKind::Proxy => println!("the proxy failed: {error}"),
            ErrorKind::Busy => println!("this machine is full"),
            _ => println!("{error}"),
        },
    }
}
```

`name()` gives the kind as text for logs, such as `timeout`. `may_have_run()` says whether a click or a key may have reached the page before the call failed.

If a launch says the sandbox cannot start, you are running as root or your system blocks it. Use another user. [Deploying](https://github.com/stophydotdev/stophwright/blob/main/rust/DEPLOY.md) covers servers, Docker and Fly.io.

## Performance

| | stophwright, Rust | Patchright, Python | Playwright, Python |
|---|---:|---:|---:|
| Pages per second, 8 at once | **12.4** | 6.8 | 7.4 |
| Browser CPU per page | **0.20 s** | 0.43 s | 0.38 s |
| Browser memory, peak | **492 MiB** | 741 MiB | 646 MiB |
| Library memory, peak | **11 MiB** | 219 MiB | 203 MiB |
| Launch | 93 ms | 92 ms | 89 ms |
| Launch and load the first page | **250 ms** | 305 ms | 265 ms |

Medians on local pages, with the same normal Chrome, on a server with 4 cores and no graphics card.

## Platforms and features

Linux and macOS. Memory limits work on Linux only.

| Feature | Adds |
|---|---|
| `install` | `stophwright::install()`, which downloads Chromium from your own program |
| `cli` | The `stophwright` command |

Neither is on by default.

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
- [API reference](https://docs.rs/stophwright)
- [Examples](https://github.com/stophydotdev/stophwright/tree/main/rust/examples): small programs that read a page, log in and read many pages at once
- [Deploying](https://github.com/stophydotdev/stophwright/blob/main/rust/DEPLOY.md): servers, Docker and Fly.io
- [Benchmarks](https://github.com/stophydotdev/stophwright/blob/main/docs/benchmarks.md): every number, how we measured it, where we lose and what a page can still notice
- [llms-full.txt](https://raw.githubusercontent.com/stophydotdev/stophwright/main/llms-full.txt): all of it in one file, for AI tools
- The other packages: [Python](https://github.com/stophydotdev/stophwright/blob/main/python/README.md) and [Node.js](https://github.com/stophydotdev/stophwright/blob/main/node/README.md), with Playwright's API

## License

MIT. Playwright is Microsoft's, under Apache-2.0; stophwright is not affiliated with it. Please respect the terms of the websites you visit.

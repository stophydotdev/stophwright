# stophwright

Loads web pages in Chromium or Google Chrome from Rust, with few signs that a program drives the browser. It runs many reads at once, each with its own cookies and proxy, and needs no Node.js, Python or async runtime.

It runs on Linux and macOS. Memory limits work on Linux only.

## Start

```sh
cargo install stophwright --features cli --locked
stophwright install      # downloads Chromium into ~/.cache/stophwright
cargo add stophwright
```

```no_run
fn main() -> Result<(), stophwright::Error> {
    let browser = stophwright::launch()?;
    let mut page = browser.new_page()?;
    page.goto("https://example.com")?;
    println!("{}", page.text()?);
    Ok(())
}
```

Run it as a user other than root: Chromium's sandbox refuses root.

The browser it starts is the one `Launch::chrome` names, else `STOPHWRIGHT_CHROME`, else the downloaded one. Loading a page never downloads a browser. To install from your own program, turn on the feature `install` and call `stophwright::install()`. Microsoft Edge starts too, but says that it is headless.

Pages close and browsers stop when they drop.

## Many pages

A `Pool` starts browsers as they are needed and shares them between reads:

```no_run
use std::time::Duration;

use stophwright::{Filter, Pool, Read, Settings};

fn main() -> Result<(), stophwright::Error> {
    let pool = Pool::new(Settings::default());
    let read = Read {
        url: "https://example.com".to_owned(),
        proxy: Some("http://user:pass@proxy.example:8080".to_owned()),
        country: Some("DE".to_owned()),
        deadline: Duration::from_secs(30),
        filter: Filter::public(),
        ..Read::default()
    };
    let page = pool.read(&read)?.page;
    match &page.challenge {
        Some(challenge) if !challenge.cleared => println!("{} blocked it", challenge.vendor),
        _ => println!("{} {} {} bytes", page.status, page.url, page.html.len()),
    }
    Ok(())
}
```

- **Threads.** `pool.read` takes `&self`: call it from as many threads as you like. Past `Pool::capacity()`, or while memory is short, a read waits within its `deadline`.
- **Proxies.** `http://` or `socks5://`, with a login if it needs one. `country` sets the time zone and language; `timezone` and `locale` set each alone. With none of them, one request to `GeoJS` through the proxy finds the country of its exit, and `no_geo` skips that.
- **Challenges.** A bot challenge is not an error. The read waits up to 8 seconds for it to clear by itself, then reports its vendor and kind in `challenge`. Nothing solves one.
- **Where a page may go.** `Filter::public()` refuses private and local addresses, after redirects and for every image and script too. Set it whenever a stranger chooses the address. `.only(["example.com"])` allows only the sites you name. A page it stops fails with `ErrorKind::Refused`.
- **Cookies.** With `Read::state`, the outcome carries the cookies and localStorage, in Playwright's `storageState` format.
- **What to skip.** `Launch::block`, in `Settings::launch`, blocks ads, trackers, images and other files. The pool blocks images, fonts and media unless `Settings::block_heavy` is off.

### When a read takes the page

As soon as it has no reason to change. The page is parsed, its load event came or a second passed, and no data or script it asked its own site for is on its way. That ends at most 3 seconds after the page was parsed, or 4 for a page with little text that runs scripts. A page that asks for nothing more does not wait at all.

`until: Until::Parsed` takes the page once it is parsed. It is faster, and misses what scripts add later.

## Click, type and scroll

`Pool::with_page` lends a page in a context of its own for as long as your closure runs:

```no_run
use std::time::Duration;

use stophwright::{PageOptions, Pool, Settings};

fn main() -> Result<(), stophwright::Error> {
    let pool = Pool::new(Settings::default());
    let options = PageOptions::default();
    let (status, text, picture) = pool.with_page(Duration::from_secs(60), &options, |page| {
        let came = page.goto("https://example.com/search")?;
        page.click("input[name=q]")?;
        page.type_text("rust")?;
        page.press("Enter")?;
        page.wait_for(".results", Duration::from_secs(10))?;
        page.scroll(2000.0)?;
        Ok((came.status, page.text()?, page.screenshot()?))
    })?;
    println!("{status}: {} bytes of text, {} of PNG", text.len(), picture.len());
    Ok(())
}
```

`page.challenge(wait)` says whether a bot challenge is on the page.

To pause, call `page.wait(time)`, not `thread::sleep`: frames and workers that a page starts wait until a call of this library runs.

## A browser of your own

For a session that lives long, with a profile that is kept:

```no_run
use stophwright::{Blocked, Browser, Context, Launch};

fn main() -> Result<(), stophwright::Error> {
    let browser = Browser::launch(&Launch {
        profile: Some("profile".into()),
        proxy: Some("socks5://user:pass@proxy.example:1080".to_owned()),
        timezone: Some("Europe/Berlin".to_owned()),
        locale: Some("de-DE".to_owned()),
        block: vec![Blocked::Ads, Blocked::Trackers],
        memory: Some(2 << 30),
        ..Launch::default()
    })?;
    println!("Playwright or Puppeteer can join at {}", browser.cdp_url());

    let context = browser.context(Context::default())?;
    let mut page = context.new_page()?;
    page.goto("https://example.com")?;
    println!("context {}, tab {}", context.id(), page.id());
    Ok(())
}
```

`cdp_url()` is the browser's DevTools address, and `Browser::connect` takes one, `ws://` or `wss://`. Whoever reaches it controls the browser, so keep it private. On a browser that `connect` joins, a context's language and time zone reach every worker but the shared ones.

The profile belongs to the browser itself, for clients that join it. Each context and page made here has its own cookies, which go when it drops. To keep those, park the session.

## Sessions that move between machines

A `Parked` session is bytes: a context's settings, cookies, localStorage and page address. Store them anywhere, and wake them on any machine:

```no_run
use std::time::Duration;

use stophwright::{Context, Filter, Parked, Pool, Settings};

fn main() -> Result<(), stophwright::Error> {
    let pool = Pool::new(Settings::default());
    let (filter, limit) = (Filter::default(), Duration::from_secs(60));
    let parked = Parked::new(Context::default());
    let (page, parked) = pool.resume(&parked, Some("https://example.com"), limit, &filter)?;
    let stored = parked.to_bytes();
    println!("{}, {} bytes to store", page.status, stored.len());

    let parked = Parked::from_bytes(&stored)?;
    let (page, _) = pool.resume(&parked, None, limit, &filter)?;
    println!("{}", page.url);
    Ok(())
}
```

The bytes hold logins. `to_sealed_bytes` encrypts them with your key. A machine with no room fails within a second with `ErrorKind::Busy`, so the caller can try another.

## From async code

Every call blocks its thread, so hand it to the threads your runtime keeps for that. With tokio:

```no_run
use std::sync::Arc;

use stophwright::{Pool, Read, Settings};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = Arc::new(Pool::new(Settings::default()));
    let reads = ["https://example.com", "https://example.org"].map(|url| {
        let pool = Arc::clone(&pool);
        let read = Read { url: url.to_owned(), ..Read::default() };
        tokio::task::spawn_blocking(move || pool.read(&read))
    });
    for read in reads {
        println!("{}", read.await??.page.status);
    }
    Ok(())
}
```

A read that is waiting costs one sleeping thread. Dropping the task does not stop the read; its `deadline` does. A `Browser` and its pages stay on one thread, so give a long session a thread of its own.

## Errors

Match on `kind()`. Its `name()`, such as `too_large`, is for logs and API replies:

```no_run
use stophwright::{Error, ErrorKind};

fn status(error: &Error) -> u16 {
    match error.kind() {
        ErrorKind::Usage => 400,
        ErrorKind::Refused => 403,
        ErrorKind::TooLarge | ErrorKind::Limit => 413,
        ErrorKind::Busy => 503,
        ErrorKind::Timeout => 504,
        ErrorKind::Navigation | ErrorKind::Proxy | ErrorKind::Crashed => 502,
        _ => 500,
    }
}
```

`may_have_run()` says whether a click or a key may have reached the page before the call failed.

## Features

None is on by default.

| Feature | Adds |
|---|---|
| `install` | `install()`, which downloads the browser |
| `cli` | The `stophwright` program, whose `install` downloads the browser |

[Deploying](https://github.com/stophydotdev/stophwright/blob/main/rust/DEPLOY.md) covers servers, Docker and Fly.io. Use stophwright only on pages you have permission to access.

# Staying logged in

Everything on this page writes a login to disk or to bytes. Keep it as private as a password.

## Save the login and start from it

`login.json` holds the cookies and localStorage of a context:

```python
page.context.storage_state(path="login.json")

context = browser.new_context(storage_state="login.json")
page = context.new_page()
page.goto("https://quotes.toscrape.com")
```

```js
await page.context().storageState({ path: "login.json" });

const context = await browser.newContext({ storageState: "login.json" });
const account = await context.newPage();
await account.goto("https://quotes.toscrape.com");
```

## Keep a whole profile

A folder keeps the logins, history and cache of one browser between runs. One browser uses it at a time:

```python
profile = p.chromium.launch_persistent_context("profile")
tab = profile.pages[0]
tab.goto("https://quotes.toscrape.com")
profile.close()
```

```js
const profile = await chromium.launchPersistentContext("profile");
const [tab] = profile.pages();
await tab.goto("https://quotes.toscrape.com");
await profile.close();
```

In Rust, set `Launch::profile` for a [browser you keep yourself](browsers.md#keep-one-browser-in-rust). A pool refuses a profile.

## A profile that fits its proxy, in Python

`open_profile` opens such a folder with the time zone and language of the proxy's country:

```python
from stophwright.sync_api import open_profile, sync_playwright

proxy = {"server": "http://proxy.example:8080", "username": "user", "password": "pass"}

with sync_playwright() as p:
    profile = open_profile(p, "profile", proxy)
    profile.pages[0].goto("https://quotes.toscrape.com")
    profile.close()
```

- **The place:** it asks GeoJS, an outside service, through the proxy. It asks once, and again when the proxy's server or user name changes. Pass both `locale` and `timezone_id` to skip that.
- **The screen:** without a window, each new profile gets one of seven common sizes and keeps it.
- **Other options** are those of `launch_persistent_context`, and win over what it picks.

Profiles on one machine still share its graphics, sound and fonts, as they do in Chrome. With `stophwright.async_api`, write `await open_profile(...)`.

## Put a session to sleep, in Rust

A `Parked` session is bytes: cookies, localStorage, settings and the page's address. No browser runs while it sleeps, and it wakes on any machine:

```rust,no_run
use std::time::Duration;
use stophwright::{Context, Error, Filter, Parked, Pool};

fn sleep_and_wake(pool: &Pool, key: &[u8; 32]) -> Result<(), Error> {
    let (filter, limit) = (Filter::default(), Duration::from_secs(60));
    let session = Parked::new(Context::default());
    let (_, session) = pool.resume(&session, Some("https://quotes.toscrape.com"), limit, &filter)?;
    let stored = session.to_sealed_bytes(key)?;

    let session = Parked::from_sealed_bytes(&stored, key)?;
    let (page, _) = pool.resume(&session, None, limit, &filter)?;
    println!("{}", page.url);
    Ok(())
}
```

`to_sealed_bytes` encrypts the bytes with your key. `to_bytes` does not.

`resume` returns the session as it is after the read. Store that one, as the site may have changed its cookies.

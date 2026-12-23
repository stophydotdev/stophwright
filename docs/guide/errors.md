# Errors

## Python and Node.js

Errors are Playwright's own:

```python
from stophwright.sync_api import TimeoutError

try:
    page.goto("https://quotes.toscrape.com", timeout=10_000)
except TimeoutError:
    print("the page took too long")
```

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
| Chromium is not installed | Run `stophwright install`, in Node.js with `npx` before it |
| The sandbox cannot start | You run as root, or your system blocks it. Use another user, or pass `chromium_sandbox=False` or `chromiumSandbox: false` |

Turn the sandbox off only for pages you trust.

### Timeouts

A call waits up to 30 seconds. Change that for one call with `timeout`, as above, or for all calls of a page, in milliseconds:

```python
page.set_default_timeout(10_000)
```

```js
page.setDefaultTimeout(10_000);
```

### Finding out what went wrong

Set `DEBUG=pw:api` to print every call and what it waits for:

```sh
DEBUG=pw:api python script.py
```

Pass `headless=False`, or `headless: false`, to watch the browser.

## Rust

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

A page that answers 404 or 500 is not an error. Look at `page.status`.

`may_have_run()` says whether a click or a key may have reached the page before the call failed. Look at the page before you repeat one that must not happen twice.

`name()` is the kind as text for logs:

| Name | What went wrong |
|---|---|
| `usage` | The request is wrong: a bad address, selector, setting or script. Retrying cannot help. |
| `busy` | This machine is full. Retry on another, as an HTTP 503 tells a load balancer to. |
| `timeout` | The deadline passed first. |
| `navigation` | The page's address could not be loaded: no such host, a refused connection, a bad certificate. |
| `refused` | The `Filter` does not let the page go to its address, or to one it was redirected to. |
| `proxy` | The proxy refused, or its exit could not be looked up. |
| `too_large` | The page holds more than `Caps` lets a read carry. |
| `crashed` | The page's renderer crashed or its tab closed. The browser goes on. |
| `limit` | A renderer grew past `Launch::memory` and was killed. |
| `not_found` | No element matches the selector. |
| `hidden` | The element has no size on the page, so nothing can click it. |
| `connection` | The browser is gone, or cannot be reached. |
| `protocol` | The browser gave an answer this crate cannot use. |
| `launch` | No browser is installed, or it could not start. |
| `install` | The browser could not be downloaded. |
| `lists` | The filter lists that ad and tracker blocking uses could not be fetched. |
| `wrong_key` | The key does not open the sealed bytes. |
| `io` | A file could not be read or written. |

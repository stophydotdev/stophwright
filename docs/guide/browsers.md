# Choosing the browser

Chromium starts unless you ask for another. It is Google's Chrome for Testing, unchanged.

```python
p.chromium.launch()                                   # Chromium
p.chromium.launch(channel="chrome")                   # Google Chrome
p.chromium.launch(executable_path="/path/to/chrome")  # your own
p.chromium.launch(headless=False)                     # with a window
```

```js
await chromium.launch();                                      // Chromium
await chromium.launch({ channel: "chrome" });                 // Google Chrome
await chromium.launch({ executablePath: "/path/to/chrome" }); // your own
await chromium.launch({ headless: false });                   // with a window
```

`stophwright install chrome` installs Google Chrome if the machine has none. In Node.js, put `npx` before it.

Rust starts the browser `Launch::chrome` names, else the one in the variable `STOPHWRIGHT_CHROME`, else the downloaded Chromium. For Google Chrome, give its path. It always runs headless.

In Rust, `Launch { google_chrome: true, .. }` has Chromium say it is Google Chrome of the same version, for sites that refuse Chromium by its name.

## Keep one browser, in Rust

For a browser you hold yourself instead of a pool:

```rust,no_run
use stophwright::{Browser, Context, Launch};

fn main() -> Result<(), stophwright::Error> {
    let browser = Browser::launch(&Launch::default())?;
    let context = browser.context(Context::default())?;
    let mut page = context.new_page()?;
    page.goto("https://quotes.toscrape.com")?;
    println!("{}", page.text()?);
    Ok(())
}
```

It closes when it drops.

## Join a browser that already runs

- **Rust:** `browser.cdp_url()` lets another program join yours. In `with_page`, `page.cdp_url()` and `page.id()` lead it to the page you hold. `Browser::connect` joins one that runs elsewhere.
- **Python and Node.js:** `connect_over_cdp()` and `connectOverCDP()` are Playwright's own, and hide nothing.

Whoever has the address of a browser controls it. Keep it private.

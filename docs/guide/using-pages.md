# Clicking, typing and screenshots

## Fill in a form

```python
page.goto("https://quotes.toscrape.com/login")
page.fill("#username", "demo")
page.fill("#password", "demo")
page.click("input[type=submit]")
page.get_by_text("Logout").wait_for()
```

```js
await page.goto("https://quotes.toscrape.com/login");
await page.fill("#username", "demo");
await page.fill("#password", "demo");
await page.click("input[type=submit]");
await page.getByText("Logout").waitFor();
```

In Rust, `with_page` lends you a page for as long as your closure runs:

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

Two things differ in Rust:

- `click` acts on the element where it stands. Call `wait_for` first if the page is still building it. Playwright waits until the element stops moving.
- To pause, call `page.wait(time)`, not `thread::sleep`. What the page starts waits until you call this library.

## Take a screenshot

Of the whole page, not only the part in the window:

```python
page.screenshot(path="page.png", full_page=True)
```

```js
await page.screenshot({ path: "page.png", fullPage: true });
```

```rust,no_run
use std::time::Duration;
use stophwright::{Error, PageOptions, Pool};

fn screenshot(pool: &Pool) -> Result<Vec<u8>, Error> {
    pool.with_page(Duration::from_secs(60), &PageOptions::default(), |page| {
        page.goto("https://quotes.toscrape.com")?;
        page.screenshot_full()
    })
}
```

A PNG is packed for speed, so its file is larger than Playwright's, with the same pixels. For a small file, take a JPEG with `type="jpeg"` in Python or `type: "jpeg"` in Node.js.

The Rust bytes are a PNG. `page.screenshot()` takes only the window.

A picture is as wide as the page: 1920 pixels headless, 1904 on Windows. In Python and Node.js, set `viewport` for another size, such as Playwright's 1280 by 720.

A pool blocks images, fonts and media by default. For a screenshot that shows them, make the pool with `block_heavy: false`.

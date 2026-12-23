# Reading pages

Wait until the content is there, then read it.

## Read a page built with JavaScript

Python and Node.js wait for an element you name:

```python
page.goto("https://quotes.toscrape.com/js/")
page.wait_for_selector(".quote")

for quote in page.locator(".quote").all():
    print(quote.locator(".author").inner_text(), quote.locator(".text").inner_text())
```

```js
await page.goto("https://quotes.toscrape.com/js/");
await page.waitForSelector(".quote");

for (const quote of await page.locator(".quote").all()) {
  console.log(await quote.locator(".author").innerText(), await quote.locator(".text").innerText());
}
```

In Rust, `pool.read` waits for the page's own requests and scripts, so you name nothing. To take several values, run a script. It returns JSON:

```rust,no_run
use std::time::Duration;
use stophwright::{Error, PageOptions, Pool};

fn print_quotes(pool: &Pool) -> Result<(), Error> {
    let quotes = pool.with_page(Duration::from_secs(60), &PageOptions::default(), |page| {
        page.goto("https://quotes.toscrape.com/js/")?;
        page.evaluate("[...document.querySelectorAll('.text')].map((quote) => quote.innerText)")
    })?;
    println!("{}", quotes[0]);
    Ok(())
}
```

## Read the data behind a page

Many pages load JSON. Taking it directly is faster than reading it off the page:

```python
with page.expect_response(lambda r: "/api/quotes" in r.url) as answer:
    page.goto("https://quotes.toscrape.com/scroll")

print(answer.value.json()["quotes"][0]["text"])
```

```js
const answer = page.waitForResponse((response) => response.url().includes("/api/quotes"));
await page.goto("https://quotes.toscrape.com/scroll");

const { quotes } = await (await answer).json();
console.log(quotes[0].text);
```

The Rust crate does not give you a page's responses.

## Know when a site blocked you

A blocked page often answers with a normal status. In Rust, every read says whether it met a bot challenge:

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

A read gives a challenge up to 8 seconds to clear by itself, then reports it. `Context::challenge_wait` changes that for a page you open with `with_page`.

In Python and Node.js, wait for an element that only the real page has, and treat a timeout as a block.

stophwright does not solve CAPTCHAs.

## Trade completeness for speed, in Rust

`until: Until::Parsed` takes the page as soon as its document is parsed. It is faster and can miss what a script adds later.

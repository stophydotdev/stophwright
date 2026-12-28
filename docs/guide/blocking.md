# Blocking requests

## Skip what you do not read

Block images before you open the page:

```python
page.route("**/*.{png,jpg,jpeg,gif,webp}", lambda route: route.abort())
```

```js
await page.route("**/*.{png,jpg,jpeg,gif,webp}", (route) => route.abort());
```

A Rust pool blocks images, fonts and media by default. `block_heavy: false` loads them.

## Block ads and trackers, in Rust

```rust,no_run
use stophwright::{Blocked, Launch, Pool, Settings};

let pool = Pool::new(Settings {
    launch: Launch {
        block: vec![Blocked::Ads, Blocked::Trackers],
        ..Launch::default()
    },
    ..Settings::default()
});
```

`Blocked::Ads` uses EasyList and `Blocked::Trackers` uses EasyPrivacy. They are downloaded once and kept. Blocking scripts or stylesheets is possible too, but a site can easily detect it.

## Open addresses you do not trust, in Rust

When someone else chooses the address, keep the page away from your own network:

```rust,no_run
use stophwright::{Filter, Read};

fn from_a_stranger(url: String) -> Read {
    Read {
        url,
        filter: Filter::public(),
        ..Read::default()
    }
}
```

It refuses private and local addresses, after redirects and for every image and script too. A refused page fails with `ErrorKind::Refused`.

Through a proxy, the proxy gets the address that was checked. If yours turns addresses down, set `name_to_proxy: true` on the filter: it then gets the name after the same check. It looks the name up again, so a hostile name can still lead into the proxy's own network, never into yours.

A paid proxy by the gigabyte carries images and scripts too. `split: Some(Split { sites, others })` on the filter keeps only `sites` and their subdomains on the context's proxy and sends every other host through the proxy `others`. A site whose own checks compare addresses may notice, so name the hosts of its bot checks as well.

`Filter::public().only(["example.com"])` allows only the sites you name and their subdomains. Name the sites a page's scripts come from as well.

Python and Node.js have no such filter. Run the browser where it cannot reach your network.

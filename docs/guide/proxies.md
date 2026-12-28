# Proxies

Give each context or read its own proxy, and match the language and time zone to the proxy's country. A German address with an American clock stands out.

```python
context = browser.new_context(
    proxy={"server": "http://proxy.example:8080", "username": "user", "password": "pass"},
    locale="de-DE",
    timezone_id="Europe/Berlin",
)
```

```js
const german = await browser.newContext({
  proxy: { server: "http://proxy.example:8080", username: "user", password: "pass" },
  locale: "de-DE",
  timezoneId: "Europe/Berlin",
});
```

In Rust, `country` sets both:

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

`http://`, `https://` and `socks5://` work. With `https://`, the login travels inside TLS, and a proxy whose certificate does not match its name is refused. Without `country`, the crate asks GeoJS, an outside service, through the proxy where it is. `no_geo: true` skips that.

In Python, `open_profile` finds the place of the proxy itself and keeps it with the login. See [Staying logged in](logins.md#a-profile-that-fits-its-proxy-in-python).

## WebRTC

A page can use WebRTC to find your own address behind a proxy. stophwright never lets it go around the proxy, so the page finds none. To test a WebRTC app in Python, pass `args=["--webrtc-ip-handling-policy=default"]` to `launch()`; in Node.js, `args: ["--webrtc-ip-handling-policy=default"]`.

## Good habits

- Keep one identity per login: the same proxy country, language and profile.
- Do not set a user agent. It would disagree with the rest of the browser.

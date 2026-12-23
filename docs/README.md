# stophwright guide

One page for each task. Each shows Python, Node.js and Rust.

| Page | What it covers |
|---|---|
| [Quick start](guide/quick-start.md) | Installing, and opening a first page |
| [Reading pages](guide/reading-pages.md) | Waiting for content, taking JSON, knowing when a site blocked you |
| [Clicking, typing and screenshots](guide/using-pages.md) | Forms, keys and images of a page |
| [Staying logged in](guide/logins.md) | Saved logins, profiles, sessions that sleep |
| [Proxies](guide/proxies.md) | A proxy per context, with its language and time zone |
| [Opening many pages at once](guide/many-pages.md) | Contexts, the Rust pool, tokio |
| [Blocking requests](guide/blocking.md) | Images, ads, and addresses you do not trust |
| [Choosing the browser](guide/browsers.md) | Chromium, Google Chrome, your own, with or without a window |
| [Errors](guide/errors.md) | What can fail, and what to do |
| [Running on a server](guide/servers.md) | Linux, the sandbox, Docker |

## Reference

- [From Playwright or Patchright](switching.md): what to change, and what behaves differently
- [Benchmarks](benchmarks.md): every number, how we measured it and where we lose
- [Rust API](https://docs.rs/stophwright), and Playwright's for [Python](https://playwright.dev/python/docs/intro) and [Node.js](https://playwright.dev/docs/intro)
- [Contributing](contributing.md) and [releasing](releasing.md)

## For AI tools

[`llms.txt`](../llms.txt) is a short map of these pages, with the rules that prevent mistakes. [`llms-full.txt`](../llms-full.txt) is all of them in one file: give it to a coding agent.

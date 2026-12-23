# stophwright

A browser library for Python, Node.js and Rust. It drives Chromium or Google Chrome with few signs of automation.

- `python/` and `node/` put a filter (`driver/`) between Playwright and the browser. Both ship the same files.
- `rust/` talks to the browser itself and adds a pool of pages.
- `docs/` holds the guide. Run `python3 .github/llms.py` after you change it.

Read [docs/contributing.md](docs/contributing.md) before you change anything: it has the checks to run, the rules for code and the rules for a pull request. Nobody pushes to `main`.

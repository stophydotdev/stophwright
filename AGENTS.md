# stophwright

A browser library for Python, Node.js and Rust. It drives Chromium or Google Chrome with few signs of automation.

This file is for you, the agent. The rules for everyone are in [docs/contributing.md](docs/contributing.md): the checks to run, the code rules and the pull request rules. Read both before you change anything.

## What we never trade away

1. **Pages must not notice.** A faster launch that shows a page one more sign of automation is a regression.
2. **The browser tells the truth about itself.** The user agent, client hints and version match the browser that really runs. When you cannot be sure, ask the browser.
3. **It works like Playwright.** In Python and Node.js a Playwright script needs only its import changed.
4. **The sandbox stays on**, and so do Chromium's memory protections.
5. **It stays small and fast**, as a measurement shows and not as you expect.

## Where code lives

- `node/driver/` is a filter between Playwright and the browser. `python/stophwright/driver/` is the same files. Edit `node/driver`, then run `cp node/driver/*.cjs python/stophwright/driver/`.
- `node/src/` and `python/stophwright/` start Playwright with that filter and choose the browser's switches.
- `rust/` talks to the browser itself and adds a pool of pages.
- `docs/` holds the guide. Run `python3 .github/llms.py` after you change it or a readme.

## Before you start

- Start from the newest `main`: `git fetch origin && git switch -c <name> origin/main`. On an open branch, merge `origin/main` before you continue and again before you ask for a review.
- Find out why the code is the way it is. Read its docs, its tests and `git log -p` on the file. Much of it answers a quirk of Chromium or a sign that a page could find.
- One request is one pull request. If you find a second problem, report it and leave it.

## Touch every place

Most bugs here are a change that works in the one case you tried. Before you call it done, go through this list:

- **Packages.** Python, Node.js and Rust have their own switches and their own way to start the browser. Change all of them, or say in the pull request why one differs.
- **Ways to start.** `launch`, `launch_persistent_context`, headless and with a window. A persistent profile starts with a page and workers already open.
- **Browsers.** The one we download, Google Chrome, and a system Chromium that is a shell script.
- **Frames and workers.** The main page, iframes from other sites, popups, and shared and service workers.
- **Systems.** Linux, macOS and Windows for Python and Node.js. Linux and macOS for Rust.
- **Navigation.** Going back, reloading, and closing a page while a call runs.
- **Defaults.** A changed default needs its docs changed and a measurement of what it costs.

## Prove it

- Run the checks and tests of each package you changed, with a browser. A skipped test did not pass. Say how many you skipped and why.
- A change to `node/driver` or to a browser switch needs a test of what a page sees, in `python/tests/test_what_pages_see.py` or beside it.
- A new switch or a disabled feature needs its reason: what it saves, and how you checked that no page can tell.
- For a speed or memory claim, compare with `main` on the same machine and browser, in alternating runs with nothing else running. Give the number of runs. Leave out a gain that is smaller than the difference between two runs.
- Fix the cause of a failing test. Never skip, loosen or repeat a test to make it pass.

## Pull requests

- Open one only when the person you work for asks for it. Never push to `main`, merge, tag, publish or raise a version on your own.
- The `contribution` check refuses a title without a scope and a description without the four sections of `.github/pull_request_template.md`.
- Report what you saw, failures included. Name what you could not check.
- End the description with the model and the tool that did the work.

## Style

- Solve the problem with the least code that is correct. Delete what your change makes useless.
- Write no comments except docs, and those only for what the code cannot show. `python3 .github/check.py` refuses plain comments, filler words and files over 12,000 bytes. Split a file by job, not by size.
- Use plain words and short sentences in docs and messages.
- Commit no plans, notes, logs or build output.
- Stop only the processes you started, by their id. The person's own browser may run on the same machine.

If a rule here stops the task, say so and ask before you break it.

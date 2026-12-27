# Benchmarks

Measured on 23 December 2026, before the first release. Every library drove the same browser, Chrome for Testing 159, headless, with its own default settings.

- **All three languages:** 1.7 to 1.8 times the pages per second of Patchright in the same language with eight pages at once (Rust against its Python package), for about half the browser CPU and about a third less browser memory at its peak.
- **Rust:** running a script or reading text takes 0.2 ms, against 1.2 to 2.4 ms with the others, and the library itself takes 11 MiB.
- **Python and Node.js:** one page at a time loads about 15% faster than with Patchright. The browser does most of that work, so no library can make it many times faster. Launching takes a few milliseconds longer, [as below](#where-we-lose).

## Signs a page can find

A page of ours looks for 21 signs that a program drives the browser.

| | Signs found | Features that work |
|---|---:|---:|
| stophwright, Rust | **0 of 19** | its own API |
| stophwright, Python | **1 of 21** | 9 of 9 |
| Patchright, Python | 5 of 21 | 5 of 9 |
| Playwright, Python | 16 of 21 | 9 of 9 |

- Two signs need features the Rust library lacks, init scripts and exposed functions, so they do not apply to it.
- The Node.js package uses the same filter as the Python one and has its own tests, but did not run through this table.
- **Set up as its guide advises,** with a visible window and `no_viewport`, Patchright shows 2: two tabs with focus, and an embedded site that shares storage. We used Chrome for Testing, not the Google Chrome it recommends.
- Patchright runs `evaluate` apart from the page by default, so a page cannot see it. Ours runs in the page, as in Playwright, and looks like the page's own script.
- The nine features are `go_back`, reading a page's globals, reading an init script's values, `expose_function`, console events, routes, locators, screenshots and downloads. Patchright leaves out the console on purpose.

### What a page can still notice

With the Python and Node.js packages:

- Two tabs both say they have focus. This is the one sign of the 21. Chromium stops drawing a tab that says otherwise, so clicks and screenshots there would hang. Give each page its own context, and no page can find the other.
- A page that replaces its own functions sees `evaluate` call them, as if one of its own scripts did, but at a line the page may not have.
- Closing a tab of a context with its own language or time zone can show the browser's own to another open tab of the same site.
- A page that is already open can watch `expose_function` add its name. Call it before you open the page.
- `console.table` on a large object is slow once your script listens to the console or to page errors, or records a trace.

## Speed and cost

Medians, in milliseconds unless the row says otherwise. In each cell with two numbers: Python / Node.js.

| | stophwright, Rust | stophwright | Patchright | Playwright |
|---|---:|---:|---:|---:|
| Pages per second, 8 at once | 12.4 | 11.5 / 11.4 | 6.8 / 6.6 | 7.4 / 7.6 |
| Browser CPU per page | 200 | 219 / 216 | 435 / 431 | 383 / 375 |
| Browser memory, peak, MiB | 492 | 517 / 512 | 741 / 726 | 646 / 649 |
| Browser memory, idle, MiB | 273 | 292 / 293 | 287 / 297 | 260 / 257 |
| Library memory, peak, MiB | 11 | 197 / 175 | 219 / 156 | 203 / 162 |
| Library CPU per page | 3 | 28 / 18 | 25 / 19 | 21 / 17 |
| Start the library | none to start | 346 / 353 | 409 / 341 | 410 / 338 |
| Launch | 93 | 102 / 105 | 92 / 99 | 89 / 101 |
| Launch and load the first page | 250 | 265 / 267 | 305 / 303 | 265 / 282 |
| Load a large page | 434 | 458 / 453 | 492 / 472 | 479 / 462 |
| Load a page with 5 frames | 220 | 246 / 249 | 287 / 274 | 287 / 275 |
| Click | 17 | 34 / 34 | 34 / 34 | 34 / 34 |
| Close the browser | 37 | 78 / 88 | 91 / 94 | 82 / 83 |

Times that half, 95% and 99% of the calls stay under:

| | stophwright, Rust | stophwright, Python | Patchright, Python | Playwright, Python |
|---|---:|---:|---:|---:|
| Load a page, one at a time | 147 / 171 / 182 | 172 / 196 / 214 | 206 / 244 / 256 | 190 / 228 / 253 |
| Load a page, 8 at once | 642 / 732 / 775 | 688 / 861 / 938 | 1,186 / 1,395 / 1,469 | 1,094 / 1,558 / 1,708 |
| Run a script | 0.22 / 0.86 / 1.29 | 1.7 / 2.5 / 4.5 | 2.0 / 3.2 / 5.9 | 1.7 / 3.0 / 4.9 |
| Read an element's text | 0.21 / 0.70 / 1.06 | 2.3 / 3.7 / 8.2 | 2.4 / 4.4 / 7.3 | 2.3 / 4.2 / 7.1 |

- Rust clicks an element where it stands. Playwright and Patchright first wait until it stops moving, which is most of their time.
- Rust reads the text with a script, as it has no locators.

### Where we lose

- **Launch,** Python and Node.js: 4 to 13 ms slower than the others. The first launch of each browser build takes about 20 ms more, as stophwright asks the browser for its version once and keeps the answer.
- **Library CPU,** Python: 3 to 7 ms more per page, for the filter that hides the driver. The browser saves about 160 to 215 ms.
- **Browser memory when idle:** about 35 MiB more than Playwright.
- **Library memory at its peak,** Node.js: 13 to 20 MiB more than the others.

### How it was measured

- **Machine:** a cloud server with 4 cores of an Intel Xeon at 2.1 GHz, 16 GB and no graphics card, with nothing else heavy running on it.
- **Pages:** served from the same machine, so no network and no real website.
- **Page size:** the default of that version, 1280 by 720 for Python and Node.js. Headless it is 1920 by 945 now (1904 by 937 on Windows), which cost 3 to 12% more browser CPU, 3 to 8% of the pages per second and about 8% more memory in later tests.
- **Rounds:** six, with the libraries taking turns: 18 launches, 252 loads one at a time, 504 loads at 8 at once and 840 calls for each library.
- **Memory** is PSS, which counts shared memory once.
- **Versions:** Playwright 1.65.2, Patchright 1.64.4 on PyPI and 1.65.2 on npm. The sandbox was off for all.

## What this does not show

- **Protected websites.** We have not measured any with this version.
- **An outside judge.** We wrote the signs ourselves, and we know our own weak points.
- **A machine with a graphics card, macOS or Windows.**

# Releasing

For maintainers. Start the `release` workflow by hand on `main`, with the package and its version. It tests, builds and publishes that one package. No token is stored: each registry trusts this repository, `release.yml` and an environment.

| Package | Environment | Before the first release |
|---|---|---|
| Python | `pypi` | Add a pending publisher for `stophwright` on PyPI. It does not reserve the name. |
| Node.js | `npm` | Publish the first version from a signed-in computer, then add the trusted publisher: npm needs the package to exist. |
| Rust | `crates` | The same, for crates.io. |

Give each environment a required reviewer in the repository's settings.

## What belongs in this repository

- Finding or downloading the browser, starting it and closing it.
- A pool of pages, each with its own cookies, storage, proxy, country and limits.
- Loading a page until its content is there, and saying when a site blocked it.
- Cookies and storage, and ad blocking.

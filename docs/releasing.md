# Releasing

For maintainers. Raise the version of a package in a pull request and merge it. The `release` workflow finds each package whose version its registry does not have, tests it on every platform it supports, then publishes it. One package that fails does not hold up the others. A version that is out already is left alone.

| Package | Version | Environment |
|---|---|---|
| Python | `python/pyproject.toml` | `pypi` |
| Node.js | `node/package.json` and `node/package-lock.json`: run `npm version --no-git-tag-version` | `npm` |
| Rust | `rust/Cargo.toml` and `rust/Cargo.lock` | `crates` |

No token is stored. Each registry has a trusted publisher for the owner `stophydotdev`, the repository `stophwright`, the workflow `release.yml` and the environment above. If a job fails, fix the cause and run it again: nothing is published twice.

## What belongs in this repository

- Finding or downloading the browser, starting it and closing it.
- A pool of pages, each with its own cookies, storage, proxy, country and limits.
- Loading a page until its content is there, and saying when a site blocked it.
- Cookies and storage, and ad blocking.

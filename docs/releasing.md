# Releasing

For maintainers. A merge to `main` publishes nothing. A tag does.

1. Raise the version of all three packages in a pull request, and merge it. They always share one version.
2. On GitHub, open Releases, choose **Draft a new release**, and create the tag `v` and the version on `main`, such as `v0.1.2`. Publish it.

The `release` workflow stops if a package has another version than the tag, or if the tag is not on `main`. It then tests each package on every platform it supports and publishes it. One package that fails does not hold up the others.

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

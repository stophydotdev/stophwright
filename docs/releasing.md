# Releasing

For maintainers. To release, raise the version of all three packages in a pull request and merge it. They always share one version, and CI refuses a pull request where they differ.

The `release` workflow runs on each merge. If the version has a tag, it does nothing. If the version is new, it creates the tag and a GitHub release with notes, tests each package on every platform it supports, and publishes it. One package that fails does not hold up the others.

| Package | Version | Environment |
|---|---|---|
| Python | `python/pyproject.toml` | `pypi` |
| Node.js | `node/package.json` and `node/package-lock.json`: run `npm version --no-git-tag-version` | `npm` |
| Rust | `rust/Cargo.toml` and `rust/Cargo.lock` | `crates` |

No token is stored. Each registry has a trusted publisher for the owner `stophydotdev`, the repository `stophwright`, the workflow `release.yml` and the environment above. If a job fails for a reason outside the code, run it again: nothing is published twice. If the code is wrong, fix it and raise the version.

## What belongs in this repository

- Finding or downloading the browser, starting it and closing it.
- A pool of pages, each with its own cookies, storage, proxy, country and limits.
- Loading a page until its content is there, and saying when a site blocked it.
- Cookies and storage, and ad blocking.

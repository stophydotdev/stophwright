# Releasing

For maintainers. To release, raise the version of all three packages in a pull request and merge it. They always share one version, and CI refuses a pull request where they differ.

The `release` workflow runs on each merge:

1. It asks each registry whether it has the version. If all three do, it stops.
2. It tests the packages that lack it, on every platform they support.
3. When all of them pass, it creates the tag and a GitHub release with notes.
4. It publishes each package from the tag, never from a later commit.

So a tag names a version that passed its tests. If a release stops halfway, the next merge finishes it from the same tag.

| Package | Version | Environment |
|---|---|---|
| Python | `python/pyproject.toml` | `pypi` |
| Node.js | `node/package.json` and `node/package-lock.json`: run `npm version --no-git-tag-version` | `npm` |
| Rust | `rust/Cargo.toml` and `rust/Cargo.lock` | `crates` |

No token is stored. Each registry has a trusted publisher for the owner `stophydotdev`, the repository `stophwright`, the workflow `release.yml` and the environment above. If a job fails for a reason outside the code, run it again: nothing is published twice. If a test finds a bug, there is no tag yet: fix the bug and merge, and the same version is released. Once there is a tag, a fix needs a new version.

## What belongs in this repository

- Finding or downloading the browser, starting it and closing it.
- A pool of pages, each with its own cookies, storage, proxy, country and limits.
- Loading a page until its content is there, and saying when a site blocked it.
- Cookies and storage, and ad blocking.

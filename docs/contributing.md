# Contributing

| Folder | Check | Test |
|---|---|---|
| all | `python3 .github/check.py` | |
| `docs/` | `python3 .github/llms.py --check`. Without `--check` it writes `llms-full.txt` again | |
| `python/` | `uv run ruff format --check . && uv run ruff check . && uv run basedpyright` | `uv run pytest` |
| `node/` | `npm run check` | `npm test` |
| `rust/` | `cargo fmt --check && cargo clippy --all-targets` | `cargo test` |

Tests need a browser: run `stophwright install`. In `rust/`, `STOPHWRIGHT_CHROME` names another browser to test.

- Names carry the meaning. Write a doc for a constraint, a unit or a quirk of Chromium or Playwright, never for what the next line does.
- Fix the code before you turn a lint off. Where one is wrong, turn it off in the smallest place and say why.
- `node/driver` and `python/stophwright/driver` are the same files, because each package ships its own copy. Change both; a test compares them.
- A change to the driver filter needs a test of what a page sees.

## Pull requests

`main` changes only through a pull request. GitHub refuses a push to it, from maintainers too.

- Solve one problem, in under 1,500 changed lines.
- Write the title as `type(scope): what changed`, in lowercase. The types are `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `chore` and `ci`. The scopes are `python`, `node`, `rust`, `docs` and `repo`.
- Fill in the four sections of the template. Under Verification, say what you ran and what you saw.
- Open an issue before you write a new feature.
- Start from the newest `main`, and merge it again before you ask for a review.
- Agents follow [AGENTS.md](../AGENTS.md) too. Whoever opens the pull request answers for what an agent wrote.

A pull request runs the tests of the packages it changes, on Linux. Windows and macOS run before a release. A maintainer can run them earlier on any branch: open Actions, choose `ci`, then **Run workflow**.

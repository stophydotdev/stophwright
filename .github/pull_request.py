"""Rejects a pull request whose title, description or size breaks docs/contributing.md."""

from __future__ import annotations

import os
import re
import sys

MAX_LINES = 1_500
TITLE = re.compile(
    r"(?:feat|fix|perf|refactor|test|docs|chore|ci)"
    r"\((?:python|node|rust|docs|repo)\): [^A-Z\s].*[^.\s]"
)
SECTIONS = ("Problem", "Change", "Scope", "Verification")
HIDDEN = re.compile(r"<!--.*?-->", re.DOTALL)


def empty_sections(body: str) -> list[str]:
    """Name the sections that are missing or hold only the template's hints."""
    parts = re.split(r"^## +(.+?)\s*$", HIDDEN.sub("", body), flags=re.MULTILINE)
    written = {name for name, text in zip(parts[1::2], parts[2::2], strict=True) if text.strip()}
    return [name for name in SECTIONS if name not in written]


def problems(title: str, body: str, lines: int) -> list[str]:
    """Describe everything to change before a review."""
    found = [f'The section "{name}" is missing or empty.' for name in empty_sections(body)]
    if not TITLE.fullmatch(title):
        found.append(
            "The title is not `type(scope): what changed` in lowercase, "
            "such as `fix(node): a closed tab ends its workers`."
        )
    if lines > MAX_LINES:
        found.append(f"{lines} changed lines, over {MAX_LINES}. Split it, one problem in each.")
    return found


def main() -> int:
    """Check the pull request that the workflow describes in the environment."""
    found = problems(
        os.environ["TITLE"],
        os.environ["BODY"].replace("\r\n", "\n"),
        int(os.environ["ADDED"]) + int(os.environ["DELETED"]),
    )
    for problem in found:
        sys.stdout.write(f"::error::{problem}\n")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())

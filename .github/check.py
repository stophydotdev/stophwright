"""Rejects what no linter here looks for: plain comments, long files and filler words."""

from __future__ import annotations

import re
import subprocess
import sys
import tokenize
from pathlib import Path

MAX_BYTES = 12_000
"""About 3,000 tokens."""
CODE = {".cjs", ".py", ".rs", ".ts"}
PROSE = {*CODE, ".md"}
DIRECTIVES = ("#!", "# noqa: ")
SLASH_COMMENT = re.compile(r"(?:^|[;{},)]\s)\s*(//(?![/!]).*)")
FILLER = re.compile(
    r"\u2014|[\u2600-\u27bf\U0001f300-\U0001faff]|\b(?:blazing(?:ly)?|comprehensive|cutting-edge|"
    r"delve|effortless(?:ly)?|leverag(?:e|es|ing)|powerful|robust|seamless(?:ly)?|"
    r"state-of-the-art|under the hood|unleash|utiliz(?:e|es|ing))\b",
    re.IGNORECASE,
)


def plain_comments(path: Path) -> list[tuple[int, str]]:
    """Find comments that are neither documentation nor an instruction to a tool."""
    if path.suffix != ".py":
        lines = enumerate(path.read_text(encoding="utf-8").splitlines(), 1)
        return [
            (number, found[1]) for number, line in lines if (found := SLASH_COMMENT.search(line))
        ]
    with path.open("rb") as file:
        return [
            (token.start[0], token.string)
            for token in tokenize.tokenize(file.readline)
            if token.type == tokenize.COMMENT and not token.string.startswith(DIRECTIVES)
        ]


def problems(path: Path) -> list[str]:
    """Describe everything wrong with one file."""
    lines = path.read_text(encoding="utf-8").splitlines()
    found = [
        f"{path}:{number}: filler: {match[0]}"
        for number, line in enumerate(lines, 1)
        if (match := FILLER.search(line))
    ]
    if path.suffix in CODE:
        found += [f"{path}:{number}: comment: {text}" for number, text in plain_comments(path)]
        size = path.stat().st_size
        if size > MAX_BYTES:
            found.append(f"{path}: {size} bytes, over {MAX_BYTES}")
    return found


def main() -> int:
    """Check every file git knows or would add."""
    listed = subprocess.run(
        ["git", "ls-files", "-co", "--exclude-standard"],  # noqa: S607 git comes from PATH
        capture_output=True,
        check=True,
        encoding="utf-8",
    )
    own = Path(__file__).resolve()
    paths = [path for path in map(Path, listed.stdout.splitlines()) if path.suffix in PROSE]
    found = [
        problem
        for path in paths
        if path.exists() and path.resolve() != own
        for problem in problems(path)
    ]
    sys.stdout.write("".join(f"{problem}\n" for problem in found))
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())

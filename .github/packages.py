"""Says which packages to test: the one named, those a pull request changed, or all."""

from __future__ import annotations

import os
import subprocess
import sys

PACKAGES = ("python", "node", "rust")
SHARED = (".github/workflows/ci.yml", ".github/packages.py")
"""A change to one of these tests every package."""
DRIVER = "node/driver/"
"""The Python package ships a copy of this folder, and its tests compare the two."""


def changed_files() -> list[str]:
    """List what the merge commit of a pull request changes on its base."""
    listed = subprocess.run(
        ["git", "diff", "--name-only", "HEAD^1"],  # noqa: S607 git comes from PATH
        capture_output=True,
        check=True,
        text=True,
    )
    return listed.stdout.splitlines()


def touched(files: list[str]) -> set[str]:
    """Name the packages that these files can break."""
    if any(file in SHARED for file in files):
        return set(PACKAGES)
    found = {package for package in PACKAGES if any(f.startswith(f"{package}/") for f in files)}
    if any(file.startswith(DRIVER) for file in files):
        found.add("python")
    return found


def main() -> int:
    """Print one ``name=true`` or ``name=false`` line for each package."""
    chosen = set(sys.argv[1:])
    if not chosen:
        on_pull_request = os.environ.get("GITHUB_EVENT_NAME") == "pull_request"
        chosen = touched(changed_files()) if on_pull_request else set(PACKAGES)
    for package in PACKAGES:
        sys.stdout.write(f"{package}={'true' if package in chosen else 'false'}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

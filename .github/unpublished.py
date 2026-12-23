"""Says, for each package, whether its registry lacks the version in this repository."""

from __future__ import annotations

import json
import sys
import tomllib
import urllib.error
import urllib.request
from http import HTTPStatus
from pathlib import Path

ROOT = Path(__file__).parent.parent
NAME = "stophwright"


def is_published(url: str) -> bool:
    """Ask a registry for one version. Any answer but yes or no is an error."""
    request = urllib.request.Request(url, headers={"User-Agent": f"{NAME}-release"})  # noqa: S310 always https
    try:
        with urllib.request.urlopen(request, timeout=30):  # noqa: S310 always https
            return True
    except urllib.error.HTTPError as error:
        if error.code == HTTPStatus.NOT_FOUND:
            return False
        raise


def main() -> int:
    """Print one ``name=true`` or ``name=false`` line for each package."""
    python = tomllib.loads((ROOT / "python/pyproject.toml").read_text(encoding="utf-8"))
    node = json.loads((ROOT / "node/package.json").read_text(encoding="utf-8"))
    rust = tomllib.loads((ROOT / "rust/Cargo.toml").read_text(encoding="utf-8"))
    versions = {
        "python": f"https://pypi.org/pypi/{NAME}/{python['project']['version']}/json",
        "node": f"https://registry.npmjs.org/{NAME}/{node['version']}",
        "rust": f"https://crates.io/api/v1/crates/{NAME}/{rust['package']['version']}",
    }
    for package, url in versions.items():
        sys.stdout.write(f"{package}={'false' if is_published(url) else 'true'}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

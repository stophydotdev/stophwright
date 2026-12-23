"""Says, for each package, whether its registry lacks the version that a tag names."""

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
        "python": python["project"]["version"],
        "node": node["version"],
        "rust": rust["package"]["version"],
    }
    tag = sys.argv[1]
    if any(f"v{version}" != tag for version in versions.values()):
        sys.stderr.write(f"The tag is {tag}, but the packages have {versions}\n")
        return 1
    version = tag.removeprefix("v")
    urls = {
        "python": f"https://pypi.org/pypi/{NAME}/{version}/json",
        "node": f"https://registry.npmjs.org/{NAME}/{version}",
        "rust": f"https://crates.io/api/v1/crates/{NAME}/{version}",
    }
    for package, url in urls.items():
        sys.stdout.write(f"{package}={'false' if is_published(url) else 'true'}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

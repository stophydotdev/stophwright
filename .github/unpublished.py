"""Says, for each package, whether its registry lacks a version."""

from __future__ import annotations

import sys
import urllib.error
import urllib.request
from http import HTTPStatus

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
    version = sys.argv[1]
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

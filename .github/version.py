"""Prints the version that all three packages share, and fails if they do not."""

from __future__ import annotations

import json
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).parent.parent


def main() -> int:
    """Read the version of each package from its own manifest."""
    python = tomllib.loads((ROOT / "python/pyproject.toml").read_text(encoding="utf-8"))
    node = json.loads((ROOT / "node/package.json").read_text(encoding="utf-8"))
    rust = tomllib.loads((ROOT / "rust/Cargo.toml").read_text(encoding="utf-8"))
    versions = {
        "python": python["project"]["version"],
        "node": node["version"],
        "rust": rust["package"]["version"],
    }
    if len(set(versions.values())) > 1:
        sys.stderr.write(f"The packages have different versions: {versions}\n")
        return 1
    sys.stdout.write(f"{versions['python']}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

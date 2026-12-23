"""The ``stophwright`` command."""

from __future__ import annotations

import sys

from playwright.__main__ import main as run_playwright

USAGE = """usage: stophwright install             download Chromium, once
       stophwright install chrome      install Google Chrome
       stophwright install-deps        install the system libraries a Linux server lacks"""


INSTALLS = ("install", "install-deps")


def main() -> int:
    """Run the command and return its exit code. Playwright runs every command that is not ours."""
    match sys.argv[1:]:
        case []:
            sys.stderr.write(f"{USAGE}\n")
            return 2
        case [command, *rest] if command in INSTALLS and all(arg.startswith("-") for arg in rest):
            whole = ["--no-shell"] if command == "install" else []
            return _playwright(command, *rest, "chromium", *whole)
        case args:
            return _playwright(*args)


def _playwright(*args: str) -> int:
    """Run Playwright's command as if it had been typed. It exits with a code of its own."""
    sys.argv[1:] = args
    run_playwright()
    return 0


if __name__ == "__main__":
    sys.exit(main())

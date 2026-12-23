from __future__ import annotations

import subprocess
import sys
from typing import TYPE_CHECKING

from stophwright import __main__

if TYPE_CHECKING:
    import pytest


def test_the_command_alone_shows_how_to_use_it(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(sys, "argv", ["stophwright"])
    assert __main__.main() == 2
    assert "stophwright install" in capsys.readouterr().err


def test_the_command_passes_the_rest_to_playwright(monkeypatch: pytest.MonkeyPatch) -> None:
    passed: list[tuple[str, ...]] = []
    monkeypatch.setattr(__main__, "_playwright", lambda *args: passed.append(args) or 0)
    for given in (
        "install",
        "install --force",
        "install chrome",
        "install-deps --dry-run",
        "codegen",
    ):
        monkeypatch.setattr(sys, "argv", ["stophwright", *given.split()])
        assert __main__.main() == 0
    assert [" ".join(args) for args in passed] == [
        "install chromium --no-shell",
        "install --force chromium --no-shell",
        "install chrome",
        "install-deps --dry-run chromium",
        "codegen",
    ]


def test_playwright_knows_that_python_runs_its_commands() -> None:
    command = [sys.executable, "-m", "stophwright", "--help"]
    done = subprocess.run(command, capture_output=True, check=True, text=True)  # noqa: S603 ours
    assert "npx" not in done.stdout.splitlines()[0]

#!/usr/bin/env python3
"""Build the web apps the relay serves into relay/web-dist.

Each app is built from scratch with the workspace's locked dependencies and
replaces relay/web-dist/<app> whole; anything else in relay/web-dist is
removed. relay/Dockerfile copies relay/web-dist into the image.

Usage: scripts/build_web.py
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
from pathlib import Path
from typing import NoReturn

RED, GREEN, YELLOW = "\033[0;31m", "\033[0;32m", "\033[1;33m"
BLUE, CYAN, NC = "\033[0;34m", "\033[0;36m", "\033[0m"


def step(n: str, message: str) -> None:
    print(f"\n{BLUE}[{n}]{NC} {CYAN}{message}{NC}")


def success(message: str) -> None:
    print(f"  {GREEN}✓ {message}{NC}")


def die(message: str) -> NoReturn:
    print(f"  {RED}✗ {message}{NC}")
    sys.exit(1)


SCRIPT_DIR = Path(__file__).resolve().parent
REPO_DIR = SCRIPT_DIR.parent                 # the pnpm workspace root
WEB_DIR = REPO_DIR / "web"
WEB_DIST_DIR = REPO_DIR / "relay" / "web-dist"

# The apps the relay serves: the dashboard and the operator console. Each is
# the workspace package @syncden/<app> in web/<app>.
APPS = ["dashboard", "admin"]

# The pages each app's build must hold: SvelteKit's static adapter writes
# 200.html for every route, and the console's sign-in page is a page of its own.
REQUIRED_PAGES = {
    "dashboard": ["200.html"],
    "admin": ["200.html", "sign-in.html"],
}


def run(cmd: list[str], cwd: Path | None = None) -> None:
    """Run a command, aborting the build if it fails.

    The binary is resolved through PATH (and PATHEXT on Windows) first:
    Windows' CreateProcess finds only `.exe` files by bare name, and pnpm
    installs a `pnpm.cmd` shim there.
    """
    binary = shutil.which(cmd[0])
    if binary is None:
        die(f"{cmd[0]} not found on PATH")
    try:
        subprocess.run([binary, *cmd[1:]], cwd=cwd, check=True)
    except subprocess.CalledProcessError as e:
        die(f"command failed ({e.returncode}): {' '.join(cmd)}")


def require(binary: str, hint: str) -> None:
    if not shutil.which(binary):
        die(f"{binary} not found ({hint})")


def package(app: str) -> str:
    return f"@syncden/{app}"


def install() -> None:
    """Install the apps and the workspace packages they use, nothing else.

    `--filter <pkg>...` selects a package with everything it depends on.
    """
    filters = [arg for app in APPS for arg in ("--filter", f"{package(app)}...")]
    run(["pnpm", "install", "--frozen-lockfile", *filters], cwd=REPO_DIR)


def build(app: str) -> None:
    """Build one app from scratch and put its output in relay/web-dist."""
    app_dir = WEB_DIR / app
    output = app_dir / "build"
    # SvelteKit's generated files and the last build go first, so nothing of
    # an older build can reach the output.
    shutil.rmtree(app_dir / ".svelte-kit", ignore_errors=True)
    shutil.rmtree(output, ignore_errors=True)
    run(["pnpm", "--filter", package(app), "build"], cwd=REPO_DIR)
    for page in REQUIRED_PAGES[app]:
        if not (output / page).is_file():
            die(f"{app}: the build wrote no {page} in {output}")

    target = WEB_DIST_DIR / app
    shutil.rmtree(target, ignore_errors=True)
    shutil.copytree(output, target)
    success(f"{app} → {target.relative_to(REPO_DIR)}")


def prune() -> None:
    """Remove everything in relay/web-dist that is not one of APPS."""
    for entry in WEB_DIST_DIR.iterdir():
        if entry.name in APPS:
            continue
        if entry.is_dir() and not entry.is_symlink():
            shutil.rmtree(entry)
        else:
            entry.unlink()
        success(f"removed {entry.relative_to(REPO_DIR)}")


def main() -> None:
    # Line buffering keeps this script's lines in order with the builds' output
    # when piped; UTF-8 because a Windows pipe's code page has no ✓ or ✗.
    sys.stdout.reconfigure(encoding="utf-8", line_buffering=True)
    argparse.ArgumentParser(
        prog="build_web.py",
        description="Build the web apps the relay serves into relay/web-dist.",
    ).parse_args()

    step("1/3", "Checking the tools")
    require("node", "install Node.js 22.17 or later: https://nodejs.org")
    require("pnpm", "install pnpm 12 or later: https://pnpm.io")
    success("node and pnpm found")

    step("2/3", "Installing the locked dependencies")
    install()
    success("Dependencies installed")

    step("3/3", "Building " + ", ".join(APPS))
    WEB_DIST_DIR.mkdir(parents=True, exist_ok=True)
    prune()
    for app in APPS:
        build(app)

    print(f"\n{GREEN}═══ Web apps built ═══{NC}")
    print(f"  {CYAN}{WEB_DIST_DIR}{NC}")


if __name__ == "__main__":
    main()

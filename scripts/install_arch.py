#!/usr/bin/env python3
"""Build the Linux client and install it to /usr/local/bin, for local testing.

Builds the daemon (syncdend, from desktop/) and the Tauri GUI (from
desktop/tauri-app/), and installs the raw GUI binary with syncdend beside it,
where the GUI looks for it first.

The daemon uses the managed relay unless SYNCDEN_RELAY_URL overrides it. An
override goes into the .desktop launcher's Exec line; it defaults to
RELEASE_RELAY_URL in relay/.env.prod.

Usage: scripts/install_arch.py [--no-build] [--relay-url URL]
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import NoReturn

RED, GREEN, YELLOW = "\033[0;31m", "\033[0;32m", "\033[1;33m"
BLUE, CYAN, NC = "\033[0;34m", "\033[0;36m", "\033[0m"


def step(n: str, message: str) -> None:
    print(f"\n{BLUE}[{n}]{NC} {CYAN}{message}{NC}")


def success(message: str) -> None:
    print(f"  {GREEN}✓ {message}{NC}")


def warn(message: str) -> None:
    print(f"  {YELLOW}⚠ {message}{NC}")


def die(message: str) -> NoReturn:
    print(f"  {RED}✗ {message}{NC}")
    sys.exit(1)


SCRIPT_DIR = Path(__file__).resolve().parent
REPO_DIR = SCRIPT_DIR.parent
DESKTOP_DIR = REPO_DIR / "desktop"          # Cargo workspace root (Cargo.toml + shared target/)
TAURI_DIR = DESKTOP_DIR / "tauri-app"

INSTALL_BIN = Path("/usr/local/bin")
INSTALL_ICON = Path("/usr/share/icons/hicolor/128x128/apps")
INSTALL_DESKTOP = Path("/usr/share/applications")


def run(cmd: list[str], cwd: Path | None = None) -> None:
    """Run a command, aborting the install if it fails."""
    try:
        subprocess.run(cmd, cwd=cwd, check=True)
    except subprocess.CalledProcessError as e:
        die(f"command failed ({e.returncode}): {' '.join(cmd)}")


def run_if_available(cmd: list[str]) -> None:
    """Best-effort refresh step: skip silently when the tool isn't installed."""
    binary = cmd[1] if cmd[0] == "sudo" else cmd[0]
    if shutil.which(binary):
        subprocess.run(cmd, check=False)


def require(binary: str, hint: str) -> None:
    if not shutil.which(binary):
        die(f"{binary} not found ({hint})")


def is_kde() -> bool:
    """True when running under a KDE Plasma session.

    XDG_CURRENT_DESKTOP is a colon-separated list and spells Plasma as either
    `KDE` or `plasma` depending on the version, so match on either token.
    """
    desktop = os.environ.get("XDG_CURRENT_DESKTOP", "").lower()
    return "kde" in desktop or "plasma" in desktop


def resolve_relay_url(override: str) -> str:
    """--relay-url → $SYNCDEN_RELAY_URL → relay/.env.prod."""
    if override:
        return override
    if env_url := os.environ.get("SYNCDEN_RELAY_URL", ""):
        return env_url

    env_file = REPO_DIR / "relay" / ".env.prod"
    if not env_file.is_file():
        return ""
    url = ""
    for line in env_file.read_text().splitlines():
        # The last assignment wins.
        if match := re.match(r"\s*RELEASE_RELAY_URL\s*=\s*(.*)", line):
            url = match.group(1).strip().strip("\"'")
    return url


def install_file(src: Path, dest: Path, mode: str) -> None:
    run(["sudo", "install", "-D", f"-m{mode}", str(src), str(dest)])


def write_desktop_entry(relay_url: str) -> None:
    """Install the launcher, baking the relay URL into Exec when we have one."""
    exec_line = f"env SYNCDEN_RELAY_URL={relay_url} syncden" if relay_url else "syncden"
    entry = (
        "[Desktop Entry]\n"
        "Name=Syncden\n"
        "Comment=End-to-end encrypted file sync\n"
        f"Exec={exec_line}\n"
        "Icon=syncden\n"
        "Type=Application\n"
        "Categories=Utility;Network;\n"
        "StartupNotify=true\n"
    )
    with tempfile.NamedTemporaryFile("w", suffix=".desktop", delete=False) as tmp:
        tmp.write(entry)
        tmp_path = Path(tmp.name)
    try:
        install_file(tmp_path, INSTALL_DESKTOP / "syncden.desktop", "644")
    finally:
        tmp_path.unlink(missing_ok=True)


def refresh_desktop_caches() -> None:
    """Make the freshly installed launcher visible to the app menu.

    Plasma indexes /usr/share/applications itself, so KDE only needs its
    KSycoca cache rebuilt, as the user. Elsewhere the GTK and freedesktop
    cache tools run.
    """
    if is_kde():
        run_if_available(["kbuildsycoca6"])
        return
    run_if_available(["sudo", "gtk-update-icon-cache", "-q", "-t", "-f", "/usr/share/icons/hicolor"])
    run_if_available(["sudo", "update-desktop-database", "-q", str(INSTALL_DESKTOP)])


def main() -> None:
    parser = argparse.ArgumentParser(
        prog="install_arch.py",
        description="Build and install the Syncden Linux client (Tauri GUI + syncdend).",
    )
    parser.add_argument(
        "--no-build",
        "--skip-build",
        dest="build",
        action="store_false",
        help="reuse existing build artifacts",
    )
    parser.add_argument("--relay-url", default="", help="relay URL to bake into the launcher")
    args = parser.parse_args()

    relay_url = resolve_relay_url(args.relay_url)

    if args.build:
        step("1/3", "Building Rust daemon (syncdend) — release")
        require("cargo", "install Rust: https://rustup.rs")
        run(["cargo", "build", "--release",
             "--manifest-path", str(DESKTOP_DIR / "Cargo.toml"), "-p", "syncdend"])
        success("syncdend built")

        step("2/3", "Building Tauri GUI — release (--no-bundle)")
        require("pnpm", "install: https://pnpm.io")
        # Tauri on Linux needs webkit2gtk + related dev libs at build time. On Arch:
        #   sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file \
        #     openssl gtk3 librsvg
        run(["pnpm", "install", "--frozen-lockfile"], cwd=TAURI_DIR)
        run(["pnpm", "tauri", "build", "--no-bundle"], cwd=TAURI_DIR)
        success("Tauri GUI built")
    else:
        step("1/3", "Skipping build (--no-build)")
        warn("Reusing existing build artifacts")

    daemon_bin = DESKTOP_DIR / "target" / "release" / "syncdend"
    gui_bin = DESKTOP_DIR / "target" / "release" / "syncden-tauri"
    if not daemon_bin.is_file():
        die(f"syncdend not found at {daemon_bin} (run without --no-build)")
    if not gui_bin.is_file():
        die(f"GUI binary not found at {gui_bin} (run without --no-build)")

    step("3/3", f"Installing to {INSTALL_BIN}")
    install_file(gui_bin, INSTALL_BIN / "syncden", "755")
    install_file(daemon_bin, INSTALL_BIN / "syncdend", "755")
    success("Installed syncden + syncdend")

    icon_src = TAURI_DIR / "src-tauri" / "icons" / "128x128.png"
    if icon_src.is_file():
        install_file(icon_src, INSTALL_ICON / "syncden.png", "644")
        success("Installed icon")

    if not relay_url:
        warn("No relay URL resolved — .desktop launches OFFLINE. Re-run with --relay-url URL")
    write_desktop_entry(relay_url)
    success("Installed .desktop launcher")

    refresh_desktop_caches()

    print(f"\n{GREEN}═══ Installed Syncden (Linux / Tauri) ═══{NC}")
    print(f"  GUI:     {CYAN}{INSTALL_BIN / 'syncden'}{NC}")
    print(f"  Daemon:  {CYAN}{INSTALL_BIN / 'syncdend'}{NC}")
    if relay_url:
        print(f"  Relay:   {CYAN}{relay_url}{NC} (baked into .desktop Exec)")
    print(f"  Launch:  {CYAN}from your app menu{NC} "
          "(terminal `syncden` won't have the baked relay env)")
    print(f"  {YELLOW}Note: closing the window does not stop sync. If an older syncdend is")
    print(f"  already running on the socket, the GUI reuses it — stop it to test this build.{NC}")


if __name__ == "__main__":
    main()

# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Prepare Native CI Platform Prerequisites"""

# === Imports === #

# Standard Library Imports
import argparse
import json
import os
import platform
import shutil
import subprocess
import sys
import time
from collections.abc import Callable, Sequence
from pathlib import Path

# Third Party Imports

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# Debian Build and Installer Prerequisites
GUI_PACKAGES = (
    "git",
    "xz-utils",
    "unzip",
    "build-essential",
    "pkg-config",
    "libssl-dev",
    "patchelf",
    "rpm",
    "file",
    "libxkbcommon-dev",
    "libxkbcommon-x11-dev",
    "libwayland-dev",
    "libvulkan-dev",
    "libx11-xcb-dev",
    "libxcb1-dev",
    "libfontconfig-dev",
    "libfreetype-dev",
    "linux-libc-dev",
    "libclang-dev",
)
GUI_RUNTIME_PACKAGES = (
    "libxkbcommon-x11-0",
    "libwayland-client0",
    "libvulkan1",
    "libfontconfig1",
    "libssl3",
)
# The Virtual Display, Software Renderer and Tools That Take the Screenshots
GUI_CAPTURE_PACKAGES = (*GUI_RUNTIME_PACKAGES, "xvfb", "xdotool", "imagemagick", "mesa-vulkan-drivers")
APT_ACQUIRE_RETRIES = 3
APT_RETRY_DELAYS_S = (5, 15, 30)
APT_FETCH_ATTEMPTS = len(APT_RETRY_DELAYS_S) + 1

# === Types === #

# === Classes === #

# === Public Functions === #


def spawn_flags(flags: int = 0) -> int:
    """Load Shared Process Policy Before the Package Is Installed."""
    import runpy

    source = Path(__file__).resolve().parents[1] / "process/__init__.py"
    module = runpy.run_path(str(source))
    operation: Callable[[int], int] = module["spawn_flags"]
    return operation(flags)


def main(argv: Sequence[str] | None = None) -> int:
    arguments = parse_arguments(argv)
    if arguments.commands:
        shell = ["pwsh", "-NoProfile", "-NonInteractive", "-Command"] if os.name == "nt" else ["bash", "-eo", "pipefail", "-c"]
        for command in json.loads(os.environ.get("SETUP_BOOTSTRAP", "[]")):
            subprocess.run([*shell, command], check=True, stdout=sys.stderr, creationflags=spawn_flags())
        return 0
    if arguments.gui_packages:
        install_gui_packages(GUI_PACKAGES)
    if arguments.gui_runtime:
        install_gui_packages(GUI_RUNTIME_PACKAGES)
    if arguments.gui_capture:
        install_gui_packages(GUI_CAPTURE_PACKAGES)
    _step("bootstrap complete")
    return 0


def parse_arguments(argv: Sequence[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="bootstrap.py",
        description="Prepare explicitly selected native prerequisites.",
    )
    gui = parser.add_mutually_exclusive_group()
    gui.add_argument(
        "--gui-packages",
        action="store_true",
        help="install the Debian GUI development packages (Linux jobs only).",
    )
    gui.add_argument(
        "--gui-runtime",
        action="store_true",
        help="install only Ubuntu GUI runtime libraries for prebuilt artifacts.",
    )
    gui.add_argument(
        "--gui-capture",
        action="store_true",
        help="install the GUI runtime libraries and what takes the screenshots.",
    )
    parser.add_argument("--commands", action="store_true", help="Run the Workflow's Declared Prerequisite Tasks Before Preparation")
    return parser.parse_args(argv)


def install_gui_packages(packages: Sequence[str]) -> None:
    """Install the declared GUI packages when missing.

    A CI host that is missing them and cannot install them is broken, and the
    linker error it would eventually produce says nothing useful, so only a
    host with no dpkg at all -- a developer machine, never the CI image --
    gets to skip quietly.
    """
    if sys.platform != "linux" or shutil.which("dpkg") is None:
        _step("skipping GUI packages: no dpkg here, so this is not a Debian host")
        return
    if "libssl3" in packages:
        release = platform.freedesktop_os_release()
        if release.get("ID") == "ubuntu" and tuple(map(int, release["VERSION_ID"].split("."))) >= (24, 4):
            packages = tuple(f"{package}t64" if package == "libssl3" else package for package in packages)
    if all(_package_installed(package) for package in packages):
        _step("skipping GUI packages: all prerequisites are installed")
        return

    prefix = []
    if os.geteuid() != 0 and shutil.which("sudo"):
        prefix = ["sudo", "-n"]
    elif os.geteuid() != 0:
        raise SystemExit("GUI prerequisites are missing and apt-get needs root; install the selected packages or run this as root.")
    fetch_packages(packages, prefix, runner=subprocess.run, sleep=time.sleep)


def fetch_packages(
    packages: Sequence[str],
    prefix: Sequence[str] = (),
    *,
    runner: Callable[..., subprocess.CompletedProcess] = subprocess.run,
    sleep: Callable[[float], None] = time.sleep,
) -> None:
    """Retry the Package Fetch with Bounded Backoff and Preserve Mirror Diagnostics."""
    apt = [*prefix, "apt-get", "-o", f"Acquire::Retries={APT_ACQUIRE_RETRIES}"]
    commands = [
        [*apt, "-o", "APT::Update::Error-Mode=any", "update"],
        [*apt, "install", "-y", "--no-install-recommends", *packages],
    ]
    failures = []
    for attempt in range(APT_FETCH_ATTEMPTS):
        for command in commands:
            _step(" ".join(command))
            result = runner(
                command,
                check=False,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                encoding="utf-8",
                errors="replace",
                creationflags=spawn_flags(),
                stdin=subprocess.DEVNULL,
            )
            print(result.stdout, end="", flush=True)
            if result.returncode:
                failures.append(result.stdout.strip())
                break
        else:
            return
        if attempt == APT_FETCH_ATTEMPTS - 1:
            diagnostics = "\n".join(failures)
            raise RuntimeError(
                f"Prepare Native Prerequisites: apt-get package fetch failed after {APT_FETCH_ATTEMPTS} attempts; mirror diagnostics:\n{diagnostics}"
            )
        delay_s = APT_RETRY_DELAYS_S[attempt]
        _step(f"package fetch failed (exit {result.returncode}); retrying update and install in {delay_s}s")
        sleep(delay_s)


def _package_installed(name: str) -> bool:
    return (
        subprocess.run(
            ["dpkg", "-s", name],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=False,
            creationflags=spawn_flags(),
            stdin=sys.stdin,
        ).returncode
        == 0
    )


def _run(command: Sequence[str]) -> None:
    _step(" ".join(command))
    subprocess.run(command, check=True, creationflags=spawn_flags(), stdin=sys.stdin, stdout=sys.stdout, stderr=sys.stderr)


def _step(message: str) -> None:
    print(f"[ci:bootstrap] {message}", flush=True)


# === Entry Point === #

if __name__ == "__main__":
    sys.exit(main())

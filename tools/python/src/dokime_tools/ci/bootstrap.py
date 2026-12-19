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
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile
from collections.abc import Callable, Sequence
from pathlib import Path

# Third Party Imports

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# Debian Build and Installer Prerequisites
GUI_MARKER_PACKAGE = "libwebkit2gtk-4.1-dev"
CREDENTIAL_STORE_PACKAGES = (
    "dbus",
    "gnome-keyring",
    "libglib2.0-bin",
)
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
    GUI_MARKER_PACKAGE,
    "libgtk-3-dev",
    "libxkbcommon-dev",
    "libxkbcommon-x11-dev",
    "libwayland-dev",
    "libvulkan-dev",
    "libx11-xcb-dev",
    "libxcb1-dev",
    "libfontconfig-dev",
    "libfreetype-dev",
    "libayatana-appindicator3-dev",
    "libsoup-3.0-dev",
    "libjavascriptcoregtk-4.1-dev",
    "librsvg2-dev",
    # Native Audio, Video Headers and Binding Tooling for Desktop Dependencies.
    "libasound2-dev",
    "linux-libc-dev",
    "libclang-dev",
    *CREDENTIAL_STORE_PACKAGES,
)
GUI_RUNTIME_PACKAGES = (
    *CREDENTIAL_STORE_PACKAGES,
    "libwebkit2gtk-4.1-0",
    "libgtk-3-0",
    "libayatana-appindicator3-1",
    "libsoup-3.0-0",
    "libjavascriptcoregtk-4.1-0",
    "librsvg2-2",
    "libasound2",
    "libssl3",
)
DESKTOP_PACKAGES = (
    "webkit2gtk-driver",
    "xvfb",
    "xdotool",
    "at-spi2-core",
    "python3-gi",
    "gir1.2-atspi-2.0",
    "desktop-file-utils",
    "xdg-utils",
    "dbus",
    "gnome-keyring",
    "libnss3",
    "libnspr4",
    "libgbm1",
    "libxss1",
    "libx11-xcb1",
    "libxshmfence1",
    "fonts-liberation",
)
# Google's Stable Chrome For Testing Release, Used Only When The Hosted Browser Is Absent.
CHROME_VERSION = "156.0.8078.47"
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
    if arguments.gui_packages or arguments.gui_runtime or arguments.credential_store:
        install_gui_packages(runtime=arguments.gui_runtime, desktop=arguments.desktop, credential_store=arguments.credential_store)
    if arguments.desktop:
        if sys.platform == "win32":
            prepare_windows_desktop(Path.cwd())
        elif sys.platform != "linux":
            raise ValueError("Prepare Native Prerequisites: native desktop validation requires Windows or Linux")
        else:
            prepare_linux_browser(Path.cwd())
        if sys.platform == "linux" and not os.environ.get("DISPLAY"):
            github_environment = os.environ.get("GITHUB_ENV")
            if not github_environment:
                raise ValueError("Prepare Native Prerequisites: the desktop job needs DISPLAY or GitHub's environment file")
            subprocess.Popen(
                ["Xvfb", ":99", "-screen", "0", "1920x1080x24"],
                creationflags=spawn_flags(),
                stdin=sys.stdin,
                stdout=sys.stdout,
                stderr=sys.stderr,
            )
            destination = Path(github_environment)
            previous = destination.read_text(encoding="utf-8") if destination.exists() else ""
            destination.write_text(previous + "DISPLAY=:99\n", encoding="utf-8", newline="\n")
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
        "--credential-store",
        action="store_true",
        help="install only the session bus and keyring an isolated credential store needs.",
    )
    parser.add_argument("--desktop", action="store_true")
    parser.add_argument("--commands", action="store_true", help="Run the Workflow's Declared Prerequisite Tasks Before Preparation")
    return parser.parse_args(argv)


def install_gui_packages(*, runtime: bool = False, desktop: bool = False, credential_store: bool = False) -> None:
    """Install the declared GUI runtime or development packages when missing.

    A CI host that is missing them and cannot install them is broken, and the
    linker error it would eventually produce says nothing useful, so only a
    host with no dpkg at all -- a developer machine, never the CI image --
    gets to skip quietly.
    """
    if sys.platform != "linux" or shutil.which("dpkg") is None:
        _step("skipping GUI packages: no dpkg here, so this is not a Debian host")
        return
    selected = CREDENTIAL_STORE_PACKAGES if credential_store else GUI_RUNTIME_PACKAGES if runtime else GUI_PACKAGES
    if runtime:
        release = platform.freedesktop_os_release()
        if release.get("ID") == "ubuntu" and tuple(map(int, release["VERSION_ID"].split("."))) >= (24, 4):
            renamed = {"libgtk-3-0", "libasound2", "libssl3"}
            selected = tuple(f"{package}t64" if package in renamed else package for package in selected)
    packages = (*selected, *(DESKTOP_PACKAGES if desktop else ()))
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


def prepare_linux_browser(root: Path) -> Path:
    """Reuse an Installed Browser or Install the Pinned Chrome for Testing Build."""
    selected = os.environ.get("DOKIME_E2E_CHROME")
    browser = shutil.which(selected or "google-chrome")
    if selected and browser is None:
        raise ValueError(f"Prepare Native Prerequisites: the selected report browser is unavailable: {selected}")
    if browser is None:
        if platform.machine().lower() not in {"x86_64", "amd64"}:
            raise ValueError("Prepare Native Prerequisites: the declared Linux desktop browser requires x86_64")
        destination = root / "target/tooling/desktop"
        executable = destination / "chrome-linux64/chrome"
        if not executable.is_file() or _driver_version(executable) != CHROME_VERSION:
            url = f"https://storage.googleapis.com/chrome-for-testing-public/{CHROME_VERSION}/linux64/chrome-linux64.zip"
            temporary_directory = tempfile.TemporaryDirectory(prefix="dokime-chrome-")
            temporary = temporary_directory.name
            try:
                archive = Path(temporary) / "chrome.zip"
                urllib.request.urlretrieve(url, archive)
                destination.mkdir(parents=True, exist_ok=True)
                downloaded = zipfile.ZipFile(archive)
                try:
                    for member in downloaded.infolist():
                        path = (destination / member.filename).resolve()
                        if not path.is_relative_to(destination.resolve()):
                            raise ValueError("Prepare Native Prerequisites: the browser archive contains an escaping path")
                        downloaded.extract(member, destination)
                        if not member.is_dir():
                            path.chmod((member.external_attr >> 16) & 0o777 or 0o644)
                finally:
                    downloaded.close()
            finally:
                temporary_directory.cleanup()
        browser = str(executable.resolve())
    version = _driver_version(Path(browser))
    if not version:
        raise ValueError(f"Prepare Native Prerequisites: the report browser did not report its version: {browser}")
    os.environ["DOKIME_E2E_CHROME"] = browser
    if github_environment := os.environ.get("GITHUB_ENV"):
        destination = Path(github_environment)
        previous = destination.read_text(encoding="utf-8") if destination.exists() else ""
        destination.write_text(previous + f"DOKIME_E2E_CHROME={browser}\n", encoding="utf-8", newline="\n")
    _step(f"Report browser uses {browser} ({version})")
    return Path(browser)


def prepare_windows_desktop(root: Path) -> Path:
    """Resolve WebView2 and Install Its Exact Microsoft WebDriver."""
    version = _webview_version()
    if version is None:
        temporary_directory = tempfile.TemporaryDirectory(prefix="dokime-webview-")
        temporary = temporary_directory.name
        try:
            installer = Path(temporary) / "MicrosoftEdgeWebview2Setup.exe"
            urllib.request.urlretrieve("https://go.microsoft.com/fwlink/p/?LinkId=2124703", installer)
            _run([str(installer), "/silent", "/install"])
        finally:
            temporary_directory.cleanup()
        version = _webview_version()
    if version is None or len(version.split(".")) != 4 or not all(part.isdigit() for part in version.split(".")):
        raise ValueError("Prepare Native Prerequisites: WebView2 did not report a valid installed runtime version")
    destination = root / "target/tooling/desktop"
    driver = destination / "msedgedriver.exe"
    if not driver.is_file() or _driver_version(driver) != version:
        temporary_directory = tempfile.TemporaryDirectory(prefix="dokime-edgedriver-")
        temporary = temporary_directory.name
        try:
            archive = Path(temporary) / "edgedriver.zip"
            urllib.request.urlretrieve(f"https://msedgedriver.microsoft.com/{version}/edgedriver_win64.zip", archive)
            downloaded = zipfile.ZipFile(archive)
            try:
                executable = downloaded.read("msedgedriver.exe")
            finally:
                downloaded.close()
            destination.mkdir(parents=True, exist_ok=True)
            staged = destination / "msedgedriver.exe.new"
            staged.write_bytes(executable)
            actual = _driver_version(staged)
            if actual != version:
                staged.unlink()
                raise ValueError(f"Prepare Native Prerequisites: Microsoft WebDriver {actual!r} differs from WebView2 {version}")
            staged.replace(driver)
        finally:
            temporary_directory.cleanup()
    _step(f"WebView2 and Microsoft WebDriver use {version}")
    github_path = os.environ.get("GITHUB_PATH")
    if github_path:
        destination = Path(github_path)
        previous = destination.read_text(encoding="utf-8") if destination.exists() else ""
        destination.write_text(previous + str(destination) + "\n", encoding="utf-8", newline="\n")
    return driver


# === Private Functions === #


def _webview_version() -> str | None:
    if sys.platform != "win32":
        return None

    import winreg

    key = r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    for hive in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        for view in (winreg.KEY_WOW64_32KEY, winreg.KEY_WOW64_64KEY):
            try:
                installed = winreg.OpenKey(hive, key, 0, winreg.KEY_READ | view)
                try:
                    version = str(winreg.QueryValueEx(installed, "pv")[0])
                    if version != "0.0.0.0":
                        return version
                finally:
                    winreg.CloseKey(installed)
            except FileNotFoundError:
                continue
    return None


def _driver_version(driver: Path) -> str:
    output = subprocess.check_output(
        [str(driver), "--version"],
        text=True,
        encoding="utf-8",
        creationflags=spawn_flags(),
        stdin=sys.stdin,
        stderr=sys.stderr,
    )
    version = re.search(r"\b\d+\.\d+\.\d+\.\d+\b", output)
    return version.group() if version else ""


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

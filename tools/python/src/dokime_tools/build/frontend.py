# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"Prepare Frontend and Report Assets"

# === Imports === #

# Standard Library Imports
import argparse
import base64
import gzip
import os
import subprocess
import sys
import tempfile
from pathlib import Path

# Third Party Imports
# Local Imports
from dokime_tools.package.staging import clear_output, sync_output

from ..process import spawn_flags
from . import configuration, organization, paths

# Type Checking Imports

# === Public Exports === #

# === Constants === #


WEB_ROOT = configuration.ROOT / "crates/dokime-gui"


# === Types === #

# === Classes === #

# === Public Functions === #


def build(profile: str, args: list[str] | None = None) -> Path:
    """Build the Live Frontend Once and Mirror It Where the Desktop Shell Serves It From."""
    organization.generate()
    output = paths.output(configuration.ROOT, "build", profile) / "web"
    clear_output(output)
    subprocess.run(
        ["node", str(WEB_ROOT / "node_modules/vite/bin/vite.js"), "build", *(args or []), "--outDir", str(output)],
        cwd=WEB_ROOT,
        check=True,
        creationflags=spawn_flags(),
        stdin=sys.stdin,
        stdout=sys.stdout,
        stderr=sys.stderr,
    )
    sync_output(output, WEB_ROOT / "dist")
    return output


def build_report(args: list[str]) -> Path:
    """Generate the Desktop's Standalone Report Renderer."""
    root = configuration.ROOT
    output = root / "target/generated/report"
    output.mkdir(parents=True, exist_ok=True)
    source = root / "crates/dokime-report"
    target = "wasm32-unknown-unknown"
    wasm = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")) / target / "saved-report/dokime_report.wasm"
    with tempfile.TemporaryDirectory(dir=root / "target") as temporary:
        work = Path(temporary)
        module = work / "report_bg.wasm"
        for command in (
            ["cargo", "build", "--locked", "-p", "dokime-report", "--target", target, "--profile", "saved-report", *args],
            ["wasm-bindgen", str(wasm), "--target", "no-modules", "--no-typescript", "--out-name", "report", "--out-dir", temporary],
            ["wasm-opt", "-Oz", "--enable-bulk-memory", "--enable-nontrapping-float-to-int", str(module), "-o", str(module)],
        ):
            # The web-sys feature list exceeds the Windows command line limit in sccache.
            env = dict(os.environ, RUSTC_WRAPPER="") if sys.platform == "win32" else None
            subprocess.run(command, cwd=root, check=True, creationflags=spawn_flags(), env=env)
        data = base64.b64encode(gzip.compress(module.read_bytes(), mtime=0)).decode()
        html = (source / "template.html").read_text(encoding="utf-8")
        html = html.replace("@CSS@", organization.stylesheet() + (source / "report.css").read_text(encoding="utf-8"))
        html = html.replace("@JS@", (work / "report.js").read_text(encoding="utf-8"))
        page = work / "report.html"
        page.write_text(html.replace("@WASM@", data), encoding="utf-8", newline="\n")
        page.replace(output / page.name)
    return output


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["live", "report"])
    parser.add_argument("--profile", choices=["dev", "release"], default="dev")
    args, extra = parser.parse_known_args()
    if args.command == "report":
        build_report(extra)
    else:
        build(args.profile, extra)


# === Private Functions === #


# === Entry Point === #

if __name__ == "__main__":
    main()

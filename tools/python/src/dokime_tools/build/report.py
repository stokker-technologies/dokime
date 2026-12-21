# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"Build the Offline HTML Report"

# === Imports === #

# Standard Library Imports
import base64
import gzip
import os
import subprocess
import sys
import tempfile
from pathlib import Path

# Third Party Imports
# Local Imports
from ..process import spawn_flags
from . import configuration, organization

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #

# === Public Functions === #


def generate() -> Path:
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
            ["cargo", "build", "--locked", "-p", "dokime-report", "--target", target, "--profile", "saved-report"],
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


if __name__ == "__main__":
    generate()

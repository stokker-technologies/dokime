# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Rust Build Task"""

# === Imports === #

# Standard Library Imports
import subprocess
import sys

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.build import cargo, configuration, outputs, paths
from dokime_tools.package import programs
from dokime_tools.package.staging import clear_output, stage_file

from ...process import spawn_flags

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #

# === Public Functions === #


def build(profile: str) -> list[str]:
    """Build Shipping Native Host and Command-Line Bytes."""
    plugins = [plugin["package"] for plugin in policy.config(configuration.ROOT).get("release", {}).get("plugins", [])]
    executables = ("dokime", "dokime-host", "dokime-desktop", *plugins)
    output = paths.output(configuration.ROOT, "build", profile)
    messages = output / "product/compiler.json"
    messages.parent.mkdir(parents=True, exist_ok=True)
    arguments = ["--locked", "--workspace", "--profile", profile]
    command = ["cargo", "build", *arguments, "--message-format=json-render-diagnostics"]
    pending = messages.with_name("compiler.pending.json")
    written = pending.open("w", encoding="utf-8")
    try:
        subprocess.run(
            command,
            cwd=configuration.ROOT,
            stdout=written,
            check=True,
            creationflags=spawn_flags(),
            stdin=sys.stdin,
            stderr=sys.stderr,
        )
    finally:
        written.close()
    pending.replace(messages)
    binaries = output / "bin"
    clear_output(binaries)
    staged = []
    for name, path in outputs.executables(messages, executables).items():
        # Signing, the installer and existing firewall rules use a stable executable path.
        destination = binaries / (f"dokime-gui{path.suffix}" if name == "dokime-desktop" else path.name)
        stage_file(path, destination)
        staged.append(destination)

    staged.extend(programs.bundle(configuration.ROOT, output, plugin) for plugin in plugins)
    cargo.record_target(configuration.ROOT, messages, profile)
    return configuration.relative([*staged, messages, output / "product/target.txt"])


# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    raise SystemExit(configuration.invoke(build))

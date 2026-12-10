# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Stage the Library C# SDK Cargo Resolved for the Product Build: Its Pin or a Local Patch."""

# === Imports === #

# Standard Library Imports
import argparse
import json
import shutil
import subprocess
import tarfile
import urllib.request
from pathlib import Path

# Third Party Imports
# Local Imports
# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("dotnet")
parser.add_argument("--configuration", choices=("Debug", "Release"), default="Release")
parser.add_argument("--refresh-lock", action="store_true")
arguments = parser.parse_args()

root = Path(__file__).resolve().parents[1]
metadata = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=root.parents[1],
        text=True,
    )
)
library = next(
    package for package in metadata["packages"] if package["name"] == "harmos"
)
# The Crate Lives at crates/harmos; a Pinned Source Names Its Commit, a Local Patch Reports Its Checkout Head.
source = Path(library["manifest_path"]).parents[2]
revision = (library["source"] or "").partition("#")[2]
if (library["source"] or "").startswith("registry+"):
    # A Published Crate Carries No C# Sources; Stage the Release Tag It Was Cut From.
    revision = f"v{library['version']}"
    checkout = (root / "../../target/cs/harmos-source").resolve()
    source = checkout / f"harmos-{library['version']}"
    if not source.is_dir():
        checkout.mkdir(parents=True, exist_ok=True)
        archive = checkout / f"{revision}.tar.gz"
        urllib.request.urlretrieve(
            f"https://github.com/stokker-technologies/harmos/archive/refs/tags/{revision}.tar.gz",
            archive,
        )
        with tarfile.open(archive, "r:gz") as bundle:
            bundle.extractall(checkout, filter="data")
revision = (
    revision
    or subprocess.check_output(
        ["git", "-C", str(source), "rev-parse", "HEAD"], text=True
    ).strip()
)
version = f"0.1.0-dev.{revision[:12]}"
feed = root / "../../target/cs/feed"
feed.mkdir(parents=True, exist_ok=True)
output = (root / "../../target/cs/h").resolve()
output.mkdir(parents=True, exist_ok=True)
for relative in (
    "sdk/csharp/src/Harmos",
    "sdk/csharp/tests/Harmos.Conformance",
    "sdk/tests/fixtures/conformance/proto",
):
    destination = (output / relative).resolve()
    if not destination.is_relative_to(output):
        raise ValueError("Stage Integration Library: Keep Sources Under the SDK Output")
    if destination.exists():
        shutil.rmtree(destination)
    shutil.copytree(source / relative, destination)
shutil.copyfile(
    source / "sdk/csharp/Directory.Build.props",
    output / "sdk/csharp/Directory.Build.props",
)

shutil.copyfile(root / "tools/Harmos.csproj", output / "Harmos.csproj")
# The Package Identity Derives From the Revision; Solution Projects Reference This Staged Project.
properties: list[str] = [
    f"<Version>{version}</Version>",
    f"<SourceRevisionId>{revision}</SourceRevisionId>",
    f"<RepositoryCommit>{revision}</RepositoryCommit>",
    "<UseArtifactsOutput>true</UseArtifactsOutput>",
    "<ArtifactsPath>$(MSBuildThisFileDirectory)../harmos</ArtifactsPath>",
]
(output / "Directory.Build.props").write_bytes(
    "".join(
        ["<Project>", "<PropertyGroup>", *properties, "</PropertyGroup>", "</Project>"]
    ).encode("utf-8")
)
subprocess.run(
    [
        arguments.dotnet,
        "pack",
        "-p:RestoreLockedMode=" + ("false" if arguments.refresh_lock else "true"),
        str(output / "Harmos.csproj"),
        "--configuration",
        arguments.configuration,
        "--output",
        str(feed.resolve()),
    ],
    check=True,
)

# Explicit Lock Refresh Retires Only This SDK's Owned Library Package Caches.
if arguments.refresh_lock:
    for relative in ("packages/harmos", "generation/packages/harmos"):
        cache = (output.parent / relative).resolve()
        if not cache.is_relative_to(output.parent):
            raise ValueError(
                "Refresh Library Feed: Cache Must Remain Under the SDK Output"
            )
        shutil.rmtree(cache, ignore_errors=True)

# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Own Release Context Operations."""

# === Imports === #

# Standard Library Imports
import json
import os
import platform
import re
import urllib.parse
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import policy
from ..test import archive

# Type Checking Imports

# === Public Exports === #

# === Constants === #

STABLE = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
SUMS = "SHA256SUMS"
SIGNATURE = "SHA256SUMS.minisig"
FEED = "latest.json"
STATE = "published.json"
ASSETS = "target/release-assets"
SHARED = "any"
RELEASE_WORKFLOW = "release.yml"

# === Types === #

# === Classes === #

# === Public Functions === #


def continuous_integration() -> bool:
    """Whether a CI Runner Executes This Process."""
    return any(os.environ.get(name, "").lower() in {"1", "true"} for name in ("CI", "GITHUB_ACTIONS", "GITLAB_CI"))


def release_tag(directory: Path) -> str:
    """The Stable Tag of the Prepared Version: `v` Plus `[version] value`."""
    value = policy.policy(directory, "version").get("value")
    if not isinstance(value, str) or re.fullmatch(STABLE, value) is None:
        raise policy.ToolError("Configure Release: version.value must declare a stable MAJOR.MINOR.PATCH version")
    return "v" + value


def targets(settings: dict, channel: str) -> list[str]:
    """The Declared Targets of a Channel; the Nightly May Preview Targets No Release Ships Yet."""
    return [*settings.get("targets", []), *(settings.get("nightly_targets", []) if channel == "nightly" else [])]


def native_target(settings: dict) -> str:
    system = {"Linux": "linux", "Windows": "windows", "Darwin": "macos"}.get(platform.system())
    architecture = {"amd64": "x86_64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    selected = f"{system}-{architecture}"
    if selected not in settings.get("targets", []):
        raise policy.ToolError(f"Configure Release: native target {selected} is not one of release.targets")
    return selected


def native() -> str:
    system = {"Linux": "linux", "Windows": "windows", "Darwin": "macos"}.get(platform.system(), "")
    architecture = {"amd64": "x86_64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return f"{system}-{architecture}"


def package(settings: dict) -> str:
    """The GitLab Generic Package That Carries the Release Downloads."""
    return settings.get("package", settings["product"])


def quote(value: str) -> str:
    """A Single Path Segment of a Provider Endpoint."""
    return urllib.parse.quote(value, safe="")


def refuse_overrides(directory: Path) -> None:
    """Published Bytes Never Come From Unpublished Local Dependency Checkouts."""
    if not (directory / "Cargo.toml").is_file():
        return
    metadata = json.loads(policy.execute(directory, ["cargo", "metadata", "--locked", "--format-version", "1"], capture=True))
    outside = []
    for outside_package in metadata["packages"]:
        if outside_package["source"] is not None:
            continue
        if Path(outside_package["manifest_path"]).resolve().is_relative_to(directory.resolve()):
            continue
        outside.append(outside_package["name"])

    if outside:
        raise policy.ToolError(f"Configure Release: unpublished local dependency override: {', '.join(sorted(outside))}")


def revision(directory: Path) -> str:
    sha = archive.revision(directory)
    if not sha:
        raise policy.ToolError("Configure Release: release operations require a committed HEAD")
    return sha


def root(directory: Path) -> Path:
    return policy.inside(directory, ASSETS)


# === Private Functions === #

# === Entry Point === #

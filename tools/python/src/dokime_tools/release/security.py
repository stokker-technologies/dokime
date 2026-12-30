# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***
"""Audit a Release's Dependencies and Say Which Vulnerabilities It Fixes and Which Stay Open."""

# === Imports === #

# Standard Library Imports
import json
import subprocess
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import policy, temporary
from ..package.changelog import notes
from ..process import spawn_flags
from . import sbom

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def audit(directory: Path, lock: Path | None = None) -> dict:
    """The Known Vulnerabilities of One Lock File, as cargo-audit Reports Them Today."""
    command = ["cargo", "audit", "--json", "--file", str(lock or directory / "Cargo.lock")]
    result = subprocess.run(
        command, check=False, cwd=directory, capture_output=True, text=True, encoding="utf-8", timeout=600, creationflags=spawn_flags()
    )
    # cargo-audit Exits Nonzero for Every Finding, so Only a Missing Report Is a Failure.
    if not result.stdout.startswith("{"):
        raise policy.ToolError(f"Audit Release: cargo audit failed with exit {result.returncode}: {result.stderr.strip()}")
    return json.loads(result.stdout)


def unaccepted(directory: Path, report: dict) -> list[str]:
    """The Vulnerabilities That Stop a Release, Because No Current Exception Accepts Them."""
    document = sbom.exceptions(directory)
    return [
        f"{name} {version}: {identifier}"
        for identifier, name, version, _ in _findings(report)
        if not sbom.accepted(document, "advisory", name, version, identifier)
    ]


def changelog(directory: Path, tag: str, report: dict, *, tagged: bool | None = None) -> str:
    """This Release's Changes, Opening With the Vulnerabilities It Fixes and Those Still Open in the Product."""
    previous = policy.execute(directory, ["git", "describe", "--tags", "--abbrev=0", "--match", "v[0-9]*", "HEAD^"], capture=True).strip()
    scratch = temporary.Directory()
    try:
        lock = scratch.path / "Cargo.lock"
        lock.write_text(policy.execute(directory, ["git", "show", f"{previous}:Cargo.lock"], capture=True), encoding="utf-8")
        before = _findings(audit(directory, lock))
    finally:
        scratch.close()
    now = _findings(report)
    document = sbom.exceptions(directory)
    open_ = {identifier for identifier, *_ in now}
    lines = {}
    for identifier, name, _, title in before:
        if identifier not in open_:
            lines[identifier] = f"- Update {name}: {title} ({_link(identifier)})"
    for identifier, name, version, title in now:
        entry = sbom.accepted(document, "advisory", name, version, identifier)
        if entry is None or entry.get("affects_product", True):
            lines[identifier] = f"- Still open in {name} {version}: {title} ({_link(identifier)})"
    # The Version Heading Belongs to the Cumulative Changelog; the Release Text Has Its Own.
    _, _, changes = notes(directory, tag, tagged=tagged).partition("\n")
    return "### Security\n\n" + "\n".join(lines.values() or ["None to report."]) + "\n\n" + changes.strip() + "\n"


# === Private Functions === #


def _findings(report: dict) -> list[tuple[str, str, str, str]]:
    return [
        (item["advisory"]["id"], item["package"]["name"], item["package"]["version"], item["advisory"]["title"])
        for item in report["vulnerabilities"]["list"]
    ]


def _link(identifier: str) -> str:
    return f"[{identifier}](https://rustsec.org/advisories/{identifier})"


# === Entry Point === #

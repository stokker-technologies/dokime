# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Verify Stage Tests."""

# === Imports === #

# Standard Library Imports
import json
import os
import tempfile
import unittest
import zipfile
from pathlib import Path
from typing import Any
from unittest import mock

# Third Party Imports
# Local Imports
import dokime_tools.package.definition
import dokime_tools.package.verification
from dokime_tools import policy
from dokime_tools.ci.matrices import SDK_LANGUAGES
from dokime_tools.release import (
    context,
    layout,
    notices,
    registry,
    rehearse,
    sbom,
    security,
    signing,
    staging,
    version,
)

from .environment import isolate_environment
from .release_downloads_fixtures import SETTINGS

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class StageTests(unittest.TestCase):
    def test_rehearsal_dry_runs_every_registry_with_unsigned_packages(self) -> None:
        settings = {"targets": ["windows-x86_64"]}
        for hosted, channel in ((True, "stable"), (True, "nightly"), (False, "stable")):
            with (
                self.subTest(hosted=hosted, channel=channel),
                mock.patch.object(context, "continuous_integration", return_value=hosted),
                mock.patch.object(context, "native_target", return_value="windows-x86_64"),
                mock.patch.object(context, "refuse_overrides"),
                mock.patch.object(policy, "execute", return_value=""),
                mock.patch.object(rehearse, "stage") as stage,
                mock.patch.object(signing, "rehearse") as signature,
                mock.patch.object(registry.crates, "rehearse") as crates,
                mock.patch.object(registry.python, "publish") as python_registry,
            ):
                rehearse.rehearse(Path.cwd(), settings, target="all", channel=channel)
                self.assertEqual(stage.call_args.kwargs["channel"], channel)
                signature.assert_called_once_with(Path.cwd(), settings)
                crates.assert_called_once_with(Path.cwd(), skip_published=False, channel=channel)
                python_registry.assert_called_once_with(Path.cwd(), settings, dry_run=True)

    def test_only_the_nightly_covers_preview_targets(self) -> None:
        settings = {"targets": ["linux-x86_64"], "nightly_targets": ["macos-aarch64"]}
        self.assertEqual(context.targets(settings, "stable"), ["linux-x86_64"])
        self.assertEqual(context.targets(settings, "nightly"), ["linux-x86_64", "macos-aarch64"])

    def test_local_rehearsal_prepares_native_packages_without_credentials(self) -> None:
        commands: list[list[str]] = []
        settings = {"targets": ["windows-x86_64", "linux-x86_64"]}

        def execute(directory: Path, arguments: list[str]) -> str:
            self.assertNotIn("GH_TOKEN", os.environ)
            self.assertEqual(os.environ["RELEASE_PROFILE"], "dev")
            commands.append(arguments)
            return ""

        def verify_packages(*args: Any, **kwargs: Any) -> None:
            self.assertEqual(
                commands,
                [
                    ["mise", "run", "build", "--", "--language", "python", "--profile", "dev"],
                    ["mise", "run", "build", "--", "--profile", "dev"],
                    ["mise", "run", "package", "--", "--profile", "dev", "--target", "windows-x86_64"],
                ],
            )
            self.assertNotIn("GH_TOKEN", os.environ)

        with (
            mock.patch.dict(os.environ, {"GH_TOKEN": "rehearsal-secret"}),
            mock.patch.object(context, "continuous_integration", return_value=False),
            mock.patch.object(context, "native_target", return_value="windows-x86_64"),
            mock.patch.object(context, "refuse_overrides"),
            mock.patch.object(policy, "execute", side_effect=execute),
            mock.patch.object(rehearse, "stage", side_effect=verify_packages) as verify,
            mock.patch.object(signing, "rehearse"),
            mock.patch.object(registry.crates, "rehearse"),
            mock.patch.object(registry.python, "publish"),
        ):
            rehearse.rehearse(Path.cwd(), settings, profile="dev")
            verify.assert_called_once()
            self.assertEqual(verify.call_args.kwargs["targets"], ["windows-x86_64"])
            self.assertEqual(os.environ["GH_TOKEN"], "rehearsal-secret")

    def test_stage_requires_packaged_notices(self) -> None:
        for missing_archive in (True, False):
            directory_directory = tempfile.TemporaryDirectory()
            directory = directory_directory.name
            try:
                root = Path(directory)
                package = root / "target/package/release/windows-x86_64/rust/dokime-distribution-0.1.3-x86_64-pc-windows-msvc.zip"
                if not missing_archive:
                    package.parent.mkdir(parents=True)
                    bundle = zipfile.ZipFile(package, "w")
                    try:
                        bundle.writestr("NOTICE", b"fixture")
                    finally:
                        bundle.close()
                with (
                    mock.patch.object(layout, "triple", return_value="x86_64-pc-windows-msvc"),
                    self.assertRaises(policy.ToolError) as failure,
                ):
                    staging.stage(root, SETTINGS, "v0.1.3", ["windows-x86_64"], profile="release", release_notes="notes")
                self.assertIn(str(package), str(failure.exception))
                if not missing_archive:
                    self.assertIn("THIRD-PARTY-NOTICES", str(failure.exception))
            finally:
                directory_directory.cleanup()

    def test_packaged_notices_must_match_between_platforms(self) -> None:
        for matching in (True, False):
            directory_directory = tempfile.TemporaryDirectory()
            directory = directory_directory.name
            try:
                sources = [Path(directory) / name for name in ("windows.zip", "linux.zip")]
                for index, source in enumerate(sources):
                    bundle = zipfile.ZipFile(source, "w")
                    try:
                        bundle.writestr("NOTICE", b"fixture")
                        bundle.writestr("THIRD-PARTY-NOTICES", b"licenses" if matching or index == 0 else b"different")
                    finally:
                        bundle.close()
                if matching:
                    self.assertEqual(notices.packaged(sources), {"NOTICE": b"fixture", "THIRD-PARTY-NOTICES": b"licenses"})
                else:
                    with self.assertRaises(policy.ToolError) as failure:
                        notices.packaged(sources)
                    for source in sources:
                        self.assertIn(str(source), str(failure.exception))
            finally:
                directory_directory.cleanup()

    def test_stage_publishes_the_feed_and_the_compliance_archive(self) -> None:
        for channel, binary in (("stable", "dokime"), ("nightly", "dokime.exe")):
            directory_directory = tempfile.TemporaryDirectory()
            directory = directory_directory.name
            try:
                root = Path(directory)
                feed = {
                    "version": "0.1.3",
                    "platforms": {"windows-x86_64-setup": {"url": "https://example.test/setup.exe", "signature": "signed"}},
                }
                package = root / "target/package/release/windows-x86_64/rust/dokime-distribution-0.1.3-x86_64-pc-windows-msvc.zip"
                package.parent.mkdir(parents=True)
                bundle = zipfile.ZipFile(package, "w")
                try:
                    for name in ("NOTICE", "THIRD-PARTY-NOTICES"):
                        bundle.writestr(name, b"fixture\n")
                finally:
                    bundle.close()

                def artifact(_: object, source: Path, output: Path, inventories: list[dict]) -> Path:
                    destination = output / (source.name + ".cdx.json")
                    destination.write_text('{"components": []}')
                    return destination

                protocol_sources = set()
                for protocol_sources_owner in ("dokime", "harmos"):
                    for protocol_sources_audience in ("model", "host", "plugin"):
                        protocol_sources.add(f"{protocol_sources_owner}/{protocol_sources_audience}/v1/service.proto")

                def export(_: Path, command: list[str], protocol_sources: set[str] = protocol_sources, *, capture: bool = False) -> str:
                    self.assertTrue(Path(command[0]).is_file())
                    if command[1:] == ["plugin", "schema"]:
                        self.assertTrue(capture)
                        return "{}\n"
                    exported = Path(command[-1])
                    for name in protocol_sources:
                        path = exported / name
                        path.parent.mkdir(parents=True)
                        path.write_text('syntax = "proto3";')

                    for name in ("README.md", "buf.yaml", "licenses/Apache-2.0.txt", "licenses/Protobuf.txt"):
                        path = exported / name
                        path.parent.mkdir(parents=True, exist_ok=True)
                        path.write_text("exported support file")
                    return ""

                for name in ("LICENSE", ".github/SECURITY.md", "tools/config/compliance.md"):
                    (root / name).parent.mkdir(parents=True, exist_ok=True)
                    (root / name).write_text("fixture")
                (root / sbom.EXCEPTIONS).write_text("")
                source = root / "input/latest.json"
                source.parent.mkdir()
                source.write_text(json.dumps(feed))
                installer = root / "input/dokime-0.1.3-x86_64-pc-windows-msvc-setup.exe"
                installer.write_bytes(b"installer")
                declared = [
                    {"name": "latest.json", "path": "input/latest.json", "target": "windows-x86_64"},
                    {"name": installer.name, "path": "input/" + installer.name, "target": "windows-x86_64"},
                ]
                settings = {**SETTINGS, "targets": ["windows-x86_64"]}
                config = {"package": {"executables": [{"name": "dokime-cli", "command": "dokime"}]}}
                with (
                    mock.patch.object(sbom, "workspace", return_value=[]),
                    mock.patch.object(sbom, "artifact", side_effect=artifact),
                    mock.patch.object(layout, "triple", return_value="x86_64-pc-windows-msvc"),
                    mock.patch.object(staging, "assets", return_value=declared),
                    mock.patch.object(context, "native", return_value="windows-x86_64"),
                    mock.patch.object(dokime_tools.package.verification, "verify"),
                    mock.patch.object(
                        dokime_tools.package.definition,
                        "definitions",
                        return_value=[{"command": "dokime", "binary": binary, "output": "cli.zip"}],
                    ),
                    mock.patch.object(dokime_tools.package.verification, "binary_bytes", return_value=b"cli"),
                    mock.patch.object(policy, "execute", side_effect=export),
                    mock.patch.object(policy, "config", return_value=config),
                    mock.patch.object(version, "run"),
                    mock.patch.object(security, "audit", return_value={"vulnerabilities": {"list": []}}),
                    mock.patch.object(security, "changelog", return_value="notes\n"),
                    mock.patch.object(context, "release_tag", return_value="v0.1.3"),
                    mock.patch.object(context, "revision", return_value="a" * 40),
                    mock.patch.object(context, "continuous_integration", return_value=False),
                ):
                    staging.stage(root, settings, "v0.1.3", ["windows-x86_64"], profile="release", release_notes="notes\n", channel=channel)
                    if channel == "stable":
                        rehearse.rehearse(root, settings, target="windows-x86_64", profile="release", stage_only=True)
                staged = root / context.ASSETS
                document = json.loads((staged / context.SHARED / context.FEED).read_text())
                self.assertEqual(document["platforms"], feed["platforms"])
                self.assertEqual(document["page"], "https://github.com/example/dokime/releases/tag/v0.1.3")
                self.assertNotIn("<table>", document["notes"])
                text = staging.text(root, settings, "v0.1.3", layout.uploads(root))
                self.assertLess(text.index("## Downloads"), text.index("<table>"))
                self.assertLess(text.index("</table>"), text.index("## Changelog"))
                archive = zipfile.ZipFile(staged / context.SHARED / "dokime-compliance-0.1.3.zip")
                try:
                    self.assertEqual(
                        set(archive.namelist()),
                        {
                            "README.md",
                            "licenses/LICENSE",
                            "licenses/NOTICE",
                            "licenses/THIRD-PARTY-NOTICES",
                            "components/" + installer.name + ".cdx.json",
                            "security/audit.json",
                            "security/exceptions.toml",
                            "security/SECURITY.md",
                            "tests/summary.json",
                        },
                    )
                finally:
                    archive.close()
                inventory = {}
                for item in layout.uploads(root, staged=True):
                    inventory[item["name"]] = item
                staging.checksums(staged / context.SHARED / context.SUMS, inventory)
            finally:
                directory_directory.cleanup()

    def test_project_release_assets_leave_out_unshipped_sdks(self) -> None:
        directory_directory = tempfile.TemporaryDirectory()
        try:
            root = Path(directory_directory.name)
            (root / "tools").mkdir()
            project = Path(__file__).resolve().parents[4] / "tools/project.toml"
            (root / "tools/project.toml").write_text(project.read_text(encoding="utf-8"), encoding="utf-8")
            settings = policy.policy(root, "release")
            unshipped = set()
            for definition in settings["assets"]:
                path = definition["path"].format(
                    profile="release", target=definition["target"], product=settings["product"], version="1.2.3"
                )
                if "sdk" in definition and definition["sdk"] not in SDK_LANGUAGES:
                    unshipped.add(path)
                    continue
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).touch()
            with mock.patch.object(dokime_tools.package.definition, "packaged", return_value=[]):
                self.assertEqual(
                    {asset["name"] for asset in staging.assets(root, settings, "macos-aarch64", "v1.2.3", "release")},
                    {"dokime-1.2.3-aarch64-apple-darwin.dmg", "dokime-distribution-1.2.3-aarch64-apple-darwin.zip"},
                )
                for target in settings["targets"]:
                    for signed in (False, True):
                        declared = staging.assets(root, settings, target, "v1.2.3", "release", signed=signed)
                        self.assertTrue(declared)
                        self.assertFalse(unshipped & {asset["path"] for asset in declared})
                        names = {asset["name"] for asset in declared}
                        triple = "x86_64-pc-windows-msvc" if target == "windows-x86_64" else "x86_64-unknown-linux-gnu"
                        self.assertIn(f"dokime-cpp-1.2.3-{triple}.{'zip' if target == 'windows-x86_64' else 'tar.gz'}", names)
                        self.assertEqual("latest.json" in names, signed and target == "windows-x86_64")
        finally:
            directory_directory.cleanup()


# === Public Functions === #


def setUpModule() -> None:
    isolate_environment()


# === Private Functions === #

# === Entry Point === #

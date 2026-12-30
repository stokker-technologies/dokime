# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"Verify Local Kit Identity, Inventory and CLI Packaging Dispatch."

# === Imports === #

# Standard Library Imports
import json
import stat
import subprocess
import sys
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from unittest.mock import patch

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.package import distribution, native, programs

from .environment import isolate_environment

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class NativeTests(unittest.TestCase):
    def test_export_records_executable_identity_and_default_plugin_inventory(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        root = Path(scratch.name)
        build = root / "target/build/dev/windows-x86_64"
        (build / "product").mkdir(parents=True)
        (build / "product/target.txt").write_text("x86_64-pc-windows-msvc")
        for name in ("dokime.exe", "dokime-gui.exe", "bench-package.dokime"):
            path = build / "bin" / name
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(name.encode())
        for name in (
            "LICENSE",
            "target/notices/NOTICE",
            "target/notices/THIRD-PARTY-NOTICES",
            "assets/organization/organization.toml",
            "assets/policy/Dokime.admx",
            "assets/policy/en-US/Dokime.adml",
        ):
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(name.encode())
        label = "Lunar & Dawn %Lab%"
        (root / "assets/organization/organization.toml").write_text(f"[app]\nlabel='{label}'\n")
        (root / "tools").mkdir()
        (root / "tools/project.toml").write_text(
            '[version]\nvalue="1.2.3"\n[[release.plugins]]\npackage="bench-package"\n[release.plugins.targets]\nwindows-x86_64="x86_64-pc-windows-msvc"\n'
        )
        identity = {"version": "1.2.3", "revision": "f7c50e68ab01", "channel": "nightly"}
        result = subprocess.CompletedProcess([], 0, stdout=json.dumps(identity))
        inspected = subprocess.CompletedProcess([], 0, stdout=json.dumps({"identity": {"name": "bench"}}))
        with (
            patch.object(distribution.paths, "target", return_value="windows-x86_64"),
            patch.object(distribution.subprocess, "run", side_effect=[result, inspected]) as run,
        ):
            source = distribution.export(root, "dev")
        self.assertEqual(run.call_args_list[0].args[0], [str(build / "bin/dokime.exe"), "--version", "--json"])
        self.assertEqual(
            run.call_args_list[1].args[0],
            [str(build / "bin/dokime.exe"), "plugin", "inspect", "--bundle", str(build / "bin/bench-package.dokime"), "--json"],
        )
        metadata = json.loads((source / "distribution.json").read_text())
        self.assertEqual(metadata["source_revision"], identity["revision"])
        self.assertEqual(metadata["channel"], identity["channel"])
        self.assertEqual(metadata["plugins"], ["bench"])
        self.assertEqual((source / "plugins/bench-package.dokime").read_bytes(), b"bench-package.dokime")
        archive_path = distribution.archive(source, root / "output")
        archive = zipfile.ZipFile(archive_path)
        try:
            self.assertEqual(set(archive.namelist()), {"distribution.json", *metadata["files"]})
            self.assertEqual(archive.read(f"Start {label}.cmd"), b'@echo off\r\nstart "" "%~dp0bin\\dokime-gui.exe"\r\n')
            self.assertEqual(archive.read("bin/organization/organization.toml"), archive.read("organization/organization.toml"))
            self.assertEqual(archive.read("bin/plugins/bench-package.dokime"), b"bench-package.dokime")
            for entry in archive.infolist():
                mode = entry.external_attr >> 16
                self.assertTrue(stat.S_ISREG(mode))
                self.assertEqual(mode & 0o777, 0o755 if Path(entry.filename).parent == Path("bin") else 0o644)
        finally:
            archive.close()
        (source / "LICENSE").write_bytes(b"changed")
        self.assertRaises(policy.ToolError, distribution.archive, source, root / "changed")

    def test_repository_plugins_survive_staging_and_portable_archiving_on_both_targets(self) -> None:
        repository = Path(__file__).resolve().parents[4]
        configuration = (repository / "tools/project.toml").read_bytes()
        config = tomllib.loads(configuration.decode())
        for target in ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"):
            scratch = tempfile.TemporaryDirectory()
            self.addCleanup(scratch.cleanup)
            root = Path(scratch.name)
            build = root / "build"
            (build / "product").mkdir(parents=True)
            (build / "product/target.txt").write_text(target)
            (root / "tools").mkdir()
            (root / "tools/project.toml").write_bytes(configuration)
            suffix = ".exe" if "windows" in target else ""
            plugins = [plugin["package"] for plugin in config["release"]["plugins"] if target in plugin["targets"].values()]
            sources = [
                *(f"bin/{name}{suffix}" for name in ("dokime", "dokime-gui")),
                *(f"bin/{name}.dokime" for name in plugins),
            ]
            for name in sources:
                path = build / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(name.encode())
            for name in (
                "LICENSE",
                "target/notices/NOTICE",
                "target/notices/THIRD-PARTY-NOTICES",
                "assets/policy/Dokime.admx",
                "assets/policy/en-US/Dokime.adml",
            ):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(name.encode())

            def inspect(command: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
                if command[1:] == ["--version", "--json"]:
                    value = {"version": config["version"]["value"], "revision": "f7c50e68ab01", "channel": "nightly"}
                else:
                    bundle = Path(command[command.index("--bundle") + 1])
                    value = {"identity": {"name": bundle.stem.removeprefix("plugin-")}}
                return subprocess.CompletedProcess(command, 0, stdout=json.dumps(value))

            with (
                self.subTest(target=target),
                patch.object(distribution.paths, "output", return_value=build),
                patch.object(distribution.subprocess, "run", side_effect=inspect),
            ):
                source = distribution.export(root, "dev")
                metadata = json.loads((source / "distribution.json").read_text())
                self.assertEqual(metadata["plugins"], [name.removeprefix("plugin-") for name in plugins])
                archive = zipfile.ZipFile(distribution.archive(source, root / "output"))
                try:
                    self.assertEqual("Start Dokime.cmd" in archive.namelist(), bool(suffix))
                    for name in plugins:
                        entry = f"plugins/{name}.dokime"
                        expected = (build / f"bin/{name}.dokime").read_bytes()
                        self.assertEqual((source / entry).read_bytes(), expected)
                        self.assertEqual(archive.read(entry), expected)
                        self.assertIn(entry, metadata["files"])
                finally:
                    archive.close()

    def test_launcher_rejects_paths_in_labels(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            for label in ("../outside", "folder\\name", "drive:stream", "C:outside", "  "):
                (root / "organization.toml").write_text(f"[app]\nlabel='{label}'\n")
                with self.assertRaises(ValueError):
                    distribution._launcher(root)

    def test_package_calls_only_the_matching_cli_with_local_artifacts(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        root = Path(scratch.name)
        for windows in (True, False):
            source = root / "target/build/dev/native/product/distribution"
            source.mkdir(parents=True, exist_ok=True)
            metadata = {
                "target": "x86_64-pc-windows-msvc" if windows else "x86_64-unknown-linux-gnu",
                "version": "1.2.3",
                "channel": "nightly",
            }
            (source / "distribution.json").write_text(json.dumps(metadata))
            with (
                self.subTest(windows=windows),
                patch.object(native.paths, "output", side_effect=lambda root, stage, profile: root / "target" / stage / profile / "native"),
                patch.object(native.subprocess, "run") as run,
            ):
                native.package(root, "dev")
            command = run.call_args.args[0]
            self.assertEqual(command[0], str(source / "bin" / ("dokime.exe" if windows else "dokime")))
            self.assertEqual(command[1:3], ["installer", "package"])
            self.assertEqual(command[command.index("--artifacts") + 1], str(source))
            self.assertEqual(command[command.index("--manifest") + 1], str(root / "installer.toml"))
            self.assertEqual(command[command.index("--format") + 1], "nsis" if windows else "deb,rpm")
            self.assertIs(run.call_args.kwargs["stdin"], sys.stdin)
            self.assertIs(run.call_args.kwargs["stdout"], sys.stdout)
            self.assertIs(run.call_args.kwargs["stderr"], sys.stderr)

    def test_signed_programs_enter_their_plugin_bundles_again(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            binaries = root / "output/bin"
            binaries.mkdir(parents=True)
            for name in ("dokime", "plugin-host", "plugin-obc"):
                (binaries / f"{name}.exe").write_bytes(b"built")

            def sign(_: Path, command: list[str]) -> None:
                self.assertEqual(command[-3:], [str(binaries / f"{name}.exe") for name in ("dokime", "plugin-host", "plugin-obc")])
                (binaries / "plugin-obc.exe").write_bytes(b"signed")

            settings = {"release": {"plugins": [{"package": "plugin-host"}, {"package": "plugin-obc"}]}}
            with (
                patch.object(programs, "os", SimpleNamespace(name="nt")),
                patch.object(programs.paths, "output", return_value=root / "output"),
                patch.object(programs.policy, "config", return_value=settings),
                patch.object(programs, "_run", side_effect=sign),
                patch.object(programs, "bundle") as bundle,
            ):
                programs.sign(root, "release")
            bundle.assert_called_once_with(root, root / "output", "plugin-obc")


# === Public Functions === #


def setUpModule() -> None:
    isolate_environment()


# === Private Functions === #

# === Entry Point === #

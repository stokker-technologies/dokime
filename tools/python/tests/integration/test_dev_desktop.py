# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Prove the Development Desktop Stays on Its Disposable Root and Removes Its Credentials First."""

# === Imports === #

# Standard Library Imports
import tempfile
import unittest
from pathlib import Path

# Third Party Imports
# Local Imports
from dokime_tools.dev import desktop

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class DevelopmentDesktopTests(unittest.TestCase):
    def test_repeatable_plugin_arguments_accept_bundles_and_manifest_folders(self) -> None:
        temporary_directory = tempfile.TemporaryDirectory()
        try:
            root = Path(temporary_directory.name)
            bundle = root / "peer.dokime"
            bundle.write_bytes(b"bundle")
            project = root / "caller"
            project.mkdir()
            (project / "dokime.toml").write_text("[plugin]\n", encoding="utf-8")
            self.assertEqual(desktop.plugin_paths([]), [])
            self.assertEqual(desktop.plugin_paths(["--plugin", str(bundle), "--plugin", str(project)]), [bundle, project])
            self.assertRaises(SystemExit, desktop.plugin_paths, ["--plugin", str(root)])
            self.assertRaises(SystemExit, desktop.plugin_paths, ["--plugin"])
        finally:
            temporary_directory.cleanup()

    def test_isolation_replaces_inherited_roots_and_namespace(self) -> None:
        inherited = {
            "PATH": "tools",
            "DOKIME_CREDENTIAL_NAMESPACE": "dokime",
            "DOKIME_APPLICATION_ROOT": "real",
            "DOKIME_OUTPUT_ROOT": "real/data",
            "DOKIME_REMOTE": "real.pair",
        }
        environment = desktop.isolated(inherited, Path("disposable"))
        self.assertEqual(
            environment,
            {
                "PATH": "tools",
                "DOKIME_CREDENTIAL_NAMESPACE": f"file:{Path('disposable/credentials').resolve()}",
                "DOKIME_APPLICATION_ROOT": "disposable",
            },
        )


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

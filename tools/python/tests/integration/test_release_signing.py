# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Verify Release Signing With the Pinned minisign."""

# === Imports === #

# Standard Library Imports
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.release import context, layout, publish, registry, signing, staging, tag

from .release_downloads_fixtures import SETTINGS

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class SigningTests(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.secret, self.public = self._key("release")
        self.settings = {**SETTINGS, "signing_public_key": self.public}
        self.shared = self.root / context.ASSETS / context.SHARED
        self.shared.mkdir(parents=True)
        (self.shared / "dokime.zip").write_bytes(b"download")
        item = staging.describe(self.shared.parent, self.shared / "dokime.zip")
        (self.shared / context.SUMS).write_text(f"{item['sha256']}  {item['name']}\n", encoding="utf-8")
        sums = staging.describe(self.shared.parent, self.shared / context.SUMS)
        layout.upload_manifest(self.root, self.shared.parent, [item, sums])
        release = mock.patch.object(context, "release_tag", return_value="v0.1.3")
        release.start()
        self.addCleanup(release.stop)

    def _key(self, name: str, *kind: str) -> tuple[str, str]:
        secret, public = self.root / f"{name}.key", self.root / f"{name}.pub"
        command = ["minisign", "-G", *kind, "-W", "-s", str(secret), "-p", str(public)]
        subprocess.run(command, check=True, capture_output=True, stdin=subprocess.DEVNULL)
        return secret.read_text(encoding="utf-8").splitlines()[1], public.read_text(encoding="utf-8").splitlines()[1]

    def _names(self) -> list[str]:
        return [item["name"] for item in layout.uploads(self.root, staged=True)]

    def test_signature_joins_the_uploads_once_and_catches_changed_checksums(self) -> None:
        for secret, public in (self._key("classic", "-E"), (self.secret, self.public)):
            settings = {**SETTINGS, "signing_public_key": public}
            with self.subTest(public=public[:2]), mock.patch.dict(os.environ, {signing.SECRET: secret}):
                signing.sign(self.root, settings)
                self.assertEqual(self._names(), ["dokime.zip", context.SUMS, context.SIGNATURE])
        inventory = {item["name"]: item for item in layout.uploads(self.root, staged=True)}
        staging.checksums(self.shared / context.SUMS, inventory)
        signing.verify(self.root, self.settings, self.shared)
        (self.shared / context.SUMS).write_text("changed", encoding="utf-8")
        with self.assertRaises(policy.ToolError):
            signing.verify(self.root, self.settings, self.shared)

    def test_undeclared_key_ships_unsigned(self) -> None:
        with mock.patch.dict(os.environ, {signing.SECRET: self.secret}):
            signing.require(SETTINGS)
            signing.sign(self.root, SETTINGS)
        signing.verify(self.root, SETTINGS, self.shared)
        self.assertEqual(self._names(), ["dokime.zip", context.SUMS])

    def test_declared_key_without_its_secret_is_refused(self) -> None:
        with self.assertRaisesRegex(policy.ToolError, signing.SECRET):
            signing.sign(self.root, self.settings)
        with mock.patch.dict(os.environ, {signing.SECRET: self._key("other")[0]}), self.assertRaises(policy.ToolError):
            signing.sign(self.root, self.settings)
        self.assertEqual(self._names(), ["dokime.zip", context.SUMS])
        with self.assertRaisesRegex(policy.ToolError, "minisign public key"):
            signing.public_key({"signing_public_key": "untrusted comment"})

    def test_missing_secret_stops_the_release_before_its_tag(self) -> None:
        with (
            mock.patch.object(context, "revision", return_value="a" * 40),
            mock.patch.object(tag, "tag_event", return_value=None),
            mock.patch.object(tag.pins, "check"),
            mock.patch.object(registry.provider, "create_tag") as create,
            mock.patch.object(registry.crates, "publish") as crates,
        ):
            with self.assertRaisesRegex(policy.ToolError, signing.SECRET):
                tag.tag(self.root, self.settings)
            create.assert_not_called()
            crates.assert_not_called()
        with mock.patch.dict(os.environ, {signing.AVAILABLE: "true"}):
            signing.require(self.settings)

    def test_unsigned_staging_is_never_uploaded_under_a_declared_key(self) -> None:
        with (
            mock.patch.object(context, "revision", return_value="a" * 40),
            mock.patch.object(registry.provider, "require_tag"),
            mock.patch.object(registry.provider, "draft") as draft,
            self.assertRaisesRegex(policy.ToolError, context.SIGNATURE),
        ):
            publish.publish(self.root, self.settings)
        draft.assert_not_called()

    def test_rehearsal_signs_with_a_throwaway_key(self) -> None:
        signing.rehearse(self.root, SETTINGS)
        self.assertIn(context.SIGNATURE, self._names())
        with self.assertRaises(policy.ToolError):
            signing.verify(self.root, self.settings, self.shared)


# === Public Functions === #


def setUpModule() -> None:
    # minisign Runs From the Caller's PATH, So Only the Signing Variables Are Removed.
    unittest.enterModuleContext(mock.patch.dict(os.environ))
    for name in (signing.SECRET, signing.AVAILABLE):
        os.environ.pop(name, None)


# === Private Functions === #

# === Entry Point === #

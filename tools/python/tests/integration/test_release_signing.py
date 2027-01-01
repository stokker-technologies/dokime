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
import base64
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

# Third Party Imports
# Local Imports
from dokime_tools import policy
from dokime_tools.release import context, layout, publish, registry, signing, staging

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
        self.updater = self._updater("updater")
        trust = self.root / signing.UPDATER_TRUST
        trust.parent.mkdir(parents=True)
        public = base64.b64encode((self.root / "updater.pub").read_bytes()).decode()
        trust.write_text(f'pub const UPDATER_PUBLIC_KEY: &str = "{public}";', encoding="utf-8")
        self.shared = self.root / context.ASSETS / context.SHARED
        self.shared.mkdir(parents=True)
        (self.shared / "dokime.zip").write_bytes(b"download")
        item = staging.describe(self.shared.parent, self.shared / "dokime.zip")
        staging.write_checksums(self.shared / context.SUMS, [item])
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

    def _updater(self, name: str) -> dict[str, str]:
        """The Two Stored Secrets of a New Updater Key With a Password."""
        secret, public = self.root / f"{name}.key", self.root / f"{name}.pub"
        command = ["minisign", "-G", "-s", str(secret), "-p", str(public)]
        subprocess.run(command, check=True, capture_output=True, input=b"password\npassword\n")
        return {signing.UPDATER: base64.b64encode(secret.read_bytes()).decode(), signing.UPDATER_PASSWORD: "password"}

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
        with mock.patch.dict(os.environ, {signing.SECRET: self.secret, **self.updater}):
            signing.check(self.root, SETTINGS)
            signing.sign(self.root, SETTINGS)
        signing.verify(self.root, SETTINGS, self.shared)
        self.assertEqual(self._names(), ["dokime.zip", context.SUMS])

    def test_missing_or_foreign_secret_is_refused_before_tagging_and_signing(self) -> None:
        other = self._key("other")[0]
        for operation in (signing.check, signing.sign):
            with self.subTest(operation=operation.__name__):
                with self.assertRaisesRegex(policy.ToolError, signing.SECRET):
                    operation(self.root, self.settings)
                with mock.patch.dict(os.environ, {signing.SECRET: other, **self.updater}), self.assertRaises(policy.ToolError):
                    operation(self.root, self.settings)
        self.assertEqual(self._names(), ["dokime.zip", context.SUMS])
        with mock.patch.dict(os.environ, {signing.SECRET: self.secret, **self.updater}):
            signing.check(self.root, self.settings)
        with self.assertRaisesRegex(policy.ToolError, "minisign public key"):
            signing.public_key({"signing_public_key": "untrusted comment"})

    def test_missing_or_foreign_updater_key_is_refused_before_tagging(self) -> None:
        with mock.patch.dict(os.environ, {signing.SECRET: self.secret}), self.assertRaisesRegex(policy.ToolError, signing.UPDATER):
            signing.check(self.root, self.settings)
        for updater in (self._updater("foreign"), {**self.updater, signing.UPDATER_PASSWORD: "wrong"}):
            with mock.patch.dict(os.environ, {signing.SECRET: self.secret, **updater}), self.assertRaises(policy.ToolError):
                signing.check(self.root, self.settings)

    def test_retried_upload_replaces_only_changed_draft_files(self) -> None:
        item = {"name": context.SIGNATURE, "sha256": "a" * 64, "size": 1}
        for digest, methods in (("a" * 64, []), ("b" * 64, ["DELETE", "POST"])):
            with (
                self.subTest(methods=methods),
                mock.patch.object(registry.provider, "pages", return_value=[{"name": item["name"], "id": 7, "digest": "sha256:" + digest}]),
                mock.patch.object(registry.provider, "request", return_value=b'{"id": 8}') as request,
                mock.patch.object(registry.provider, "verify_download") as verify,
            ):
                endpoint = registry.provider.upload(self.settings, 1, item, b"x")
                self.assertEqual([call.args[2] for call in request.call_args_list], methods)
                self.assertEqual(endpoint, "releases/assets/8" if methods else "releases/assets/7")
                verify.assert_called_once_with(self.settings, endpoint, item)

    def test_unsigned_staging_is_never_uploaded_under_a_declared_key(self) -> None:
        with (
            mock.patch.object(context, "revision", return_value="a" * 40),
            mock.patch.object(registry.provider, "require_tag"),
            mock.patch.object(registry.provider, "draft") as draft,
            self.assertRaisesRegex(policy.ToolError, context.SIGNATURE),
        ):
            publish.publish(self.root, self.settings)
        draft.assert_not_called()

    def test_the_feed_carries_the_updater_signature_of_the_staged_setup(self) -> None:
        setup = self._stage_setup()
        stored = {signing.SECRET: self.secret, **self.updater}
        with mock.patch.dict(os.environ, {signing.SECRET: self.secret}), self.assertRaisesRegex(policy.ToolError, signing.UPDATER):
            signing.sign(self.root, self.settings)
        for password, signed in (("wrong", False), ("password", True)):
            with self.subTest(password=password), mock.patch.dict(os.environ, {**stored, signing.UPDATER_PASSWORD: password}):
                if signed:
                    signing.sign(self.root, self.settings)
                else:
                    self.assertRaises(policy.ToolError, signing.sign, self.root, self.settings)
        self.assertEqual(self._names(), ["dokime.zip", setup.name, context.FEED, context.SUMS, context.SIGNATURE])
        inventory = {item["name"]: item for item in layout.uploads(self.root, staged=True)}
        staging.checksums(self.shared / context.SUMS, inventory)
        feed = json.loads((self.shared / context.FEED).read_text(encoding="utf-8"))
        self.assertEqual((feed["version"], feed["notes"]), ("0.1.3", "notes\n"))
        self.assertEqual(feed["page"], "https://github.com/example/dokime/releases/tag/v0.1.3")
        platform = feed["platforms"]["windows-x86_64-setup"]
        self.assertEqual(platform["url"], f"https://github.com/example/dokime/releases/download/v0.1.3/{setup.name}")
        signature = self.root / "setup.minisig"
        signature.write_bytes(base64.b64decode(platform["signature"]))
        command = ["minisign", "-V", "-q", "-p", str(self.root / "updater.pub"), "-m", str(setup), "-x", str(signature)]
        subprocess.run(command, check=True, capture_output=True)

    def _stage_setup(self) -> Path:
        root = self.shared.parent
        setup = root / "windows-x86_64/dokime-0.1.3-x86_64-pc-windows-msvc-setup.exe"
        setup.parent.mkdir()
        setup.write_bytes(b"setup")
        (self.shared / staging.CHANGES).write_text("notes\n", encoding="utf-8")
        files = [staging.describe(root, path) for path in (self.shared / "dokime.zip", setup)]
        staging.write_checksums(self.shared / context.SUMS, files)
        layout.upload_manifest(self.root, root, [*files, staging.describe(root, self.shared / context.SUMS)])
        return setup

    def test_rehearsal_signs_with_a_throwaway_key(self) -> None:
        self._stage_setup()
        signing.rehearse(self.root, SETTINGS)
        self.assertLess({context.FEED, context.SIGNATURE}, set(self._names()))
        with self.assertRaises(policy.ToolError):
            signing.verify(self.root, self.settings, self.shared)


# === Public Functions === #


def setUpModule() -> None:
    # minisign Runs From the Caller's PATH, So Only the Signing Key Is Removed.
    unittest.enterModuleContext(mock.patch.dict(os.environ))
    for name in (signing.SECRET, signing.UPDATER, signing.UPDATER_PASSWORD):
        os.environ.pop(name, None)


# === Private Functions === #

# === Entry Point === #

# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Own Release Signing Operations."""

# === Imports === #

# Standard Library Imports
import base64
import os
import re
import subprocess
import sys
from datetime import UTC, datetime
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import policy, temporary
from ..process import spawn_flags
from . import context, layout, staging

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# The Secret Holds Only the Key Line of a minisign Secret Key File Without a Password.
SECRET = "STKR_SIGNING_KEY"
# An Ed25519 Key Starts With RW, an SLH-DSA Key With U0.
PUBLIC_KEY = r"(?:RW|U0)[A-Za-z0-9+/]{54}"
# The App's Updater Trusts Its Own Key, Compiled Into the App; the Secret Holds the Whole Key File in Base64.
UPDATER = "TAURI_SIGNING_PRIVATE_KEY"
UPDATER_PASSWORD = "TAURI_SIGNING_PRIVATE_KEY_PASSWORD"
UPDATER_TRUST = "crates/dokime-packaging/src/lib.rs"

# === Types === #

# === Classes === #

# === Public Functions === #


def public_key(settings: dict) -> str | None:
    """The minisign Public Key That Published Checksums Must Verify Against; Without One, Releases Ship Unsigned."""
    key = settings.get("signing_public_key")
    if key is not None and (not isinstance(key, str) or re.fullmatch(PUBLIC_KEY, key) is None):
        raise policy.ToolError("Sign Release: release.signing_public_key must be the key line of a minisign public key file")
    return key


def check(directory: Path, settings: dict) -> None:
    """Prove Before Anything Is Tagged That Both Stored Keys Belong to the Public Keys That Users and the App Trust."""
    pair, updater = _pair(settings), _updater(directory)
    if updater is None:
        raise policy.ToolError(f"Sign Release: the {UPDATER} secret is missing")
    comment = f"{settings['product']} signing key check"
    scratch = temporary.Directory()
    try:
        sample, signature = scratch.path / "sample", scratch.path / "sample.minisig"
        sample.write_text("signing key check\n", encoding="utf-8")
        if pair is not None:
            _minisign(directory, sample, signature, _key_file(pair[0]), pair[1], comment)
            print("Sign Release: The Signing Key Belongs to release.signing_public_key")
        _minisign(directory, sample, signature, *updater, comment, os.environ.get(UPDATER_PASSWORD, ""))
        print("Sign Release: The Updater Key Belongs to the App's UPDATER_PUBLIC_KEY")
    finally:
        scratch.close()


def sign(directory: Path, settings: dict) -> None:
    """Sign the Staged Windows Setup for the App's Updater, Then SHA256SUMS With the Organization's Key."""
    _sign(directory, settings, _updater(directory), _pair(settings))


def rehearse(directory: Path, settings: dict) -> None:
    """Sign the Staged Downloads With a Throwaway Key."""
    scratch = temporary.Directory()
    try:
        secret, public = scratch.path / "rehearsal.key", scratch.path / "rehearsal.pub"
        policy.execute(directory, ["minisign", "-G", "-W", "-s", str(secret), "-p", str(public)], capture=True)
        material, key = secret.read_text(encoding="utf-8"), public.read_text(encoding="utf-8").splitlines()[1]
        _sign(directory, settings, (material, key), (material.splitlines()[1], key))
    finally:
        scratch.close()


def verify(directory: Path, settings: dict, root: Path) -> None:
    """Check SHA256SUMS in One Directory Against the Declared Public Key."""
    key = public_key(settings)
    if key is not None:
        _verify(directory, root / context.SUMS, root / context.SIGNATURE, key)


# === Private Functions === #


def _pair(settings: dict) -> tuple[str, str] | None:
    """The Stored Secret Key and the Declared Public Key, or Nothing When No Key Is Declared."""
    key = public_key(settings)
    if key is None:
        print("Sign Release: No release.signing_public_key Is Declared; Releases Ship Unsigned")
        return None
    secret = os.environ.get(SECRET)
    if not secret:
        raise policy.ToolError(f"Sign Release: release.signing_public_key is declared, but the {SECRET} secret is missing")
    return secret, key


def _updater(directory: Path) -> tuple[str, str] | None:
    """The Updater's Stored Key File and the Public Key That the App Trusts."""
    secret = os.environ.get(UPDATER)
    if not secret:
        return None
    trust = re.search(r'UPDATER_PUBLIC_KEY: &str = "([^"]+)"', (directory / UPDATER_TRUST).read_text(encoding="utf-8"))
    if trust is None:
        raise policy.ToolError(f"Sign Release: {UPDATER_TRUST} declares no UPDATER_PUBLIC_KEY")
    return base64.b64decode(secret).decode("utf-8"), base64.b64decode(trust[1]).decode("utf-8").splitlines()[1]


def _sign(directory: Path, settings: dict, updater: tuple[str, str] | None, pair: tuple[str, str] | None) -> None:
    root, tag = context.root(directory), context.release_tag(directory)
    shared = root / context.SHARED
    signed = {context.FEED, context.SUMS, context.SIGNATURE}
    files = [
        {**item, "path": Path(item["path"]).relative_to(context.ASSETS).as_posix()}
        for item in layout.uploads(directory, staged=True)
        if item["name"] not in signed
    ]
    for setup in [root / item["path"] for item in files if item["name"].endswith("-setup.exe")]:
        if updater is None:
            raise policy.ToolError(f"Sign Release: the {UPDATER} secret is missing")
        _feed(directory, settings, tag, setup, *updater)
        files.append(staging.describe(root, shared / context.FEED))
    staging.write_checksums(shared / context.SUMS, files)
    files.append(staging.describe(root, shared / context.SUMS))
    if pair is not None:
        secret, key = pair
        _minisign(directory, shared / context.SUMS, shared / context.SIGNATURE, _key_file(secret), key, f"{settings['product']} {tag}")
        files.append(staging.describe(root, shared / context.SIGNATURE))
        print(f"Sign Release: {context.SUMS} Signed and Verified")
    layout.upload_manifest(directory, root, files)


def _feed(directory: Path, settings: dict, tag: str, setup: Path, secret: str, key: str) -> None:
    """Write the Feed Through Which Installed Windows Apps Find, Check and Run the New Setup."""
    shared = context.root(directory) / context.SHARED
    scratch = temporary.Directory()
    try:
        signature = scratch.path / "setup.minisig"
        _minisign(directory, setup, signature, secret, key, f"file:{setup.name}\tversion:{tag[1:]}", os.environ.get(UPDATER_PASSWORD, ""))
        encoded = base64.b64encode(signature.read_bytes()).decode("ascii")
    finally:
        scratch.close()
    feed = {
        "version": tag[1:],
        "notes": (shared / staging.CHANGES).read_text(encoding="utf-8"),
        "pub_date": datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "page": layout.page_url(settings, tag),
        "platforms": {"windows-x86_64-setup": {"signature": encoded, "url": layout.download_url(settings, tag, setup.name)}},
    }
    policy.write_json(shared / context.FEED, feed)
    print(f"Sign Release: {setup.name} Signed and Verified for the Updater")


def _key_file(secret: str) -> str:
    return f"untrusted comment: minisign secret key\n{secret.strip()}\n"


def _minisign(directory: Path, message: Path, signature: Path, material: str, key: str, comment: str, password: str | None = None) -> None:
    """Sign One File, Then Check the Signature Against the Public Key; minisign Reads a Password From Its Input."""
    scratch = temporary.Directory()
    try:
        source = scratch.path / "signing.key"
        source.touch(mode=0o600)
        source.write_text(material, encoding="utf-8", newline="\n")
        command = ["minisign", "-S", "-q", "-s", str(source), "-m", str(message), "-x", str(signature), "-t", comment]
        if password is None:
            command.append("-W")
        result = subprocess.run(
            command,
            cwd=directory,
            input=f"{password or ''}\n",
            text=True,
            encoding="utf-8",
            check=False,
            stdout=sys.stderr,
            stderr=sys.stderr,
            creationflags=spawn_flags(),
        )
    finally:
        scratch.close()
    if result.returncode:
        raise policy.ToolError(f"Sign Release: minisign could not sign {message.name}")
    _verify(directory, message, signature, key)


def _verify(directory: Path, message: Path, signature: Path, key: str) -> None:
    if not signature.is_file():
        raise policy.ToolError(f"Sign Release: {signature.name} is missing")
    policy.execute(directory, ["minisign", "-V", "-q", "-P", key, "-m", str(message), "-x", str(signature)])


# === Entry Point === #

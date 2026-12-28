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
import os
import re
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import policy, temporary
from . import context, layout, staging

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# The Secret Holds Only the Key Line of a minisign Secret Key File Without a Password.
SECRET = "STKR_SIGNING_KEY"
# An Ed25519 Key Starts With RW, an SLH-DSA Key With U0.
PUBLIC_KEY = r"(?:RW|U0)[A-Za-z0-9+/]{54}"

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
    """Prove Before Anything Is Tagged That the Stored Key Belongs to the Declared Public Key."""
    pair = _pair(settings)
    if pair is None:
        return
    scratch = temporary.Directory()
    try:
        (scratch.path / context.SUMS).write_text("signing key check\n", encoding="utf-8")
        _minisign(directory, scratch.path, *pair, f"{settings['product']} signing key check")
    finally:
        scratch.close()
    print("Sign Release: The Signing Key Belongs to release.signing_public_key")


def sign(directory: Path, settings: dict) -> None:
    """Sign the Staged SHA256SUMS With the Organization's Key and Add the Signature to the Uploads."""
    pair = _pair(settings)
    if pair is not None:
        _sign(directory, settings, *pair)


def rehearse(directory: Path, settings: dict) -> None:
    """Sign the Staged SHA256SUMS With a Throwaway Key."""
    scratch = temporary.Directory()
    try:
        secret, public = scratch.path / "rehearsal.key", scratch.path / "rehearsal.pub"
        policy.execute(directory, ["minisign", "-G", "-W", "-s", str(secret), "-p", str(public)], capture=True)
        _sign(directory, settings, secret.read_text(encoding="utf-8").splitlines()[1], public.read_text(encoding="utf-8").splitlines()[1])
    finally:
        scratch.close()


def verify(directory: Path, settings: dict, root: Path) -> None:
    """Check SHA256SUMS in One Directory Against the Declared Public Key."""
    key = public_key(settings)
    if key is not None:
        _verify(directory, key, root)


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


def _sign(directory: Path, settings: dict, secret: str, key: str) -> None:
    files = [item for item in layout.uploads(directory, staged=True) if item["name"] != context.SIGNATURE]
    root = context.root(directory)
    shared = root / context.SHARED
    staging.checksums(shared / context.SUMS, {item["name"]: item for item in files})
    _minisign(directory, shared, secret, key, f"{settings['product']} {context.release_tag(directory)}")
    staged = [{**item, "path": Path(item["path"]).relative_to(context.ASSETS).as_posix()} for item in files]
    layout.upload_manifest(directory, root, [*staged, staging.describe(root, shared / context.SIGNATURE)])
    print(f"Sign Release: {context.SUMS} Signed and Verified")


def _minisign(directory: Path, root: Path, secret: str, key: str, comment: str) -> None:
    """Sign SHA256SUMS in One Directory, Then Check the Signature Against the Public Key."""
    scratch = temporary.Directory()
    try:
        source = scratch.path / "signing.key"
        source.touch(mode=0o600)
        source.write_text(f"untrusted comment: minisign secret key\n{secret.strip()}\n", encoding="utf-8", newline="\n")
        sums, signature = str(root / context.SUMS), str(root / context.SIGNATURE)
        policy.execute(directory, ["minisign", "-S", "-W", "-q", "-s", str(source), "-m", sums, "-x", signature, "-t", comment])
    finally:
        scratch.close()
    _verify(directory, key, root)


def _verify(directory: Path, key: str, root: Path) -> None:
    signature = root / context.SIGNATURE
    if not signature.is_file():
        raise policy.ToolError(f"Sign Release: {context.SIGNATURE} is missing")
    policy.execute(directory, ["minisign", "-V", "-q", "-P", key, "-m", str(root / context.SUMS), "-x", str(signature)])


# === Entry Point === #

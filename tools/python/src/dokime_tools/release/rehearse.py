# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Own Release Rehearse Operations."""

# === Imports === #

# Standard Library Imports
from pathlib import Path

# Third Party Imports
# Local Imports
import dokime_tools.package.verification

from .. import policy
from . import context, layout, registry, signing, staging, version

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #

# === Public Functions === #


def rehearse(
    directory: Path,
    settings: dict,
    *,
    target: str | None = None,
    profile: str = "release",
    stage_only: bool = False,
    channel: str = "stable",
) -> None:
    """Stage Selected Local Packages or Every Hosted Target and Dry-Run Every Registry, Without Publishing Credentials."""
    hosted = context.continuous_integration()
    if profile not in {"dev", "release"}:
        raise policy.ToolError("Rehearse Release: rehearsal profile must be dev or release")
    if hosted and (profile != "release" or stage_only):
        raise policy.ToolError("Rehearse Release: hosted rehearsal requires complete release-profile verification")
    target = target or "native"
    selected = context.native_target(settings) if target == "native" else target
    if selected != "all" and selected not in settings.get("targets", []):
        raise policy.ToolError(f"Rehearse Release: undeclared release target: {selected}")
    targets = list(settings.get("targets", [])) if selected == "all" else [selected]
    with policy.credential_free(settings, profile=profile):
        context.refuse_overrides(directory)
        if not hosted and not stage_only and targets == [context.native_target(settings)]:
            policy.execute(directory, ["mise", "run", "build", "--", "--language", "python", "--profile", profile])
            policy.execute(directory, ["mise", "run", "build", "--", "--profile", profile])
            policy.execute(directory, ["mise", "run", "package", "--", "--profile", profile, "--target", targets[0]])
        revision = context.revision(directory) if stage_only else None
        # Rehearsed Packages Are Unsigned; Signing Them Belongs to the Tag's Own Publication.
        stage(directory, settings, profile=profile, source_revision=revision, targets=targets, channel=channel)
        if not stage_only:
            signing.rehearse(directory, settings)
            # On Stable the Crate Dry Run Refuses Git Pins; Nightly Reports Them as Pending.
            registry.crates.rehearse(directory, skip_published=False, channel=channel)
            registry.python.publish(directory, settings, dry_run=True)
    print(f"Release {'Staging' if stage_only else 'Rehearsal'} Passed: {', '.join(targets)} ({profile} Profile, {channel} Channel)")
    uncovered = sorted(set(settings.get("targets", [])) - set(targets))
    if uncovered:
        print(f"Targets Not Covered: {', '.join(uncovered)}; Use --target all With Those Packages Available to Rehearse Them")


def stage(
    directory: Path,
    settings: dict,
    *,
    profile: str,
    targets: list[str],
    channel: str,
    source_revision: str | None = None,
    release_notes: str | None = None,
) -> None:
    """Stage Every Target's Packages Like a Release and Run the Native Downloads From Them, Offline."""
    tag = context.release_tag(directory)
    version.run(directory, "check")
    root = context.root(directory)
    missing = []
    for missing_target in targets:
        if (directory / "target/package" / profile / missing_target).is_dir():
            continue
        missing.append(missing_target)
    if missing:
        raise policy.ToolError(f"Rehearse Release Packages: {profile} packages are missing for release targets: {', '.join(missing)}")
    staging.stage(
        directory,
        settings,
        tag,
        targets,
        profile=profile,
        source_revision=source_revision,
        release_notes=release_notes,
        channel=channel,
    )
    files = layout.uploads(directory, staged=True)
    staging.checksums(root / context.SHARED / context.SUMS, {item["name"]: item for item in files})
    native = context.native()
    if native in targets:
        # The staged bytes themselves run, from an isolated directory, exactly as a user's download would.
        dokime_tools.package.verification.verify(directory, profile, native, root / native)
    print(
        f"staged {len(files) - 2} download(s), {context.SUMS} and {context.INDEX} for {', '.join(targets) or 'no target'} in {root.relative_to(directory)}"
    )


# === Private Functions === #

# === Entry Point === #

# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Own Release Review Operations."""

# === Imports === #

# Standard Library Imports
import base64
import json
import os
import subprocess
import sys
from collections.abc import Callable
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import policy
from ..process import spawn_flags
from ..screenshots import run as screenshots
from . import context, registry, security, version

# Type Checking Imports

# === Public Exports === #

# === Constants === #

ATTEMPTS = 3


# === Types === #

# === Classes === #


class Stale(policy.ToolError):
    """The Branch Moved Between Reading and Writing It."""


# === Public Functions === #


def review(directory: Path, settings: dict) -> None:
    """Commit the Prepared Tree to release/v<version> and Open or Refresh Its Review Into dev as the Release Identity.

    The Review Stays Open Until a Maintainer Merges It; That Merge Is the Release.
    """
    token = registry.provider.release_token(settings)
    if not context.continuous_integration() or not token:
        raise policy.ToolError("Open Release Review: the release review opens from Release / Prepare with the release identity's token")
    tag = context.release_tag(directory)
    version.run(directory, "check")
    branch = registry.reviews.RELEASE_BRANCH + tag
    title = f"chore(release): prepare {tag}"
    current = None
    for open_review in registry.reviews.open_releases(settings):
        if registry.reviews.branch(settings, open_review) == branch:
            current = open_review
            continue
        # A Newer Version Supersedes the Standing Review of an Older One.
        registry.reviews.close(settings, open_review)
        registry.provider.delete_branch(settings, registry.reviews.branch(settings, open_review))
    policy.execute(directory, ["git", "add", "--all"])

    def refresh() -> None:
        # A Refresh Restarts the Branch From dev, So the Pictures Nightly Added There Move Along.
        commit_review(directory, settings, branch, title, carry(directory, settings, branch))

    retry(refresh)
    body = policy.inside(directory, "target/release-notes.md")
    body.parent.mkdir(parents=True, exist_ok=True)
    body.write_text(security.changelog(directory, tag, security.audit(directory), tagged=False), encoding="utf-8")
    if current is not None:
        registry.reviews.update(settings, current, title, body.read_text(encoding="utf-8"))
        return
    if settings["provider"] == "github":
        command = ["gh", "pr", "create", "--base", "dev", "--head", branch, "--title", title, "--body-file", str(body)]
        environment = dict(os.environ)
    else:
        command = [
            "glab",
            "mr",
            "create",
            "--source-branch",
            branch,
            "--target-branch",
            "dev",
            "--title",
            title,
            "--description",
            body.read_text(encoding="utf-8"),
            "--squash-before-merge",
            "--remove-source-branch",
            "--yes",
        ]
        environment = {**os.environ, "GITLAB_TOKEN": token}
    if subprocess.run(
        command,
        stdin=sys.stdin,
        stdout=sys.stdout,
        stderr=sys.stderr,
        creationflags=spawn_flags(),
        cwd=directory,
        env=environment,
        check=False,
    ).returncode:
        raise policy.ToolError(f"Open Release Review: opening the release review failed; {branch} is pushed and can be reviewed by hand")


def pictures(directory: Path, settings: dict) -> None:
    """Add a Fresh Set of Pictures to the Open Release Review, So Its Tag Shows What It Releases."""
    folder = directory / screenshots.FOLDER
    screenshots.check(folder)

    def add() -> None:
        reviews = registry.reviews.open_releases(settings)
        if not reviews:
            print("No release review is open; the pictures wait for the next one")
            return
        branch = registry.reviews.branch(settings, reviews[0])
        head = branch_head(settings, branch)
        if head is None:
            raise Stale(f"Add Screenshots: {branch} no longer exists")
        fresh = [f"{screenshots.FOLDER.as_posix()}/{path.name}" for path in sorted(folder.iterdir())]
        shown = registry.provider.document(settings, f"contents/{screenshots.FOLDER.as_posix()}?ref={head}") or []
        additions = [{"path": name, "contents": encoded(directory / name)} for name in fresh]
        deletions = [{"path": item["path"]} for item in shown if item["path"] not in fresh]
        title = f"chore(release): show {branch.removeprefix(registry.reviews.RELEASE_BRANCH)} in the screenshots"
        commit_files(settings, branch, head, title, additions, deletions)
        print(f"{branch}: {len(fresh) - 1} pictures added")

    retry(add)


def carry(directory: Path, settings: dict, branch: str) -> str | None:
    """Stage the Standing Review's Pictures When They Are Newer; Returns the Branch Head They Were Read From."""
    head = branch_head(settings, branch) if settings["provider"] == "github" else None
    if head is None:
        return None
    folder = screenshots.FOLDER.as_posix()
    policy.execute(directory, ["git", "fetch", "--quiet", "--no-tags", "origin", head])
    theirs = policy.execute(directory, ["git", "show", f"{head}:{folder}/manifest.json"], capture=True)
    if screenshots.taken(theirs) <= screenshots.taken((directory / folder / "manifest.json").read_text(encoding="utf-8")):
        return head
    restore = ["git", "restore", "--staged", "--worktree"]
    policy.execute(directory, [*restore, f"--source={head}", "--", folder])
    try:
        screenshots.check(directory / folder)
    except policy.ToolError as error:
        # dev Has Changed the Scenes Since; the Next Nightly Takes the New Set.
        print(f"{branch}: its pictures no longer fit dev ({error})")
        policy.execute(directory, [*restore, "--source=HEAD", "--", folder])
    return head


def retry(action: Callable[[], None]) -> None:
    """Refreshing the Review and Adding Pictures Can Overlap; Whoever Finds the Branch Moved Reads It Again."""
    for attempt in range(1, ATTEMPTS + 1):
        try:
            action()
            return
        except Stale as error:
            if attempt == ATTEMPTS:
                raise
            print(f"{error}; trying again")


def branch_head(settings: dict, branch: str) -> str | None:
    reference = registry.provider.document(settings, "git/ref/heads/" + context.quote(branch))
    return reference["object"]["sha"] if reference else None


def encoded(path: Path) -> str:
    return base64.b64encode(path.read_bytes()).decode("ascii")


def commit_review(directory: Path, settings: dict, branch: str, title: str, known: str | None) -> None:
    """Create the Preparation Commit Through the Provider API, Signed by the Provider, Replacing the Known Branch Head."""
    head = context.revision(directory)
    changed = policy.execute(directory, ["git", "diff", "--cached", "--name-status", "--no-renames", "-z", "HEAD"], capture=True)
    entries = changed.rstrip("\0").split("\0") if changed else []
    additions, deletions, actions = [], [], []
    for status, name in zip(entries[::2], entries[1::2], strict=True):
        if status == "D":
            deletions.append({"path": name})
            actions.append({"action": "delete", "file_path": name})
            continue
        path = policy.inside(directory, name)
        if status not in {"A", "M"} or path.is_symlink() or not path.is_file():
            raise policy.ToolError(f"Open Release Review: unsupported release file change: {status} {name}")
        content = encoded(path)
        additions.append({"path": name, "contents": content})
        actions.append({"action": "create" if status == "A" else "update", "file_path": name, "content": content, "encoding": "base64"})
    if settings["provider"] == "github":
        if branch_head(settings, branch) != known:
            raise Stale(f"Open Release Review: {branch} moved")
        if known is None:
            registry.provider.document(settings, "git/refs", "POST", {"ref": "refs/heads/" + branch, "sha": head})
        else:
            # Refreshing the Standing Review Restarts Its Branch From dev.
            registry.provider.document(settings, "git/refs/heads/" + context.quote(branch), "PATCH", {"sha": head, "force": True})
        commit_files(settings, branch, head, title, additions, deletions)
        return
    # start_sha creates the branch and its commit together; force restarts the standing review's branch from dev.
    commit = registry.provider.document(
        settings,
        "repository/commits",
        "POST",
        {
            "branch": branch,
            "start_sha": head,
            "commit_message": title,
            "actions": actions,
            "allow_empty": True,
            "force": True,
        },
    )
    signature = registry.provider.document(settings, "repository/commits/" + context.quote(commit["id"]) + "/signature")
    verified = signature and signature.get("verification_status") in {"verified", "verified_system"}
    if not verified:
        registry.provider.request(settings, "repository/branches/" + context.quote(branch), "DELETE")
        raise policy.ToolError(
            "Open Release Review: preparation API commit is not verified; GitLab requires web-based commit signing enabled"
        )


def commit_files(settings: dict, branch: str, head: str, title: str, additions: list[dict], deletions: list[dict]) -> None:
    """One Commit on a GitHub Branch Still at This Head, Signed by GitHub as the Release Identity."""
    payload = {
        "query": "mutation($input: CreateCommitOnBranchInput!) { createCommitOnBranch(input: $input) { commit { oid signature { isValid } } } }",
        "variables": {
            "input": {
                "branch": {
                    "repositoryNameWithOwner": settings.get("repository", os.environ.get("GITHUB_REPOSITORY")),
                    "branchName": branch,
                },
                "expectedHeadOid": head,
                "message": {"headline": title},
                "fileChanges": {"additions": additions, "deletions": deletions},
            }
        },
    }
    response = json.loads(registry.provider.request(settings, "graphql", "POST", json.dumps(payload).encode(), graphql=True) or b"{}")
    if errors := response.get("errors"):
        message = "createCommitOnBranch failed: " + json.dumps(errors)
        raise (Stale if any(error.get("type") == "STALE_DATA" for error in errors) else policy.ToolError)(message)
    commit = response.get("data", {}).get("createCommitOnBranch", {}).get("commit", {})
    if not (commit.get("signature") or {}).get("isValid"):
        raise policy.ToolError(f"Commit Release Files: GitHub did not sign the commit on {branch}")


# === Private Functions === #

# === Entry Point === #

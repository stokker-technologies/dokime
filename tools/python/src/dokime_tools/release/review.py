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
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import policy
from ..package.changelog import notes
from ..process import spawn_flags
from ..screenshots import run as screenshots
from . import context, registry, version

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #

# === Public Functions === #


def review(directory: Path, settings: dict) -> None:
    """Commit the Prepared Tree to release/v<version> and Open or Refresh Its Review Into dev with the Release Token.

    The Review Stays Open Until a Maintainer Merges It; That Merge Is the Release.
    """
    token = os.environ.get("RELEASE_TOKEN", "")
    if not context.continuous_integration() or not token:
        raise policy.ToolError("Open Release Review: the release review opens from Release / Prepare with the RELEASE_TOKEN secret")
    tag = context.release_tag(directory)
    version.run(directory, "check")
    branch = registry.reviews.RELEASE_BRANCH + tag
    if settings["provider"] == "github":
        os.environ["GH_TOKEN"] = token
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
    commit_review(directory, settings, branch, title)
    body = policy.inside(directory, "target/release-notes.md")
    body.parent.mkdir(parents=True, exist_ok=True)
    body.write_text(notes(directory, tag, tagged=False), encoding="utf-8")
    if current is not None:
        registry.reviews.update(settings, current, title, body.read_text(encoding="utf-8"))
        return
    if settings["provider"] == "github":
        command = ["gh", "pr", "create", "--base", "dev", "--head", branch, "--title", title, "--body-file", str(body)]
        environment = {**os.environ, "GH_TOKEN": token}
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
    """Bring the Pictures of the Published Release to dev Through a Pull Request That Merges Itself."""
    tag = context.release_tag(directory)
    screenshots.check(directory / screenshots.FOLDER)
    policy.execute(directory, ["git", "add", str(screenshots.FOLDER)])
    if not policy.execute(directory, ["git", "diff", "--cached", "--name-only"], capture=True).strip():
        print(f"{tag}: the committed pictures already show this release")
        return
    # git-cliff Skips This Scope, so New Pictures Alone Never Plan Another Release.
    branch, title = f"chore/{tag}-screenshots", f"chore(release): show {tag} in the screenshots"
    commit_review(directory, settings, branch, title)
    body = f"Pictures of the published {tag}, taken by `mise run screenshots`."
    policy.execute(directory, ["gh", "pr", "create", "--base", "dev", "--head", branch, "--title", title, "--body", body])
    policy.execute(directory, ["gh", "pr", "merge", branch, "--squash", "--auto", "--delete-branch"])


def commit_review(directory: Path, settings: dict, branch: str, title: str) -> None:
    """Create the Preparation Commit Through the Provider API, Signed by the Provider."""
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
        content = base64.b64encode(path.read_bytes()).decode("ascii")
        additions.append({"path": name, "contents": content})
        actions.append({"action": "create" if status == "A" else "update", "file_path": name, "content": content, "encoding": "base64"})
    if settings["provider"] == "github":
        if registry.provider.document(settings, "git/ref/heads/" + context.quote(branch)) is None:
            registry.provider.document(settings, "git/refs", "POST", {"ref": "refs/heads/" + branch, "sha": head})
        else:
            # Refreshing the Standing Review Restarts Its Branch From dev.
            registry.provider.document(settings, "git/refs/heads/" + context.quote(branch), "PATCH", {"sha": head, "force": True})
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
        if response.get("errors"):
            raise policy.ToolError("createCommitOnBranch failed: " + json.dumps(response["errors"]))
        commit = response.get("data", {}).get("createCommitOnBranch", {}).get("commit", {})
        verified = (commit.get("signature") or {}).get("isValid")
    else:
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
    if not verified:
        raise policy.ToolError(
            "Open Release Review: preparation API commit is not verified; GitLab requires web-based commit signing enabled"
        )


# === Private Functions === #

# === Entry Point === #

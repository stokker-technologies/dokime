# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Own Release Registry Reviews Operations."""

# === Imports === #

# Standard Library Imports
import os
import re
import subprocess
from pathlib import Path

# isort: split

# Third Party Imports

# isort: split

# Local Imports
import dokime_tools.ci.review

from ... import policy
from ...process import spawn_flags
from . import provider

# Type Checking Imports

# === Public Exports === #

# === Constants === #

RELEASE_BRANCH = "release/"

# === Types === #

# === Classes === #

# === Public Functions === #


def open_releases(settings: dict) -> list[dict]:
    """The Open Release Reviews Into dev From This Repository."""
    if settings["provider"] == "github":
        repository = settings.get("repository", os.environ.get("GITHUB_REPOSITORY", ""))
        return [
            review
            for review in provider.pages(settings, "pulls?state=open&base=dev")
            if review.get("head", {}).get("ref", "").startswith(RELEASE_BRANCH + "v")
            and review.get("head", {}).get("repo", {}).get("full_name") == repository
        ]
    return [
        review
        for review in provider.pages(settings, "merge_requests?state=opened&target_branch=dev")
        if review.get("source_branch", "").startswith(RELEASE_BRANCH + "v") and review.get("source_project_id") == review.get("project_id")
    ]


def branch(settings: dict, review: dict) -> str:
    return review["head"]["ref"] if settings["provider"] == "github" else review["source_branch"]


def close(settings: dict, review: dict) -> None:
    if settings["provider"] == "github":
        provider.document(settings, f"pulls/{review['number']}", "PATCH", {"state": "closed"})
    else:
        provider.document(settings, f"merge_requests/{review['iid']}", "PUT", {"state_event": "close"})


def update(settings: dict, review: dict, title: str, body: str) -> None:
    if settings["provider"] == "github":
        provider.document(settings, f"pulls/{review['number']}", "PATCH", {"title": title, "body": body})
    else:
        provider.document(settings, f"merge_requests/{review['iid']}", "PUT", {"title": title, "description": body})


def find(settings: dict, sha: str, branch: str) -> dict | None:
    """The Merged Release Review Whose Merge Commit Is This Revision, If Any."""
    if settings["provider"] == "github":
        matches = []
        for matches_item in provider.pages(settings, f"commits/{sha}/pulls"):
            if not matches_item.get("merged_at"):
                continue
            if matches_item.get("merge_commit_sha") != sha:
                continue
            if matches_item.get("base", {}).get("ref") != "dev":
                continue
            if matches_item.get("head", {}).get("ref") != branch:
                continue
            matches.append(matches_item)

        if len(matches) > 1:
            raise policy.ToolError("Verify Release Review: the revision identifies several merged release pull requests")
        return {"head": matches[0]["head"]["sha"], "number": matches[0]["number"]} if matches else None
    matches = []
    for matches_item in provider.pages(settings, f"repository/commits/{sha}/merge_requests"):
        if matches_item.get("state") != "merged":
            continue
        if sha not in {matches_item.get("merge_commit_sha"), matches_item.get("squash_commit_sha"), matches_item.get("sha")}:
            continue
        if matches_item.get("target_branch") != "dev":
            continue
        if matches_item.get("source_branch") != branch:
            continue
        matches.append(matches_item)

    if len(matches) > 1:
        raise policy.ToolError("Verify Release Review: the revision identifies several merged release merge requests")
    return {"head": matches[0]["sha"], "number": matches[0]["iid"]} if matches else None


def validated(directory: Path, settings: dict, review: dict, sha: str) -> None:
    """The Release Review Head Passed Its Validation and Its Tree Is Exactly the Merged Tree."""
    head = review["head"]
    if settings["provider"] == "github":
        pull = provider.document(settings, f"pulls/{review['number']}")
        runs = provider.pages(settings, f"actions/workflows/ci.yml/runs?event=pull_request&head_sha={head}", "workflow_runs")
        try:
            if not isinstance(pull, dict) or pull.get("number") != review["number"] or pull.get("head", {}).get("sha") != head:
                raise ValueError("Verify Release Review: review identity or head differs")
            candidates = []
            for candidates_run in runs:
                if not dokime_tools.ci.review.github_review_run(candidates_run, pull):
                    continue
                candidates.append(candidates_run)

            def jobs_for(identifier: int) -> list[dict]:
                return provider.pages(settings, f"actions/runs/{identifier}/jobs?filter=latest", "jobs")

            def run_for(identifier: int) -> dict:
                return provider.document(settings, f"actions/runs/{identifier}")

            dokime_tools.ci.review.github_validation_run(candidates, jobs_for, run_for)
        except (KeyError, TypeError, ValueError) as error:
            raise policy.ToolError(
                f"Verify Release Review: release PR #{review['number']} head {head} has no green validation: {error}"
            ) from error
        _same_tree(directory, head, sha)
        return
    # The merge request's latest pipeline ran on its head and must have succeeded there.
    merged_review = provider.document(settings, f"merge_requests/{review['number']}")
    pipeline = merged_review.get("head_pipeline") if isinstance(merged_review, dict) else None
    if not isinstance(pipeline, dict) or pipeline.get("sha") != head or pipeline.get("status") != "success":
        raise policy.ToolError(f"Verify Release Review: release MR !{review['number']} has no green pipeline for its head {head}")
    _same_tree(directory, head, sha)


# === Private Functions === #


def _same_tree(directory: Path, head: str, merged: str) -> None:
    revisions = (head, merged)
    if any(not isinstance(revision, str) or not re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", revision) for revision in revisions):
        raise policy.ToolError("Verify Release Review: tree verification requires full commit object IDs")
    commands = [["git", "fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "origin", *revisions]]
    commands.extend(["git", "rev-parse", "--verify", revision + "^{tree}"] for revision in revisions)
    outputs = []
    for command in commands:
        try:
            output = subprocess.run(
                command,
                creationflags=spawn_flags(),
                cwd=directory,
                env={**os.environ, "GIT_TERMINAL_PROMPT": "0"},
                capture_output=True,
                text=True,
                timeout=120,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired) as error:
            raise policy.ToolError("Verify Release Review: could not fetch and resolve the reviewed and merged Git trees") from error
        if output.returncode:
            raise policy.ToolError("Verify Release Review: could not fetch and resolve the reviewed and merged Git trees")
        outputs.append(output.stdout.strip())
    trees = outputs[1:]
    if any(not re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", tree) for tree in trees):
        raise policy.ToolError("Verify Release Review: tree verification returned no valid tree object IDs")
    if trees[0] != trees[1]:
        raise policy.ToolError(
            "Verify Release Review: the merged tree differs from the validated release review head; update the review and merge again"
        )


# === Entry Point === #

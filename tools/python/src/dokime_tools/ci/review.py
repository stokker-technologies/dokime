# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"Decide When a Merged Release Review Is Tagged, and Find the Green dev Run Whose Packages It Publishes."

# === Imports === #

# Standard Library Imports
import json
import operator
import os
import re
import subprocess
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable
from pathlib import Path
from typing import Any

# Third Party Imports
# Local Imports
from dokime_tools.process import spawn_flags

# Type Checking Imports

# === Public Exports === #

# === Constants === #


OID = re.compile(r"[0-9a-f]{40}(?:[0-9a-f]{24})?")
REQUIRED = "Check / CI / Required"
VALIDATION = "CI / Validation"
RELEASE_BRANCH = re.compile(r"release/v\d+\.\d+\.\d+")

# === Types === #

# === Classes === #


# === Public Functions === #


def command(*args: str) -> str:
    return subprocess.run(args, check=True, capture_output=True, text=True, timeout=120, creationflags=spawn_flags()).stdout.strip()


def request(endpoint: str) -> Any:
    return json.loads(command("gh", "api", f"repos/{os.environ['GITHUB_REPOSITORY']}/{endpoint}"))


def pages(endpoint: str, key: str | None = None) -> list[dict]:
    values = []
    for page in range(1, 101):
        separator = "&" if "?" in endpoint else "?"
        response = request(f"{endpoint}{separator}per_page=100&page={page}")
        batch = response[key] if key else response
        if not isinstance(batch, list):
            raise TypeError("Verify Release Evidence: invalid provider page")
        values.extend(batch)
        if len(batch) < 100:
            return values
    raise ValueError("Verify Release Evidence: provider pagination limit")


def job_named(job: dict, name: str) -> bool:
    """Whether a Provider Job or Check Carries This Name, Also Behind Reusable-Workflow Caller Prefixes."""
    title = job.get("name", "")
    return title == name or title.endswith(" / " + name)


def merge_runs(sha: str) -> str:
    """The Endpoint Listing dev's Own CI Runs of a Merged Commit."""
    return f"actions/workflows/ci.yml/runs?branch=dev&event=push&head_sha={sha}"


def github_validation_run(
    runs: list[dict],
    jobs_for: Callable[[int], list[dict]],
    run_for: Callable[[int], dict],
    *,
    timeout_s: float = 1800,
    sleep: Callable[[float], None] = time.sleep,
    clock: Callable[[], float] = time.monotonic,
) -> tuple[dict, list[dict]]:
    for run in sorted(runs, key=operator.itemgetter("id"), reverse=True):
        if run.get("display_title") in ("CI / Closed Review", "CI / Draft Review"):
            continue
        # Wait for This Commit's Validation
        identifier, head = run["id"], run.get("head_sha")
        deadline = clock() + timeout_s
        while run.get("display_title") == VALIDATION and run.get("status") in (
            "queued",
            "in_progress",
            "requested",
            "waiting",
            "pending",
        ):
            remaining_s = deadline - clock()
            if remaining_s <= 0:
                raise ValueError("Verify Release Evidence: release validation is still pending; rerun Release after CI succeeds")
            print(f"Waiting For Release Validation Run {identifier}", flush=True)
            sleep(min(10, remaining_s))
            run = run_for(identifier)
            if run.get("id") != identifier or run.get("head_sha") != head:
                raise ValueError("Verify Release Evidence: release run identity changed; rerun Release for the exact merged commit")

        # Require Green Validation and Jobs
        if run.get("display_title") != VALIDATION or run.get("status") != "completed" or run.get("conclusion") != "success":
            raise ValueError("Verify Release Evidence: release run is not green validation")
        jobs = jobs_for(run["id"])
        gates = [job for job in jobs if job_named(job, REQUIRED)]

        if len(gates) != 1 or gates[0].get("conclusion") != "success":
            raise ValueError("Verify Release Evidence: release required gate is not green")
        if not jobs or any(job.get("conclusion") not in ("success", "skipped") for job in jobs):
            raise ValueError("Verify Release Evidence: release jobs are not green")
        return run, jobs
    raise ValueError("Verify Release Evidence: merged commit has no validation run")


def github_merged_reviews(sha: str) -> list[dict]:
    selected_items = []
    for selected_review in pages(f"commits/{sha}/pulls"):
        if not selected_review.get("merged_at"):
            continue
        if selected_review.get("merge_commit_sha") != sha:
            continue
        if selected_review.get("base", {}).get("ref") != "dev":
            continue
        selected_items.append(selected_review)
    return selected_items


def release_merge(sha: str) -> bool:
    """Whether a dev Push Merged a Release Review: Its Branch Decides, Since a Title Can Be Edited While Merging."""
    for attempt in range(6):
        # GitHub Can Take a Moment to Link a New Commit to Its Pull Request.
        if attempt:
            time.sleep(10)
        if reviews := github_merged_reviews(sha):
            return any(
                RELEASE_BRANCH.fullmatch(review["head"]["ref"])
                and (review["head"].get("repo") or {}).get("full_name") == os.environ["GITHUB_REPOSITORY"]
                for review in reviews
            )
    raise ValueError(f"Plan CI Impact: GitHub names no merged pull request for {sha}; run this job again")


def github_release_mode() -> dict[str, str]:
    sha = command("git", "rev-parse", "HEAD")
    if sha != os.environ["GITHUB_SHA"]:
        raise ValueError("Verify Release Evidence: release decision checkout differs from event revision")
    event = os.environ["GITHUB_EVENT_NAME"]
    completion = (
        json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))["workflow_run"] if event == "workflow_run" else {}
    )
    # dev's Own Green Validation Refreshes the Standing Release Review; a Dispatch Refreshes It on Demand.
    refresh = event == "workflow_dispatch" or (
        completion.get("event") == "push"
        and completion.get("head_sha") == sha
        and completion.get("display_title") == VALIDATION
        and completion.get("conclusion") == "success"
    )
    fallback = {"mode": "prepare" if refresh else "skip", "sha": ""}
    version = tomllib.loads(Path("tools/project.toml").read_text(encoding="utf-8"))["version"]["value"]
    tag = f"v{version}"
    if command("git", "ls-remote", "--tags", "origin", f"refs/tags/{tag}"):
        return fallback
    repository = os.environ["GITHUB_REPOSITORY"]
    head = urllib.parse.quote(f"{repository.split('/')[0]}:release/{tag}", safe="")
    reviews = []
    for reviews_review in pages(f"pulls?state=closed&base=dev&head={head}"):
        if not reviews_review.get("merged_at"):
            continue
        if reviews_review.get("base", {}).get("ref") != "dev":
            continue
        if reviews_review.get("head", {}).get("ref") != f"release/{tag}":
            continue
        if not all(reviews_review.get(side, {}).get("repo", {}).get("full_name") == repository for side in ("base", "head")):
            continue
        reviews.append(reviews_review)

    if not reviews:
        return fallback
    review = max(reviews, key=operator.itemgetter("merged_at"))
    target = review.get("merge_commit_sha", "")
    if OID.fullmatch(target) is None:
        return fallback
    try:
        command("git", "merge-base", "--is-ancestor", target, sha)
    except subprocess.CalledProcessError:
        return fallback
    target_version = tomllib.loads(command("git", "show", f"{target}:tools/project.toml"))["version"]["value"]
    if target_version != version:
        return fallback
    # dev Validates the Merged Commit in Full, and Only Its Success Tags It.
    runs = [run for run in pages(merge_runs(target), "workflow_runs") if run.get("display_title") == VALIDATION]
    if any(run.get("status") == "completed" and run.get("conclusion") == "success" for run in runs):
        return {"mode": "tag", "sha": target}
    if any(run.get("status") != "completed" for run in runs):
        # Its Completion Starts Release Again, So Preparing Now Would Open a Second Release Review.
        print(f"{tag} validation is still running; wait for it", flush=True)
        return {"mode": "skip", "sha": ""}
    # A Release Whose Validation Failed Is Never Tagged; the Next Green dev Commit Prepares Its Version Again.
    return fallback


def lookup(sha: str = "HEAD") -> dict[str, str]:
    """The Green dev Run of a Merged Release Review, Whose Packages the Release Publishes."""
    sha = command("git", "rev-parse", sha)
    reviews = github_merged_reviews(sha)
    if len(reviews) != 1 or RELEASE_BRANCH.fullmatch(reviews[0]["head"]["ref"]) is None:
        raise ValueError("Verify Release Evidence: the commit is not one merged release review")
    if os.environ.get("GITHUB_REF", "").startswith("refs/tags/") and os.environ.get("GITHUB_REF_PROTECTED") != "true":
        raise ValueError("Verify Release Evidence: release tag must be protected")

    run, _ = github_validation_run(
        pages(merge_runs(sha), "workflow_runs"),
        lambda identifier: pages(f"actions/runs/{identifier}/jobs?filter=latest", "jobs"),
        lambda identifier: request(f"actions/runs/{identifier}"),
    )
    artifacts = pages(f"actions/runs/{run['id']}/artifacts", "artifacts")
    for name in json.loads(os.environ["REVIEW_ARTIFACTS"]):
        matches = [artifact for artifact in artifacts if artifact.get("name") == name]
        if len(matches) != 1 or matches[0].get("expired") is not False:
            raise ValueError(f"Verify Release Evidence: release artifact unavailable: {name}")
    return {"nightly_run": nightly_run(sha), "review_run": str(run["id"]), "review_profile": "release"}


def nightly_run(sha: str) -> str:
    """The Newest Finished Nightly With Results for the Released Commit, Else for dev; a Release Reuses Them."""
    for query in (f"head_sha={sha}", "branch=dev"):
        runs = pages(f"actions/workflows/nightly.yml/runs?{query}&status=completed", "workflow_runs")
        for run in sorted(runs, key=lambda run: int(run["id"]), reverse=True):
            artifacts = pages(f"actions/runs/{run['id']}/artifacts", "artifacts")
            if any(artifact.get("name", "").startswith("results-") and artifact.get("expired") is False for artifact in artifacts):
                return str(run["id"])
    return ""


# === Private Functions === #

# === Entry Point === #


def main() -> None:
    print("::group::Review / Release", flush=True)
    try:
        result = lookup()
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8", newline="\n") as stream:
            stream.write("".join(f"{key}={value}\n" for key, value in result.items()))
        print(f"review_run={result['review_run']}")
    finally:
        print("::endgroup::", flush=True)


if __name__ == "__main__":
    main()

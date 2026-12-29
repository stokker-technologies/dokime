# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Plan Event-Eligible CI Jobs from Complete Git Diffs."""

# === Imports === #

# Standard Library Imports
import argparse
import json
import os
import re
import subprocess
from collections.abc import Iterable, Mapping
from pathlib import Path, PurePosixPath
from typing import Any

# Third Party Imports
# Local Imports
from ..process import spawn_flags
from .matrices import CHECKS, SDK_LANGUAGES, TESTS

# Type Checking Imports


# === Public Exports === #

# === Constants === #

JOBS = (
    "check",
    "build_product",
    "build_tests",
    "bench_micro",
    "build_python",
    "build_docs",
    "check_generated",
    "test",
    "package",
    "rehearsal",
)
# A Push To dev Also Counts Micro Instructions, Which Becomes The Baseline Pull Requests Gate Against.
# dev Pushes Run Every Job Whose Caches Reviews Restore, Since Only dev May Write Them.
# They Also Run the Tests, Since Merging a Review Cancels Its Own Run.
DEVELOPMENT = {"check", "build_product", "build_tests", "build_python", "build_docs", "bench_micro", "test"}
CLASSES = {"docs", "rust", "rust_tests", "fixtures", "python", "csharp", "cpp", "package", "all"}
# Matrix Languages CI Runs; Rows of SDKs Outside SDK_LANGUAGES Are Never Selected.
LANGUAGES = frozenset({"repository", *SDK_LANGUAGES})
NATIVE_SDKS = frozenset({"csharp", "cpp"})
# Runs on dev Whose Success Validates Their Commit; a Fork's Review From a Branch Named dev Is Not One of Them.
VALIDATING = frozenset({"push", "schedule", "workflow_dispatch"})
# The Squash Title of a Release Review, Which ci.yml Also Matches to Build With the Release Profile.
RELEASE = "chore(release): prepare v"
# Consumers Name Every Required Artifact Producer, Including Optional Test Inputs.
PRODUCERS = {
    "check_generated": {"build_python"},
    "package": {"build_product", "build_python"},
    "rehearsal": {"package", "build_docs"},
}

# === Types === #

# === Classes === #

# === Public Functions === #


def classify(paths: Iterable[str] | None) -> frozenset[str]:
    """Classify Both Rename Sides and Deleted Paths Without Reading the Filesystem."""
    if paths is None:
        return frozenset({"all"})
    classes: set[str] = set()
    for path in paths:
        parts = PurePosixPath(path).parts
        if not path or path.startswith("/") or "\\" in path or any(part in {".", ".."} for part in parts):
            return frozenset({"all"})
        if path.startswith("assets/organization/"):
            classes.update({"rust", "docs"})
        elif (
            path.startswith(("branding/", "docs/", "openspec/", "sites/", "tools/python/src/dokime_tools/docs/"))
            or path.lower().endswith((".md", ".mdx"))
            or path
            in {
                "package.json",
                "pnpm-workspace.yaml",
                "pnpm-lock.yaml",
                "biome.json",
                "tools/python/src/dokime_tools/ci/impact.py",
                "tools/python/tests/integration/test_ci_impact.py",
                ".github/workflows/validate-build-docs.yml",
            }
        ):
            classes.add("docs")
        elif (
            path.startswith((".github/", "proto/", "protocol/", "tools/"))
            or path
            in {
                "mise.toml",
                "mise.lock",
                "Cargo.toml",
                "Cargo.lock",
                "pyproject.toml",
                "uv.lock",
                "rust-toolchain",
                "rust-toolchain.toml",
                "buf.yaml",
                "buf.lock",
                "buf.gen.yaml",
            }
            or "descriptor" in path
        ):
            classes.add("all")
        elif path.startswith("sdk/python/"):
            classes.add("python")
        elif path.startswith("sdk/csharp/"):
            classes.add("csharp")
        elif path.startswith(("sdk/cpp/", "sdk/tests/fixtures/cpp/")):
            classes.add("cpp")
        elif path.startswith("sdk/tests/fixtures/csharp/"):
            classes.add("csharp")
        elif path.startswith("sdk/tests/fixtures/python/"):
            classes.add("python")
        elif path.startswith("sdk/rust/tests/fixtures/"):
            classes.add("fixtures")
        elif path.startswith(("crates/", "plugins/", "sdk/rust/", "sdk/tests/fixtures/rust/")):
            classes.add(
                "rust_tests" if ("/tests/" in path or "/benches/" in path) and not path.endswith(("Cargo.lock", "Cargo.toml")) else "rust"
            )
        elif path.startswith(("packaging/", "installers/")) or path in {"LICENSE", "LICENSE-APACHE", "LICENSE-MIT"}:
            classes.add("package")
        else:
            classes.add("all")
    return frozenset(classes or {"all"})


def plan(classes: frozenset[str], event: str) -> dict[str, Any]:
    """Union Consumers, Close Artifact Dependencies, Then Apply Event Policy."""
    if event not in {"review", "push", "release", "nightly", "full", "draft", "closed"}:
        raise ValueError("Plan CI Impact: Choose a Supported Event")
    documentation_only = classes == frozenset({"docs"})
    complete_event = event in {"release", "nightly", "full"}
    unknown = "all" in classes or not classes or not classes <= CLASSES
    full = unknown or complete_event and (event == "full" or not documentation_only)
    languages = set(LANGUAGES) if full else {"repository"}
    selected: set[str] = set(JOBS) if full else set()
    if "docs" in classes:
        selected.add("build_docs")
    if "rust" in classes:
        # The C# and C++ SDKs Build Only From proto/ and Their Own Sources, So Host Changes Leave Them Out of Reviews.
        languages.update(LANGUAGES if event == "push" else LANGUAGES - NATIVE_SDKS)
        selected.update(JOBS)
    if "rust_tests" in classes:
        languages.add("rust")
        selected.update({"check", "test", "bench_micro"})
    if "fixtures" in classes:
        languages.update(LANGUAGES)
        selected.update({"check", "test"})
    if "python" in classes:
        languages.update({"python", "rust"})
        selected.update({"check", "build_python", "check_generated", "test", "build_docs", "package"})
    for language in classes & {"csharp", "cpp"}:
        languages.add(language)
        selected.update({"check", "build_python", "check_generated", "build_docs"})
    if "package" in classes:
        selected.update({"check", "package"})

    languages &= LANGUAGES
    checks = [dict(row) for row in CHECKS if row["language"] in languages]
    tests = [dict(row) for row in TESTS if row["language"] in languages and (event != "nightly" or row.get("nightly", True))]
    # GitHub Rejects an Empty Matrix, So Changes to Unshipped SDKs Alone Select No Tests.
    if not tests:
        selected.discard("test")
    # Matrix Archives Are The Consumer's Artifact Contract.
    if "test" in selected:
        for row in tests:
            for archive in json.loads(row["archives"]):
                if "build-tests-" in archive:
                    selected.add("build_tests")
                if "build-product-python" in archive:
                    selected.add("build_python")
                if "build-cli-" in archive:
                    selected.add("build_product")
    if event != "release":
        # Only a Merged Release Review Rehearses Publication, Right Before Its Tag.
        selected.discard("rehearsal")
    while True:
        expanded = selected | set().union(*(PRODUCERS.get(job, set()) for job in selected))
        if expanded == selected:
            break
        selected = expanded
    if event == "push":
        selected &= DEVELOPMENT
    if event in {"draft", "closed"}:
        selected.clear()
    return {
        **{job: job in selected for job in JOBS},
        "product": bool(selected - {"build_docs"}),
        "selected": sorted(selected),
        "skipped": sorted(set(JOBS) - selected),
        "sdks": sorted(languages & NATIVE_SDKS),
        "check_matrix": {"include": checks},
        "test_matrix": {"include": tests},
    }


def diff_paths(data: bytes) -> list[str]:
    """Decode Git's NUL-Delimited Name-Status Format, Rejecting Partial Records."""
    if not data or not data.endswith(b"\0"):
        raise ValueError("Plan CI Impact: Diff Is Missing or Truncated; Select Every Job")
    fields = data[:-1].decode("utf-8").split("\0")
    paths = []
    index = 0
    while index < len(fields):
        status = fields[index]
        if re.fullmatch(r"[ACDMRTUXB][0-9]*", status) is None:
            raise ValueError("Plan CI Impact: Invalid Diff Status; Select Every Job")
        count = 2 if status.startswith(("R", "C")) else 1
        names = fields[index + 1 : index + 1 + count]
        if len(names) != count or not all(names):
            raise ValueError("Plan CI Impact: Partial Diff Record; Select Every Job")
        paths.extend(names)
        index += count + 1
    return paths


def changed_paths(event: Mapping[str, Any], name: str, directory: Path) -> list[str] | None:
    """Use Merge-Base to PR Head or Push Before to After; Fail Open on Diff Errors."""
    try:
        if name == "pull_request":
            base = event["pull_request"]["base"]["sha"]
            head = event["pull_request"]["head"]["sha"]
        elif name == "push":
            base, head = event["before"], event["after"]
        else:
            return None
        for revision in (base, head):
            if not isinstance(revision, str) or re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", revision) is None or set(revision) == {"0"}:
                return None
            _git(directory, "cat-file", "-e", revision + "^{commit}")
        if name == "pull_request":
            base = _git(directory, "merge-base", base, head).decode("ascii").strip()
        data = _git(directory, "diff", "--no-ext-diff", "--no-textconv", "--name-status", "-z", "--find-renames", base, head, "--")
        return diff_paths(data)
    except (KeyError, TypeError, OSError, UnicodeError, ValueError, subprocess.CalledProcessError) as error:
        print(f"Plan CI Impact: Complete Comparison Unavailable; Selecting Every Eligible Job ({error})")
        return None


def validated_base(event: Mapping[str, Any], directory: Path) -> str | None:
    """Find the Nearest Ancestor of a dev Push Whose dev Run Succeeded; None Selects Every Eligible Job.

    A Newer Push Cancels the Older Run, so the Previous Commit May Never Have Been Validated. Each Successful Run Covered
    Everything Since the One Before It, so Comparing Against the Last One Leaves No Commit Behind.
    """
    # Imported Here, Since Only a dev Push Reads the Provider.
    from .review import request

    try:
        runs = request("actions/workflows/ci.yml/runs?branch=dev&status=success&per_page=100")["workflow_runs"]
        validated = {run["head_sha"] for run in runs if run["event"] in VALIDATING and run["conclusion"] == "success"}
        ancestors = _git(directory, "rev-list", "--first-parent", event["after"] + "^", "--").decode("ascii").split()
    except (KeyError, TypeError, OSError, UnicodeError, ValueError, subprocess.SubprocessError) as error:
        print(f"Plan CI Impact: Last Validated Commit Unavailable; Selecting Every Eligible Job ({error})")
        return None
    base = next((commit for commit in ancestors if commit in validated), None)
    print(
        f"Plan CI Impact: Last Validated Commit Is {base}" if base else "Plan CI Impact: No Validated Commit; Selecting Every Eligible Job"
    )
    return base


def main(arguments: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", choices=("review", "push", "release", "nightly", "full", "draft", "closed"))
    parser.add_argument("--base", help="Compare Nightly Against the Published Product Tag Revision")
    options = parser.parse_args(arguments)
    event = {}
    if event_path := os.environ.get("GITHUB_EVENT_PATH"):
        try:
            event = json.loads(Path(event_path).read_text(encoding="utf-8"))
            if not isinstance(event, dict):
                event = {}
        except (OSError, ValueError):
            pass
    name = os.environ.get("GITHUB_EVENT_NAME", "")
    selected_event = options.event or _event(name, event)
    if selected_event == "push":
        event = {**event, "before": validated_base(event, Path.cwd())}
    paths = changed_paths(event, name, Path.cwd()) if selected_event in {"review", "push"} else None
    if selected_event == "nightly" and options.base:
        paths = changed_paths({"before": options.base, "after": os.environ.get("GITHUB_SHA")}, "push", Path.cwd())
    result = plan(classify(paths), selected_event)
    print(json.dumps({key: result[key] for key in ("selected", "skipped")}, sort_keys=True))
    if destination := os.environ.get("GITHUB_OUTPUT"):
        output = "".join(f"{key}={json.dumps(value, separators=(',', ':'))}\n" for key, value in result.items())
        destination = Path(destination)
        previous = destination.read_text(encoding="utf-8") if destination.exists() else ""
        destination.write_text(previous + output, encoding="utf-8", newline="\n")
    return 0


# === Private Functions === #


def _git(directory: Path, *arguments: str) -> bytes:
    result = subprocess.run(["git", *arguments], cwd=directory, check=True, capture_output=True, creationflags=spawn_flags())
    return result.stdout


def _event(name: str, event: Mapping[str, Any]) -> str:
    if name == "push":
        commit = event.get("head_commit")
        merged = isinstance(commit, Mapping) and str(commit.get("message", "")).startswith(RELEASE)
        return "release" if merged else "push"
    if name == "pull_request":
        if event.get("action") == "closed":
            return "closed"
        pull = event.get("pull_request", {})
        if not isinstance(pull, Mapping):
            return "review"
        if pull.get("draft"):
            return "draft"
        head = pull.get("head", {})
        if isinstance(head, Mapping) and str(head.get("ref", "")).startswith("release/v"):
            # It Holds Only the Version and Changelog; dev Validates the Merge in Full Before Tagging It.
            return "draft"
        return "review"
    return "full"


# === Entry Point === #

if __name__ == "__main__":
    raise SystemExit(main())

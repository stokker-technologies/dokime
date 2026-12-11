# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Prove Standing Release Review Refreshes and Green Review Evidence."""

# === Imports === #

# Standard Library Imports
import os
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

# isort: split

# Third Party Imports

# isort: split

# Local Imports
import dokime_tools.ci.review
from dokime_tools.release import registry, review

from .environment import isolate_environment

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class ReleaseReviewsTests(unittest.TestCase):
    def refresh(self, reviews: list[dict]) -> tuple[list, Mock]:
        settings = {"provider": "github", "repository": "stokker-technologies/dokime"}
        calls: list = []
        with (
            patch.dict(os.environ, {"RELEASE_TOKEN": "release"}),
            patch.object(review.context, "continuous_integration", return_value=True),
            patch.object(review.context, "release_tag", return_value="v0.1.4"),
            patch.object(review.version, "run"),
            patch.object(review.policy, "execute"),
            patch.object(review, "commit_review", side_effect=lambda *args: calls.append(("commit", args[2]))),
            patch.object(review.policy, "inside", return_value=Mock()),
            patch.object(review, "notes", return_value="Release Notes"),
            patch.object(registry.reviews, "open_releases", return_value=reviews),
            patch.object(registry.reviews, "close", side_effect=lambda settings, item: calls.append(("close", item["number"]))),
            patch.object(registry.provider, "delete_branch", side_effect=lambda settings, name: calls.append(("delete", name))),
            patch.object(registry.reviews, "update", side_effect=lambda settings, item, *args: calls.append(("update", item["number"]))),
            patch.object(review.subprocess, "run", return_value=Mock(returncode=0)) as opened,
        ):
            review.review(Path.cwd(), settings)
        return calls, opened

    def test_standing_review_is_refreshed_in_place_and_never_merged_automatically(self) -> None:
        calls, opened = self.refresh([{"number": 7, "head": {"ref": "release/v0.1.4"}}])
        self.assertEqual(calls, [("commit", "release/v0.1.4"), ("update", 7)])
        opened.assert_not_called()

    def test_a_newer_version_supersedes_the_standing_review(self) -> None:
        calls, opened = self.refresh([{"number": 6, "head": {"ref": "release/v0.1.3"}}])
        self.assertEqual(calls, [("close", 6), ("delete", "release/v0.1.3"), ("commit", "release/v0.1.4")])
        self.assertEqual(opened.call_args.args[0][:3], ["gh", "pr", "create"])

    def test_open_releases_keep_only_this_repositorys_release_reviews(self) -> None:
        settings = {"provider": "github", "repository": "stokker-technologies/dokime"}
        own = {"head": {"ref": "release/v0.1.4", "repo": {"full_name": "stokker-technologies/dokime"}}}
        others = [
            {"head": {"ref": "feat/x", "repo": {"full_name": "stokker-technologies/dokime"}}},
            {"head": {"ref": "release/v0.1.4", "repo": {"full_name": "fork/dokime"}}},
        ]
        with patch.object(registry.provider, "pages", return_value=[own, *others]) as pages:
            self.assertEqual(registry.reviews.open_releases(settings), [own])
        pages.assert_called_once_with(settings, "pulls?state=open&base=dev")

    def test_pending_success(self) -> None:
        pending = {"id": 9, "head_sha": "a" * 40, "display_title": "CI / Validation", "status": "in_progress", "conclusion": None}
        completed = {**pending, "status": "completed", "conclusion": "success"}
        jobs = [{"name": "Check / CI / Required", "conclusion": "success"}]
        jobs_for = Mock(return_value=jobs)
        run_for = Mock(return_value=completed)
        sleep = Mock()
        result = dokime_tools.ci.review.github_validation_run([pending], jobs_for, run_for, sleep=sleep, clock=lambda: 0)
        self.assertEqual(result, (completed, jobs))
        run_for.assert_called_once_with(9)
        jobs_for.assert_called_once_with(9)
        sleep.assert_called_once()

    def test_pending_failure(self) -> None:
        pending = {"id": 9, "head_sha": "a" * 40, "display_title": "CI / Validation", "status": "in_progress", "conclusion": None}
        older = {**pending, "id": 8, "status": "completed", "conclusion": "success"}
        completed = {**pending, "status": "completed", "conclusion": "failure"}
        jobs_for = Mock()
        run_for = Mock(return_value=completed)
        with self.assertRaisesRegex(ValueError, "review run is not green validation"):
            dokime_tools.ci.review.github_validation_run([older, pending], jobs_for, run_for, sleep=Mock(), clock=lambda: 0)
        run_for.assert_called_once_with(9)
        jobs_for.assert_not_called()

    def test_pending_timeout(self) -> None:
        pending = {"id": 9, "head_sha": "a" * 40, "display_title": "CI / Validation", "status": "queued"}
        jobs_for, run_for, sleep = Mock(), Mock(), Mock()
        times = iter([0, 1800])
        with self.assertRaisesRegex(ValueError, "rerun Release after CI succeeds"):
            dokime_tools.ci.review.github_validation_run([pending], jobs_for, run_for, sleep=sleep, clock=lambda: next(times))
        sleep.assert_not_called()
        run_for.assert_not_called()
        jobs_for.assert_not_called()

    def test_evidence_identity(self) -> None:
        pending = {"id": 9, "head_sha": "a" * 40, "display_title": "CI / Validation", "status": "in_progress"}
        jobs_for = Mock()
        for changed in ({"id": 10}, {"head_sha": "b" * 40}):
            with self.subTest(changed=changed), self.assertRaisesRegex(ValueError, "review run identity changed"):
                dokime_tools.ci.review.github_validation_run(
                    [pending], jobs_for, Mock(return_value={**pending, **changed}), sleep=Mock(), clock=lambda: 0
                )
        jobs_for.assert_not_called()


# === Public Functions === #


def setUpModule() -> None:
    isolate_environment()


# === Private Functions === #

# === Entry Point === #

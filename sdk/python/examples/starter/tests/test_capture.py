# ***
#
# Starter Project
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Run the Capture Suite in a Throwaway Dokime."""

# === Imports === #

# Standard Library Imports
import unittest

# Third Party Imports
from dokime_sdk import ResultStatus
from dokime_sdk.testing import host

# Local Imports
from starter_project.plugin import ExamplePlugin
from starter_project.plugin.suites.capture.confirmation import Confirmation, ConfirmationTestTemplate

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class CaptureSuite(unittest.IsolatedAsyncioTestCase):
    async def test_the_answer_decides_the_result(self) -> None:
        async with host() as client:
            await client.plugins.register(ExamplePlugin())
            accepted = await client.run(ConfirmationTestTemplate, answers={"Continue?": "Yes"})
            refused = await client.run(ConfirmationTestTemplate, answers={"Continue?": "No"})
        self.assertEqual(accepted.outcome.status, ResultStatus.PASSED)
        self.assertEqual(refused.outcome.status, ResultStatus.FAILED)
        self.assertEqual(refused.records(Confirmation).last(), Confirmation(confirmed=False))


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    unittest.main()

# ***
#
# Starter Project
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Check the Plugin Description Without Starting a Host."""

# === Imports === #

# Standard Library Imports
import unittest

# Third Party Imports
from google.protobuf.descriptor_pool import Default
from google.protobuf.json_format import MessageToDict
from google.protobuf.message_factory import GetMessageClass

# Local Imports
from starter_project.plugin import ExamplePlugin

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class PluginDescription(unittest.TestCase):
    def test_declared_capture_and_echo(self) -> None:
        # Construct the Plugin and Inspect Its Fixed Description.
        plugin = ExamplePlugin()
        description = plugin.declarations()
        operations = {item.id for item in description.operations}
        self.assertLessEqual(
            {
                "starter_project.echo",
                "starter_project.initialize",
                "starter_project.finalize",
                "starter_project.capture.confirmation.materialize",
                "starter_project.capture.confirmation.cleanup",
                "starter_project.capture.confirmation.confirm",
                "starter_project.capture.confirmation.confirmed",
            },
            operations,
        )

        # The Echo Request and Reply Are Declared in Code Under the Dokime Package.
        echo = next(item for item in description.operations if item.id == "starter_project.echo")
        self.assertEqual((echo.request, echo.response), ("dokime.user.Echo", "dokime.user.Echoed"))

        # Decode the Suite Section With Its Own Published Descriptor Set.
        pool = Default()
        suites = []
        for section in description.sections:
            descriptor = pool.FindMessageTypeByName(section.type)
            value = GetMessageClass(descriptor).FromString(section.payload)
            if "suites" in descriptor.fields_by_name:
                suites.extend(MessageToDict(value)["suites"])
        self.assertIn("starter_project.capture", [suite["metadata"]["identifier"] for suite in suites])
        self.assertIn(
            "starter_project.capture.confirmation",
            [template["metadata"]["identifier"] for suite in suites for template in suite["templates"]],
        )
        self.assertIn(
            ("starter_project.capture.confirmation.confirm", "starter_project.capture.confirmation.confirm"),
            [
                (step["metadata"]["identifier"], step["operation"])
                for suite in suites
                for template in suite["templates"]
                for step in template["steps"]
            ],
        )
        self.assertIn("starter_project.temperature", [item.id for item in description.streams])


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    unittest.main()

# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Templates Reference Existing Qualified Streams Without Registering Producers."""

# === Imports === #

# Standard Library Imports
import unittest

# Third Party Imports
# Local Imports
from dokime_sdk import Plugin, Suite
from dokime_sdk.templates import Document, Field, Section, Stream, TestTemplate, TimeSeries

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #


class System(Stream):
    identifier = "peer_fixture.system"
    load: Field[float] = Field("System Load")


Local = System.named("Local", identifier="capture_fixture.system")


class Check(TestTemplate):
    streams = (System, Local, System)
    execution_document = Document("Evidence", sections=[Section("System", cards=[TimeSeries(y=System.load)])])


class CaptureSuite(Suite):
    templates = (Check,)


class CapturePlugin(Plugin):
    version = "1.0.0"
    suites = (CaptureSuite,)


class StreamsTests(unittest.TestCase):
    def test_streams_preserve_identifiers_and_documents_without_producers(self) -> None:
        plugin = CapturePlugin()
        template = plugin._suites[0].templates[0]
        self.assertEqual(template.resolve(System), "peer_fixture.system")
        self.assertEqual(template.resolve(Local), "capture_fixture.system")
        self.assertEqual(list(template.build({}).message.streams), ["peer_fixture.system", "capture_fixture.system"])
        self.assertEqual(len(plugin.declarations().streams), 0)
        plot = template.definition().execution_document.sections[0].cards[0].plot
        self.assertEqual(plot.traces[0].y.stream.identifier, "peer_fixture.system")
        self.assertEqual(plot.traces[0].y.stream.field, "load")
        self.assertRaises(ValueError, template.resolve, System.named("Unlisted", identifier="unlisted.system"))

    def test_streams_require_explicit_qualified_identifiers(self) -> None:
        for identifier in ("", "peer..system", "Peer.system"):
            self.assertRaises(ValueError, System.named, "Invalid", identifier=identifier)

        # A Local Name Belongs to a Stream This Plugin Writes, and Nothing Here Writes This One.
        class InvalidCheck(TestTemplate):
            streams = (System.named("Invalid", identifier="system"),)

        class InvalidSuite(Suite):
            templates = (InvalidCheck,)

        class InvalidPlugin(Plugin):
            version = "1.0.0"
            suites = (InvalidSuite,)

        self.assertRaises(ValueError, InvalidPlugin)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

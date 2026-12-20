# SPDX-License-Identifier: Apache-2.0

"""Typed Parameters Classes Bind Once and Use the Host's Existing Constraint Contract."""

# === Imports === #

# Standard Library Imports
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

# Third Party Imports
from harmos import FileReference, plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

# Local Imports
from dokime_sdk import Plugin, Suite, _inputs
from dokime_sdk._generated.proto.model.v1.scalar_pb2 import FILE_SOURCE_DEFAULT, FileValue, Value
from dokime_sdk._generated.proto.model.v1.suites_pb2 import Suites
from dokime_sdk._values import decode, encode
from dokime_sdk.templates import Context, Parameter, Parameters, TestTemplate

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class RadioParameters(Parameters):
    channel = Parameter.integer("Wi-Fi Channel", choices=(1, 6, 11), default=6)
    country = Parameter.text("Country Code", choices=("CH", "DE"))
    power = Parameter.number("Power", min=0.0, max=10.0, default=5.0)
    enabled = Parameter.flag("Enabled", default=False)
    channels = Parameter.list("Channels", int, default=[1, 6], min_items=1, max_items=3)
    count = Parameter.unsigned_integer("Count", default=2**64 - 1)
    loads = Parameter.sweep("Loads", (1.0, 2.0))


class OutdoorParameters(RadioParameters):
    power = Parameter.number("Outdoor Power", min=0.0, max=20.0, default=15.0)


class RadioTemplate(TestTemplate):
    parameters = RadioParameters


class RadioSuite(Suite):
    templates = (RadioTemplate,)


class RadioPlugin(Plugin):
    version = "1.0.0"
    suites = (RadioSuite,)


class ParameterTests(TestCase):
    def test_project_assets_are_strictly_inside_the_project(self) -> None:
        class Project(Parameters):
            project = Parameter.file("Project File", default="assets/project.XML")
            extra = Parameter.file("Extra", required=False)

        class Open(TestTemplate):
            parameters = Project

        class Projects(Suite):
            templates = (Open,)

        class Inputs(Plugin):
            version = "1.0.0"
            suites = (Projects,)

        with TemporaryDirectory() as directory, patch.dict(os.environ, DOKIME_PLUGIN_ROOT=directory):
            root = Path(directory).resolve()
            assets = root / "assets"
            assets.mkdir()
            (assets / "project.XML").write_bytes(b"<project/>")
            section = next(item for item in Inputs().declarations().sections if item.type == Suites.DESCRIPTOR.full_name)
            suite = Suites.FromString(section.payload)
            project, extra = suite.suites[0].templates[0].parameters
            self.assertTrue(project.required)
            self.assertFalse(extra.required)
            self.assertEqual(project.expression.literal.file.media_type, "application/xml")
            # Model a Junction to the Project Without Requiring Symlink Privileges.
            private = root / "project.XML"
            private.write_bytes(b"private")
            with patch.object(Path, "resolve", side_effect=[root, root, private]), self.assertRaisesRegex(ValueError, "project"):
                _inputs._asset(Project, "assets/project.XML")

    def test_materialization_preserves_the_input_without_exposing_a_local_path(self) -> None:
        class Project(Parameters):
            project = Parameter.file("Project File", required=False)

        self.assertIsNone(Project().project)
        reference = FileReference(sha256=b"x" * 32, length=4)
        wire = Value(file=FileValue(name="project.xml", sha256=reference.sha256, size_bytes=4, source=FILE_SOURCE_DEFAULT, file=reference))
        file = Project({"project": decode(wire)}).project
        assert file is not None
        self.assertEqual((file.name, file.digest), ("project.xml", reference.sha256.hex()))
        self.assertEqual(encode(file), wire)
        self.assertRaises(AttributeError, setattr, file, "name", "changed")
        with self.assertRaisesRegex(ValueError, "Execution Handler"):
            _ = file.path

    def test_attributes_freeze_constraints_in_the_host_template_contract(self) -> None:
        owner = RadioPlugin()
        parameters = {value.metadata.identifier: value for value in owner._suites[0].templates[0].definition().parameters}
        self.assertEqual([value.integer for value in parameters["channel"].choices], [1, 6, 11])
        self.assertEqual(parameters["channel"].expression.literal.integer, 6)
        self.assertEqual([value.text for value in parameters["country"].choices], ["CH", "DE"])
        self.assertEqual((parameters["power"].min, parameters["power"].max), (0.0, 10.0))
        self.assertEqual(parameters["power"].expression.literal.number, 5.0)
        self.assertTrue(parameters["enabled"].expression.literal.HasField("boolean"))
        self.assertEqual(parameters["count"].expression.literal.unsigned_integer, 2**64 - 1)
        self.assertEqual((parameters["channels"].min_items, parameters["channels"].max_items), (1, 3))
        self.assertEqual([value.integer for value in parameters["channels"].expression.literal.list.values], [1, 6])
        self.assertTrue(parameters["loads"].expansion.cartesian)
        parameters["channel"].ClearField("choices")
        self.assertEqual(len(RadioParameters.channel._definition().choices), 3)

    def test_context_returns_typed_values_and_rejects_foreign_classes(self) -> None:
        owner = RadioPlugin()
        transport = plugin.Context(Request(scope="execution", attempt=1), owner.identifier, {})
        context = Context(transport, owner, {"channel": 11, "country": "CH", "power": 1.5, "enabled": False}, owner._suites[0].templates[0])
        values = context.parameters(RadioParameters)
        self.assertEqual((values.channel, values.country, values.power), (11, "CH", 1.5))
        self.assertIs(values.enabled, False)
        self.assertRaises(AttributeError, setattr, values, "channel", 6)
        self.assertRaisesRegex(ValueError, "parameters Class", context.parameters, OutdoorParameters)

    def test_subclasses_inherit_fields_and_override_them_in_place(self) -> None:
        self.assertEqual(list(OutdoorParameters._fields()), list(RadioParameters._fields()))
        self.assertEqual(OutdoorParameters._fields()["power"]._definition().max, 20.0)
        self.assertEqual(OutdoorParameters({"power": 12.5, "channel": 6}).power, 12.5)
        self.assertRaises(TypeError, getattr, OutdoorParameters({"channel": True}), "channel")

    def test_declarations_reject_ambiguous_types_and_constraints(self) -> None:
        self.assertRaises(TypeError, Parameter.integer, "Channel", choices=(True,))
        self.assertRaises(ValueError, Parameter.number, "Power", min=2.0, max=1.0)
        self.assertRaises(ValueError, Parameter.text, "Country", choices=("CH",), default="DE")
        self.assertRaises(TypeError, Parameter.list, "Channels", int, default=[True])
        self.assertRaises(ValueError, Parameter.list, "Channels", int, min_items=2, max_items=1)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

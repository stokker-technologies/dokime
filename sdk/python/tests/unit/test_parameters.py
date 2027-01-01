# SPDX-License-Identifier: Apache-2.0

"""Typed Parameters Classes Bind Once and Use the Host's Existing Constraint Contract."""

# === Imports === #

# Standard Library Imports
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Any
from unittest import TestCase
from unittest.mock import patch

# Third Party Imports
from harmos import FileReference

# Local Imports
from dokime_sdk import Plugin, Suite, _inputs
from dokime_sdk._generated.proto.model.v1.scalar_pb2 import FILE_SOURCE_DEFAULT, FileValue, Value
from dokime_sdk._generated.proto.model.v1.suites_pb2 import Suites
from dokime_sdk._values import decode, encode
from dokime_sdk.templates import File, Parameter, Parameters, Prompt, ReferenceBand, TestTemplate, Tile, UInt64

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class RadioParameters(Parameters):
    channel: Parameter[int] = Parameter("Wi-Fi Channel", choices=(1, 6, 11), default=6)
    country: Parameter[str] = Parameter("Country Code", choices=("CH", "DE"))
    power: Parameter[float] = Parameter("Power", min=0.0, max=10.0, default=5.0)
    enabled: Parameter[bool] = Parameter("Enabled", default=False)
    channels: Parameter[list[int]] = Parameter("Channels", default=[1, 6], min_items=1, max_items=3)
    count: Parameter[UInt64] = Parameter("Count", default=2**64 - 1)
    loads: Parameter[float] = Parameter("Loads", sweep=(1.0, 2.0))


class OutdoorParameters(RadioParameters):
    power: Parameter[float] = Parameter("Outdoor Power", min=0.0, max=20.0, default=15.0)


class RadioTemplate(TestTemplate):
    parameters: RadioParameters


class RadioSuite(Suite):
    templates = (RadioTemplate,)


class RadioPlugin(Plugin):
    version = "1.0.0"
    suites = (RadioSuite,)


class ParameterTests(TestCase):
    def test_project_assets_are_strictly_inside_the_project(self) -> None:
        class Project(Parameters):
            project: Parameter[File] = Parameter("Project File", default=File.asset("assets/project.XML"))
            extra: Parameter[File | None] = Parameter("Extra", default=None)

        class Open(TestTemplate):
            parameters: Project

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
            project: Parameter[File | None] = Parameter("Project File", default=None)

        self.assertIsNone(Project().project)
        reference = FileReference(sha256=b"x" * 32, length=4)
        wire = Value(file=FileValue(name="project.xml", sha256=reference.sha256, size_bytes=4, source=FILE_SOURCE_DEFAULT, file=reference))
        file = Project._holding({"project": decode(wire)}).project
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
        self.assertEqual(len(RadioParameters._parameters["channel"]._definition().choices), 3)

    def test_one_value_is_one_case_and_only_stated_values_travel(self) -> None:
        chosen = RadioParameters(country="CH", loads=1, power=3)
        self.assertEqual((chosen.power, chosen.channel, chosen.loads), (3.0, 6, 1.0))
        self.assertEqual({name: decode(value) for name, value in chosen._stated().items()}, {"country": "CH", "loads": 1.0, "power": 3.0})
        self.assertEqual(RadioParameters(country="CH", loads=1.0, count=5)._stated()["count"], Value(unsigned_integer=5))
        self.assertEqual(chosen, RadioParameters(country="CH", loads=1.0, power=3.0, channel=6))
        self.assertNotEqual(chosen, RadioParameters(country="DE", loads=1.0, power=3.0))
        self.assertIn("RadioParameters(channel=6, country='CH', power=3.0", repr(chosen))
        self.assertRaises(AttributeError, setattr, chosen, "channel", 11)
        build: Any = RadioParameters
        for values, reason in (
            ({"country": "CH"}, "Give a Value for loads"),
            ({"country": "CH", "loads": 1.0, "chanel": 6}, "Remove chanel"),
            ({"country": 5, "loads": 1.0}, "Give country a Value of Type str, Not 5"),
            ({"country": "CH", "loads": True}, "Give loads a Value of Type float"),
            ({"country": "CH", "loads": 1.0, "channels": [1.5]}, "Give channels a Value of Type list of int"),
            ({"country": "CH", "loads": 1.0, "count": -1}, "Give count a Value of Type UInt64"),
        ):
            self.assertRaisesRegex(TypeError, reason, build, **values)

    def test_subclasses_inherit_fields_and_override_them_in_place(self) -> None:
        self.assertEqual(list(OutdoorParameters._parameters), list(RadioParameters._parameters))
        self.assertEqual(OutdoorParameters._parameters["power"]._definition().max, 20.0)
        self.assertEqual(OutdoorParameters(country="CH", loads=1.0, power=12.5).power, 12.5)
        self.assertEqual(RadioParameters._parameters["power"]._definition().max, 10.0)

    def test_a_class_names_its_parameters_in_documents(self) -> None:
        class Inspection(Prompt):
            label = "Inspection"
            note: Parameter[str] = Parameter("Note", default="")

        band = ReferenceBand(center=RadioParameters.power, tolerance=RadioParameters.power * 0.1)
        self.assertEqual(band.message.center.parameter, "power")
        self.assertEqual(band.message.tolerance.arithmetic.left.parameter, "power")
        self.assertEqual(repr(RadioParameters.power * 0.1), "Expression((power * 0.1))")
        self.assertEqual(Tile("Power", RadioParameters.power).message.value.parameter, "power")
        # A Form's Answers Belong to No Case.
        self.assertRaisesRegex(AttributeError, "Read the Record's Field", getattr, Inspection, "note")

    def test_declarations_name_the_right_form(self) -> None:
        def declare(annotation: object, **options: Any) -> None:  # noqa: ANN401  # Each case states different options.
            type("Declared", (Parameters,), {"__annotations__": {"value": annotation}, "value": Parameter("Value", **options)})

        self.assertRaises(TypeError, declare, Parameter[int], choices=(True,))
        self.assertRaises(ValueError, declare, Parameter[float], min=2.0, max=1.0)
        self.assertRaises(ValueError, declare, Parameter[float], default=float("nan"))
        self.assertRaises(ValueError, declare, Parameter[str], choices=("CH",), default="DE")
        self.assertRaises(TypeError, declare, Parameter[list[int]], default=[True])
        self.assertRaises(ValueError, declare, Parameter[list[int]], min_items=2, max_items=1)
        self.assertRaisesRegex(TypeError, "Annotate value With bool", declare, Parameter[bytes])
        self.assertRaisesRegex(TypeError, r"value: Parameter\[float\]", type, "Bare", (Parameters,), {"value": Parameter("Value")})
        self.assertRaisesRegex(
            TypeError,
            "Write parameters: RadioParameters as an Annotation",
            type,
            "Assigned",
            (TestTemplate,),
            {"parameters": RadioParameters},
        )


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

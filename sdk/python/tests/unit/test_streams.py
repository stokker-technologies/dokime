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
import pickle
import unittest
from collections.abc import AsyncIterator
from typing import Any, cast
from unittest.mock import AsyncMock, patch

# Third Party Imports
from harmos import plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

# Local Imports
from dokime_sdk import Plugin, Suite
from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk._generated.proto.model.v1.record_contracts_pb2 import StreamContracts
from dokime_sdk.operations import Context
from dokime_sdk.templates import Context as TemplateContext
from dokime_sdk.templates import Document, Field, Observer, Section, Stream, TestTemplate, TimeSeries, Window, stream

# Type Checking Imports

# === Public Exports === #

# === Constants === #


# === Types === #

# === Classes === #


class System(Stream):
    identifier = "peer_fixture.system"
    load: Field[float] = Field("System Load")


Local = System.named("Local", identifier="capture_fixture.system")
Produced = System.named("Produced", identifier="produced")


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

    def test_an_observer_lists_its_streams_and_samples_several_one_tick_at_a_time(self) -> None:
        class Tick(Observer):
            async def sample(self, ctx: Context) -> tuple[Stream, ...]:
                return Local(load=1.0), Produced(load=2.0)

        class Windowed(Observer):
            async def sample(self, ctx: Context, window: Window) -> list[Stream]:
                return []

        for written, streams, action in (
            (Tick, (), "List the Streams It Writes"),
            (Tick, (Local, Check), "List Stream Classes in streams"),
            (Tick, (Local, Local), "Write It From One Observer"),
            (Windowed, (Local, Produced), "One Tick at a Time"),
        ):
            declared = type("Declared", (written,), {"streams": streams})
            plugin = type("ObserverPlugin", (Plugin,), {"version": "1.0.0", "identifier": "capture_fixture", "observers": (declared,)})
            self.assertRaisesRegex((TypeError, ValueError), action, plugin)
        declared = type("Declared", (Tick,), {"streams": (Local, Produced)})
        plugin = type("ObserverPlugin", (Plugin,), {"version": "1.0.0", "identifier": "capture_fixture", "observers": (declared,)})()
        self.assertEqual(
            {(item.id, item.description, item.collection) for item in plugin.declarations().streams},
            {
                (name, label, "capture_fixture.produced")
                for name, label in (("capture_fixture.system", "Local"), ("capture_fixture.produced", "Produced"))
            },
        )

    def test_streams_require_explicit_qualified_identifiers(self) -> None:
        for identifier in ("", "peer..system", "Peer.system"):
            self.assertRaises(ValueError, System.named, "Invalid", identifier=identifier)

    def test_a_local_stream_without_an_observer_is_declared_for_steps_to_write(self) -> None:
        class ScopeCheck(TestTemplate):
            streams = (System.named("Scope Load", identifier="load"),)

        class ScopeSuite(Suite):
            templates = (ScopeCheck,)

        class ScopePlugin(Plugin):
            version = "1.0.0"
            suites = (ScopeSuite,)

        declarations = ScopePlugin().declarations()
        self.assertFalse(declarations.streams)
        section = next(item for item in declarations.sections if item.type == StreamContracts.DESCRIPTOR.full_name)
        (contract,) = StreamContracts.FromString(section.payload).streams
        self.assertEqual((contract.identifier, contract.label), ("scope.load", "Scope Load"))
        messages = {f"{file.package}.{message.name}" for file in declarations.types.file for message in file.message_type}
        self.assertIn(contract.row, messages)


class RuntimeDocumentTests(unittest.IsolatedAsyncioTestCase):
    async def test_a_card_a_step_adds_reads_streams_by_their_stored_names(self) -> None:
        class Producing(Plugin):
            version = "1.0.0"
            suites = (CaptureSuite,)
            streams = (Produced,)

            @stream(Produced)
            async def produce(self, ctx: Context) -> AsyncIterator[System]:
                yield Produced(load=1.0)

        owner = Producing()
        transport = plugin.Context(Request(scope="execution", attempt=1), owner.identifier, {})
        context = TemplateContext(transport, owner, owner._suites[0].templates[0], TestCase())
        host = AsyncMock()
        with patch.object(context, "_host", host):
            await context.document(TimeSeries(y=Produced.load))
        card = host.documents.append_parts.call_args.kwargs["card"]
        self.assertEqual(card.plot.traces[0].y.stream.identifier, "producing.produced")


class AlikeStreamTests(unittest.IsolatedAsyncioTestCase):
    async def test_a_row_of_the_wrong_named_class_says_which_one_to_build(self) -> None:
        class Wrong(Observer):
            streams = (Local,)

            async def sample(self, ctx: Context) -> System:
                return System(load=1.0)

        class WrongPlugin(Plugin):
            version = "1.0.0"
            observers = (Wrong,)
            streams = (Produced,)

            @stream(Produced)
            async def produce(self, ctx: Context) -> AsyncIterator[System]:
                yield System(load=1.0)

        owner = WrongPlugin()
        reason = r'Stream "Local" \(capture_fixture.system\), Not of "System" \(peer_fixture.system\); Build the Row From the Class'
        transport = plugin.Context(Request(attempt=1), owner.identifier, {})
        definition, sample, _ = next(item for item in owner._plugin._registrations()[1] if item[0].id.endswith("capture_fixture.system"))
        assert definition.on_start is not None
        await definition.on_start(transport)
        with self.assertRaisesRegex(TypeError, reason):
            await cast(Any, sample)(transport)
        with self.assertRaisesRegex(TypeError, reason):
            Local._count([System(load=1.0)])
        with self.assertRaisesRegex(TypeError, "Yield System of Stream"):
            await owner._stream("produce", Produced)(owner, transport, AsyncMock())

    def test_rows_survive_pickling_and_naming_twice_returns_one_class(self) -> None:
        self.assertIs(System.named("Local", identifier="capture_fixture.system"), Local)
        for row in (System(load=1.0), Local(load=2.0)):
            restored = pickle.loads(pickle.dumps(row))
            self.assertIs(type(restored), type(row))
            self.assertEqual(restored, row)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

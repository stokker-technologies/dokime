# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Bound Client Handles"""

# === Imports === #

# Standard Library Imports
import asyncio
import inspect
import logging
import signal
import threading
from collections.abc import AsyncGenerator, AsyncIterator, Awaitable, Callable, Generator, Iterable, Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, suppress
from dataclasses import dataclass
from datetime import datetime
from importlib.metadata import version
from io import BytesIO
from os import PathLike, replace
from pathlib import Path
from tempfile import NamedTemporaryFile
from types import FrameType
from typing import TYPE_CHECKING, Any, overload
from uuid import NAMESPACE_URL, uuid4, uuid5

# Third Party Imports
import harmos
from google.protobuf import descriptor_pb2, json_format, message_factory
from google.protobuf.descriptor import Descriptor
from grpc import StatusCode
from grpc.aio import AioRpcError
from harmos import CLASSIFICATION_INVALID, CLASSIFICATION_PERMANENT, CLASSIFICATION_REFUSED, OperationError
from harmos._client_transport import unary
from harmos._generated.proto.host.v1.plugins_pb2 import PluginEntry, PluginPlacement, PluginRemote, PluginState, PluginValue
from harmos._generated.proto.model.v1.failure_pb2 import Failure
from harmos.plugin import Endpoint

# Local Imports
import dokime_sdk._generated.client

from ._answers import Answering, Answers
from ._archive import Evidence, OfflineExecution
from ._authoring import _Template
from ._evidence import RecordsQuery, SamplesQuery, step_name
from ._expressions import Expression, FieldExpression
from ._generated.host import HostRoot
from ._generated.proto.host.v1.cases_pb2 import RegisteredSelection, SelectionPlan
from ._generated.proto.host.v1.cycles_pb2 import (
    CycleFilter,
    CycleOrder,
    CycleSelection,
    CycleSummary,
)
from ._generated.proto.host.v1.evidence.notes_pb2 import (
    AnnotationOwner,
    AnnotationOwnerOwner,
    AnnotationSelection,
    ExecutionNoteOwner,
    NoteWritable,
)
from ._generated.proto.host.v1.evidence_pb2 import EvidenceSubject
from ._generated.proto.host.v1.executions_pb2 import (
    EXECUTION_MODE_AUTOMATIC,
    EXECUTION_PARAMETER_SET_INPUTS,
    EXECUTION_STATE_CLOSED,
    EXECUTION_STATE_OPEN,
    EXECUTION_STATE_SEALED,
    ExecutionBinding,
    ExecutionDetail,
    ExecutionFilter,
    ExecutionOrder,
    ExecutionSelection,
)
from ._generated.proto.host.v1.reports_pb2 import ReportSubject
from ._generated.proto.model.v1.evidence_pb2 import ArtifactScope, EvidenceScope, Window
from ._generated.proto.model.v1.metadata_pb2 import Metadata
from ._generated.proto.model.v1.parameters_pb2 import Parameter as ParameterMessage
from ._generated.proto.model.v1.scalar_pb2 import MapValue, Value
from ._parameters import Parameters, declared
from ._results import artifact, criteria, note, outcome, parameters, saved_name, statistics, stream_field
from ._rows import Record, Stream
from ._schemas import FrozenSchemaCache, pool
from ._transfers import download, publish_artifact
from ._transport import call, chain, empty, invalid, refused, reopen, settle, transport_error
from ._values import (
    Artifact,
    CatalogTemplate,
    CriterionResult,
    Note,
    Outcome,
    Progress,
    PromptAnswer,
    PromptField,
    PromptQuestion,
    RecordRow,
    SampleRow,
    Scalar,
    Statistics,
    decode,
    encode,
)

# Type Checking Imports
if TYPE_CHECKING:
    from ._authoring import TestTemplate
    from ._plugin import Plugin

# === Public Exports === #

# === Constants === #

_LOG = logging.getLogger(__name__)

# Rows Waiting for an Execution's Handlers; a Full Backlog Pauses Its Follows, So the Host Holds the Rest.
_REACTION_BACKLOG = 1024

# Ctrl+C, and Ctrl+Break on Windows.
_INTERRUPTS = tuple(number for number in (signal.SIGINT, getattr(signal, "SIGBREAK", None)) if number is not None)

# Executions Whose run() Iterates on the Main Thread, the Handlers Ctrl+C Replaced, and Stops Ctrl+C Requested.
_RUNS: dict["Execution", asyncio.AbstractEventLoop] = {}
_PREVIOUS: dict[int, Any] = {}
_STOPPING: set[asyncio.Task[None]] = set()

# Protobuf JSON Maps These Roots to Bare Values, So Payloads Carry Them as {"value": ...}, Like Plugin Calls.
_SCALAR_MESSAGES = frozenset(
    f"google.protobuf.{name}"
    for name in (
        "DoubleValue",
        "FloatValue",
        "Int64Value",
        "UInt64Value",
        "Int32Value",
        "UInt32Value",
        "BoolValue",
        "StringValue",
        "BytesValue",
        "Timestamp",
        "Duration",
        "FieldMask",
        "Value",
        "ListValue",
    )
)

# === Types === #

# === Classes === #


class Client:
    _transport: dokime_sdk._generated.client.Client
    _endpoint: str
    _operator: str
    _reconnect_timeout: float
    plugins: "Plugins"
    cases: "Cases"
    cycles: "Cycles"
    executions: "Executions"
    _schemas: FrozenSchemaCache
    _prompt_handler: Callable[[PromptQuestion], Awaitable[PromptAnswer]] | None
    _prompt_task: asyncio.Task[None] | None
    _answering: set[str]
    _reactions: set["_Reactions"]
    _close_task: asyncio.Task[None] | None
    _closed: bool

    def __init__(self) -> None:
        raise TypeError("Connect a Client with await connect()")

    @classmethod
    def _bind(cls, transport: dokime_sdk._generated.client.Client, endpoint: str, reconnect_timeout: float, operator: str = "") -> "Client":
        self = object.__new__(cls)
        self._transport = transport
        self._endpoint = endpoint
        self._operator = operator
        self._reconnect_timeout = reconnect_timeout
        self.plugins = Plugins(self)
        self.cases = Cases(self)
        self.cycles = Cycles(self)
        self.executions = Executions(self)
        self._schemas = FrozenSchemaCache()
        self._prompt_handler = None
        self._prompt_task = None
        self._answering = set()
        self._reactions = set()
        self._closed = False
        self._close_task = None

        return self

    async def cycle(self, *, label: str, request_id: str | None = None) -> "Cycle":
        identity = _identity(request_id)
        reply = await call(
            "cycles.create",
            self._transport.cycles.create([], Metadata(label=label), False, "", self._operator, request_id=identity),
            identity,
        )
        return Cycle._bind(self, reply.cycle)

    async def operation(self, operation_id: str, payload: dict[str, Any] | None = None) -> dict[str, Any]:
        try:
            discovered = await call(operation_id, self._transport.operations.get(operation_id))
        except OperationError as error:
            if error.value.code != StatusCode.NOT_FOUND.name:
                raise
            failure = refused(
                operation_id, f"{operation_id}: The Host Serves No Such Operation", "Correct the Identifier or Register Its Plugin"
            )
            failure.value.code = "operation_not_found"
            raise failure from error
        contract = discovered.contract
        protobuf = contract.protobuf
        if not contract.HasField("protobuf") or protobuf.HasField("input") or protobuf.HasField("output") or contract.grpc.managed:
            failure = refused(
                operation_id, f"{operation_id}: Only Unary Protobuf Contracts Take a Dict", "Use a Typed Client for This Operation"
            )
            failure.value.code = "typed_client_required"
            raise failure
        types = pool(descriptor_pb2.FileDescriptorSet.FromString(protobuf.descriptors), operation_id)
        request = message_factory.GetMessageClass(types.FindMessageTypeByName(protobuf.request))()
        descriptor = types.FindMessageTypeByName(protobuf.response)
        response = message_factory.GetMessageClass(descriptor)
        value: Any = {} if payload is None else payload
        try:
            if protobuf.request in _SCALAR_MESSAGES:
                if value.keys() != {"value"}:
                    raise json_format.ParseError('Supply the Scalar Request as {"value": ...}')
                value = value["value"]
            json_format.ParseDict(value, request)
        except json_format.ParseError as error:
            raise OperationError(
                Failure(
                    classification=CLASSIFICATION_INVALID,
                    code="invalid_request",
                    message=f"{operation_id}: {error}",
                    action=f"Correct the Request to Match {protobuf.request}",
                    operation=operation_id,
                )
            ) from error
        if contract.HasField("grpc") and discovered.grpc_available:
            path = f"/{contract.grpc.package}.{contract.grpc.service}/{contract.grpc.method}"
            reply = await call(operation_id, unary(self._transport._channel, path, request, response, action=operation_id))
        else:
            encoded = self._transport.invocations.create(operation_id, contract.fingerprint, request.SerializeToString())
            reply = response.FromString(await call(operation_id, encoded))
        result = json_format.MessageToDict(reply, preserving_proto_field_name=True, always_print_fields_with_no_presence=True)
        _complete(descriptor, result)
        return result if isinstance(result, dict) and protobuf.response not in _SCALAR_MESSAGES else {"value": result}

    def on_prompt(self, handler: Callable[[PromptQuestion], Awaitable[PromptAnswer]] | None) -> None:
        if self._close_task is not None:
            raise ValueError("Observe Prompts: Connect a New Client After Close")
        self._prompt_handler = handler
        if self._prompt_task is None and handler is not None:
            self._prompt_task = asyncio.create_task(
                self._answer_prompts(lambda execution: None if execution in self._answering else self._prompt_handler)
            )

    async def _answer_prompts(
        self, select: Callable[[str], Callable[[PromptQuestion], Awaitable[PromptAnswer]] | None], execution: str | None = None
    ) -> None:
        answered: set[str] = set()
        watch = reopen("prompts.watch", lambda: self._transport.prompts.watch("", True, execution_id=execution), self._reconnect_timeout)
        try:
            async for frame in watch:
                if frame.HasField("resync_required"):
                    raise OperationError(frame.resync_required)
                for view in frame.prompts:
                    prompt = view.prompt
                    handler = select(prompt.scope.execution_id)
                    if handler is None or prompt.prompt_id in answered or view.HasField("response"):
                        continue
                    question = PromptQuestion(
                        prompt.prompt_id,
                        prompt.definition.metadata.label,
                        prompt.definition.message,
                        tuple(prompt.definition.choices),
                        tuple(_prompt_field(item) for item in prompt.definition.fields),
                        prompt.scope.execution_id,
                    )
                    answer = await handler(question)
                    identity = _identity(None)
                    await call(
                        "prompts.answers.create",
                        self._transport.prompts.answers.create(
                            prompt.prompt_id,
                            answer.choice,
                            MapValue(values={name: encode(value) for name, value in answer.values.items()}),
                            not answer.cancelled,
                            request_id=identity,
                        ),
                        identity,
                    )
                    answered.add(prompt.prompt_id)
        finally:
            await watch.aclose()

    async def run(
        self, template: "type[TestTemplate]", parameters: Parameters | None = None, *, answers: Answering | None = None
    ) -> OfflineExecution:
        """Run One Case to Its Seal in a Cycle of Its Own and Return Its Saved Result.

        `answers` replies to prompts by their text or label, as in `{"Look at the Indicator": Inspection(passed=True)}`, or
        is an async function as `on_prompt` takes. A prompt without an answer stops the run and raises ValueError.
        """
        cases = await self.cases.create(template, None if parameters is None else [parameters])
        if len(cases) != 1:
            raise ValueError(f"Run {cases[0].label}: This Selection Makes {len(cases)} Cases; Use run_all, Which Returns a List")
        (result,) = await self._run(cases, answers)
        return result

    async def run_all(
        self, template: "type[TestTemplate]", parameters: Iterable[Parameters] | None = None, *, answers: Answering | None = None
    ) -> list[OfflineExecution]:
        """Run Every Case One After Another in One Cycle, as run() Does One, and Return Their Saved Results in Case Order."""
        return await self._run(await self.cases.create(template, parameters), answers)

    async def _run(self, cases: Sequence["Case"], answers: Answering | None) -> list[OfflineExecution]:
        # Without Answers, a Handler Given to on_prompt Keeps Replying; Without One Either, a Prompt Stops the Run.
        prepared = None if answers is None and self._prompt_handler is not None else Answers(answers or {})
        cycle = await self.cycle(label=cases[0].label)
        identifiers = []
        for case in cases:
            execution = await cycle.execution(case)
            identifiers.append(execution.identifier)
            await self._complete(execution, prepared)
        await cycle.seal()
        saved = await asyncio.to_thread(Evidence._extract, BytesIO(await cycle.evidence()))
        if prepared is not None:
            prepared.settle()
        results = {execution.identifier: execution for execution in saved.executions}
        return [results[identifier] for identifier in identifiers]

    async def _complete(self, execution: "Execution", answers: Answers | None) -> None:
        async def finish() -> None:
            async for _ in execution.run():
                pass
            await execution.seal()

        if answers is None:
            return await finish()
        self._answering.add(execution.identifier)
        asking = asyncio.create_task(self._answer_prompts(lambda _: answers, execution.identifier))
        running = asyncio.create_task(finish())
        try:
            await asyncio.wait((asking, running), return_when=asyncio.FIRST_COMPLETED)
            if not running.done():
                # Nobody Can Answer Any More: End the Run Before Saying Why.
                with suppress(OperationError):
                    await execution.stop()
                await asyncio.gather(running, return_exceptions=True)
                await asking
                raise invalid("prompts.watch", "Run Again; the Host Ended the Watch of Its Prompts")
            await running
        finally:
            for task in (asking, running):
                task.cancel()
            await asyncio.gather(asking, running, return_exceptions=True)
            self._answering.discard(execution.identifier)

    async def close(self) -> None:
        if self._close_task is None:
            self._close_task = asyncio.create_task(self._close())
        await asyncio.shield(self._close_task)

    async def _close(self) -> None:
        failures: list[Failure] = []
        self._prompt_handler = None
        if self._prompt_task is not None:
            self._prompt_task.cancel()
            prompt_results = await asyncio.gather(self._prompt_task, return_exceptions=True)
            for prompt_result in prompt_results:
                if isinstance(prompt_result, BaseException) and not isinstance(prompt_result, asyncio.CancelledError):
                    failures.append(_cleanup_failure(prompt_result))
            self._prompt_task = None
        for reactions in list(self._reactions):
            await reactions.cancel()
        registrations = list(self.plugins._pending)
        for registration in registrations:
            registration.cancel()
        results = await asyncio.gather(*registrations, return_exceptions=True)
        for registration_result in results:
            if isinstance(registration_result, BaseException) and not isinstance(registration_result, asyncio.CancelledError):
                failures.append(_cleanup_failure(registration_result))
        # Registered Entries Outlive Their Process: the Host Shows Them Offline Until the Plugin Registers Again.
        for entry in list(self.plugins._owned.values()):
            release_results = await asyncio.gather(entry._release(), return_exceptions=True)
            for release_result in release_results:
                if isinstance(release_result, BaseException):
                    failures.append(_cleanup_failure(release_result))
        close_results = await asyncio.gather(self._transport.close(), return_exceptions=True)
        for close_result in close_results:
            if isinstance(close_result, BaseException):
                failures.append(_cleanup_failure(close_result))
        self._closed = True
        if failures:
            raise OperationError(
                Failure(
                    classification=CLASSIFICATION_REFUSED,
                    code="cleanup_failed",
                    message="Client Cleanup Failed",
                    action="Resolve Each Cleanup Failure and Retry Close",
                    cause=chain(failures),
                )
            )


class Plugins:
    def __init__(self, client: Client) -> None:
        self._client = client
        self._owned: dict[str, RegisteredPlugin] = {}
        self._bindings: dict[type, list[tuple[str, str, str]]] = {}
        self._templates: dict[str, _Template] = {}
        self._pending: set[asyncio.Task[RegisteredPlugin]] = set()

    async def register(self, plugin: "Plugin", *, address: str | None = None) -> "RegisteredPlugin":
        pending = asyncio.create_task(self._register(plugin, address=address))
        self._pending.add(pending)
        try:
            return await pending
        finally:
            self._pending.discard(pending)

    async def _register(self, plugin: "Plugin", *, address: str | None = None) -> "RegisteredPlugin":
        if self._client._close_task is not None:
            raise ValueError("Register Plugin: Connect a New Client After Close")
        endpoint = await plugin._activate(address)
        entry: RegisteredPlugin | None = None
        try:
            created = await call(
                "plugins.create",
                self._client._transport.plugins.create(
                    plugin.identifier,
                    PluginPlacement(remote=PluginRemote(url=f"http://{endpoint.address}")),
                    PluginValue(enabled=True),
                    sdk_version=version("dokime-sdk"),
                ),
            )
            entry = RegisteredPlugin._bind(self._client, created, endpoint, label=plugin._label, owner=plugin)
            self._owned[entry.identifier] = entry
            entry._check_failure()
            if entry.state != "Ready":
                watch = self._client._transport.plugins.watch(name=entry.identifier)
                try:
                    async for frame in watch:
                        if frame.resync_required:
                            raise invalid("plugins.watch", frame.resync_required)
                        if frame.HasField("snapshot"):
                            entries = list(frame.snapshot.entries)
                        elif frame.HasField("change") and frame.change.HasField("entry"):
                            entries = [frame.change.entry]
                        else:
                            entries = []
                        for observed in entries:
                            if observed.name == entry.identifier:
                                entry._entry.CopyFrom(observed)
                                entry._check_failure()
                                if entry.state == "Ready":
                                    self._bind(plugin, entry.identifier)
                                    return entry
                    raise invalid("plugins.watch", "Plugin Readiness Observation Ended Before Ready")
                except AioRpcError as error:
                    raise transport_error("plugins.watch", error) from error
                finally:
                    await watch.aclose()
            entry._check_failure()
            self._bind(plugin, entry.identifier)
            return entry
        except BaseException as error:
            # A Failed Registration Stops Only Its Listener; an Existing Entry Stays for the Next Start.
            try:
                if entry is not None:
                    await entry._release()
                else:
                    await endpoint.stop()
            except (OperationError, AioRpcError, ValueError, OSError, RuntimeError) as cleanup:
                error.add_note(f"Registration Cleanup Failed: {cleanup}")
            raise

    def _bind(self, plugin: "Plugin", identifier: str) -> None:
        for suite in plugin._suites:
            for template in suite.templates:
                self._bindings.setdefault(template.instance, []).append((identifier, suite.identifier, template.identifier or ""))
                self._templates[template.identifier or ""] = template

    async def get(self, identifier: str) -> "RegisteredPlugin":
        reply = await call("plugins.get", self._client._transport.plugins.get(identifier))
        owned = self._owned.get(identifier)
        if owned is not None:
            owned._entry.CopyFrom(reply.entry)
            return owned
        return RegisteredPlugin._bind(self._client, reply.entry)


class RegisteredPlugin:
    _client: Client
    _entry: PluginEntry
    _endpoint: Endpoint | None
    _unregister_id: str
    _detached: bool
    _label: str | None
    _owner: "Plugin | None"

    def __init__(self) -> None:
        raise TypeError("Obtain a Plugin Through client.plugins")

    @classmethod
    def _bind(
        cls,
        client: Client,
        entry: PluginEntry,
        endpoint: Endpoint | None = None,
        *,
        label: str | None = None,
        owner: "Plugin | None" = None,
    ) -> "RegisteredPlugin":
        self = object.__new__(cls)
        self._client = client
        if not entry.name:
            raise invalid("plugins.get", "The Host Returned No Plugin Entry Identity")
        self._entry = PluginEntry.FromString(entry.SerializeToString())
        self._endpoint = endpoint
        self._unregister_id = _identity(None)
        self._detached = False
        self._label = label
        self._owner = owner

        return self

    @property
    def identifier(self) -> str:
        return self._entry.name

    @property
    def label(self) -> str:
        return self._label or self._entry.description.id or self.identifier

    @property
    def version(self) -> str:
        return self._entry.description.version

    @property
    def state(self) -> str:
        return PluginState.Name(self._entry.state).removeprefix("PLUGIN_STATE_").title()

    def _check_failure(self) -> None:
        if self._entry.HasField("failure"):
            raise OperationError(self._entry.failure)
        if self.state in ("Unavailable", "Offline", "Stopped", "Stopping"):
            raise refused(
                "plugins.register",
                "The Host Refused Plugin Readiness",
                "Resolve the Plugin Failure and Register Again",
            )

    async def refresh(self) -> "RegisteredPlugin":
        reply = await call("plugins.get", self._client._transport.plugins.get(self.identifier))
        self._entry.CopyFrom(reply.entry)
        return self

    async def unregister(self) -> None:
        if not self._detached:
            try:
                reply = await self._client._transport.plugins.get(self.identifier)
                await self._client._transport.plugins.delete(self.identifier, reply.entry.revision)
            except AioRpcError as error:
                if error.code() != StatusCode.NOT_FOUND:
                    raise transport_error("plugins.delete", error, self._unregister_id) from error
            self._detached = True
        await self._release()

    async def _release(self) -> None:
        try:
            if self._endpoint is not None:
                await self._endpoint.stop()
                self._endpoint = None
        finally:
            if self._owner is not None:
                await self._owner._close_resources()
                self._owner = None
        self._client.plugins._owned.pop(self.identifier, None)
        for template, bindings in list(self._client.plugins._bindings.items()):
            self._client.plugins._bindings[template] = [binding for binding in bindings if binding[0] != self.identifier]


class Cases:
    def __init__(self, client: Client) -> None:
        self._client = client

    @overload
    async def create(
        self,
        template: "type[TestTemplate]",
        parameters: Iterable[Parameters] | None = None,
        *,
        plugin: str | None = None,
        suite: str | None = None,
        request_id: str | None = None,
    ) -> list["Case"]: ...

    @overload
    async def create(
        self,
        template: str,
        parameters: Iterable[Mapping[str, Scalar]] | None = None,
        *,
        suite: str,
        request_id: str | None = None,
    ) -> list["Case"]: ...

    async def create(
        self,
        template: "type[TestTemplate] | str",
        parameters: Iterable[Parameters] | Iterable[Mapping[str, Scalar]] | None = None,
        *,
        plugin: str | None = None,
        suite: str | None = None,
        request_id: str | None = None,
    ) -> list["Case"]:
        """Create One Case per Parameters Value; Without Any, the Template's Defaults and Sweeps Decide.

        A template selected by identifier takes a dictionary of values per case instead.
        """
        if isinstance(template, str):
            if not suite:
                raise ValueError("Create Cases: Supply the Suite Identity for a Template Selected by Identifier")
            selected, kind = template, None
        else:
            kind = declared(template)
            bindings = [
                item
                for item in self._client.plugins._bindings.get(template, [])
                if (plugin is None or item[0] == plugin) and (suite is None or item[1] == suite)
            ]
            if len(bindings) != 1:
                raise ValueError("Create Cases: Register One Unambiguous Plugin/ Suite Binding for This Template")
            plugin, suite, selected = bindings[0]
        expected = "Dictionaries" if isinstance(template, str) else f"{kind.__name__} Values" if kind else "Parameters"
        if isinstance(parameters, (Parameters, Mapping, str, bytes)):
            raise TypeError(f"Create Cases: Pass a List of {expected}, One per Case")
        stated: list[Mapping[str, Value]] = [{}] if parameters is None else []
        for value in parameters or ():
            if isinstance(value, Parameters) and type(value) is kind:
                stated.append(value._stated())
            elif isinstance(value, Mapping) and isinstance(template, str):
                stated.append({name: encode(item) for name, item in value.items()})
            else:
                raise TypeError(f"Create Cases: Pass a List of {expected}, Not {value!r}")
        if not stated:
            raise ValueError("Create Cases: Pass at Least One Case, or Leave parameters Out for the Defaults")
        selections = [
            RegisteredSelection(
                suite_id=suite,
                template_id=selected,
                parameters=[{"key": name, "value": {"values": [value]}} for name, value in values.items()],
            )
            for values in stated
        ]
        identity = _identity(request_id)
        reply = await call(
            "cases.create", self._client._transport.cases.create(SelectionPlan(selections=selections), False, request_id=identity), identity
        )
        return [Case._bind(self._client, item.case_id, item.metadata.label, item.suite_id, item.template_id) for item in reply.cases]

    async def templates(self) -> list[CatalogTemplate]:
        reply = await call("suites.list", self._client._transport.suites.list())
        return [
            CatalogTemplate(template.metadata.identifier, template.metadata.label, suite.metadata.identifier, not suite.unavailable)
            for suite in reply.values
            for template in suite.templates
        ]

    async def get(self, identifier: str, *, cycle: str = "") -> "Case":
        reply = await call("cases.get", self._client._transport.cases.get(identifier, cycle))
        value = reply.value.summary
        return Case._bind(self._client, value.case_id, value.metadata.label, value.suite_id, value.template_id, cycle, reply.resolved_at)


class Case:
    _client: Client
    identifier: str
    label: str
    suite: str
    template: str
    _cycle: str
    _at: harmos.ReadCut | None

    def __init__(self) -> None:
        raise TypeError("Obtain a Case Through client.cases")

    @classmethod
    def _bind(
        cls, client: Client, identifier: str, label: str, suite: str, template: str, cycle: str = "", at: harmos.ReadCut | None = None
    ) -> "Case":
        self = object.__new__(cls)
        self._client = client
        self.identifier = identifier
        self.label = label
        self.suite = suite
        self.template = template
        self._cycle = cycle
        self._at = at

        return self

    async def parameters(self) -> dict[str, Scalar]:
        if self._at is None:
            await self.refresh()
        reply = await call("cases.parameters", self._client._transport.cases.parameters(self.identifier, self._cycle, at=self._at))
        return {item.name: decode(item.value) for item in reply.parameters}

    async def refresh(self) -> "Case":
        observed = await self._client.cases.get(self.identifier, cycle=self._cycle)
        self.label, self.suite, self.template, self._at = observed.label, observed.suite, observed.template, observed._at
        return self


class Cycles:
    def __init__(self, client: Client) -> None:
        self._client = client

    async def get(self, identifier: str) -> "Cycle":
        reply = await call("cycles.get", self._client._transport.cycles.get(identifier))
        return Cycle._bind(self._client, reply.cycle, reply.revision)

    async def list(self, *, text: str = "", page_size: int = 0) -> AsyncIterator["Cycle"]:
        if page_size < 0:
            raise ValueError("List Resources: Supply a Nonnegative Page Size")
        at = None
        cursor = harmos.PageRequest(page_size=page_size)
        tokens: set[str] = set()
        while True:
            reply = await call(
                "cycles.list",
                self._client._transport.cycles.list(CycleSelection(), CycleFilter(text=text), CycleOrder(), at=at, page=cursor),
            )
            if at is None:
                at = reply.resolved_at
            elif at != reply.resolved_at:
                raise invalid("cycles.list", "The Retained Read Cut Changed")
            for cycle in reply.cycles:
                yield Cycle._bind(self._client, cycle)
            if not reply.next_page_token:
                return
            if reply.next_page_token in tokens:
                raise invalid("cycles.list", "The Host Repeated a Page Token")
            tokens.add(reply.next_page_token)
            cursor.page_token = reply.next_page_token


class Executions:
    def __init__(self, client: Client) -> None:
        self._client = client

    async def get(self, identifier: str) -> "Execution":
        reply = await call("executions.get", self._client._transport.executions.get(identifier))
        return Execution._bind(self._client, reply.execution)

    async def list(
        self, *, cycle: str | None = None, template: str | None = None, state: str | None = None, page_size: int = 0
    ) -> AsyncIterator["Execution"]:
        if page_size < 0:
            raise ValueError("List Executions: Supply a Nonnegative Page Size")
        statuses = {
            "open": EXECUTION_STATE_OPEN,
            "closed": EXECUTION_STATE_CLOSED,
            "sealed": EXECUTION_STATE_SEALED,
        }
        if state is not None and state.lower() not in statuses:
            raise ValueError("List Executions: Select Open, Closed or Sealed")
        selection = ExecutionSelection(
            cycle_ids=[cycle] if cycle else [],
            template_ids=[template] if template else [],
            statuses=[statuses[state.lower()]] if state else [],
        )
        at = None
        cursor = harmos.PageRequest(page_size=page_size)
        tokens: set[str] = set()
        while True:
            reply = await call(
                "executions.list",
                self._client._transport.executions.list(cycle or "", selection, ExecutionFilter(), ExecutionOrder(), at=at, page=cursor),
            )
            if at is None:
                at = reply.resolved_at
            elif at != reply.resolved_at:
                raise invalid("executions.list", "The Retained Read Cut Changed")
            for execution in reply.executions:
                yield Execution._bind(self._client, execution)
            if not reply.next_page_token:
                return
            if reply.next_page_token in tokens:
                raise invalid("executions.list", "The Host Repeated a Page Token")
            tokens.add(reply.next_page_token)
            cursor.page_token = reply.next_page_token


class Cycle:
    _client: Client
    _summary: CycleSummary
    _revision: bytes

    def __init__(self) -> None:
        raise TypeError("Obtain a Cycle Through client.cycle or client.cycles")

    @classmethod
    def _bind(cls, client: Client, summary: CycleSummary, revision: bytes = b"") -> "Cycle":
        self = object.__new__(cls)
        self._client = client
        if not summary.cycle_id:
            raise invalid("cycles.get", "The Host Returned No Cycle Identity")
        self._summary = CycleSummary.FromString(summary.SerializeToString())
        self._revision = revision

        return self

    @property
    def identifier(self) -> str:
        return self._summary.cycle_id

    @property
    def label(self) -> str:
        return self._summary.metadata.label

    @property
    def sealed(self) -> bool:
        return self._summary.sealed

    async def execution(self, case: Case, *, request_id: str | None = None) -> "Execution":
        if case._client is not self._client:
            raise ValueError("Create Execution: Select a Case from This Client")
        identity = _identity(request_id)
        reply = await call(
            "executions.create",
            self._client._transport.executions.create(
                self.identifier,
                [
                    ExecutionBinding(
                        case_id=case.identifier, execution_id=str(uuid5(NAMESPACE_URL, f"dokime/execution/{self.identifier}/{identity}"))
                    )
                ],
                self._client._operator,
                request_id=identity,
            ),
            identity,
        )
        if len(reply.executions) != 1:
            raise invalid("executions.create", "The Host Must Return Exactly One Bound Execution", request_id=identity)
        return Execution._bind(self._client, reply.executions[0], self, case)

    async def refresh(self) -> "Cycle":
        value = await self._client.cycles.get(self.identifier)
        self._summary, self._revision = value._summary, value._revision
        return self

    async def seal(self, *, request_id: str | None = None) -> None:
        identity = _identity(request_id)
        reply = await settle(
            "cycles.seal",
            lambda: call("cycles.seal", self._client._transport.cycles.seal(self.identifier, request_id=identity), identity),
            self._client._reconnect_timeout,
        )
        if not reply.HasField("cycle") or reply.cycle.cycle_id != self.identifier:
            raise invalid("cycles.seal", "The Host Returned an Invalid Cycle Admission", request_id=identity)
        if not reply.cycle.sealed:
            raise invalid("cycles.seal", "The Host Returned an Unsealed Cycle", request_id=identity)
        self._summary.CopyFrom(reply.cycle)

    async def evidence(self) -> bytes:
        return await _archive(self._client, EvidenceSubject(cycle=self.identifier))

    async def report(self) -> bytes:
        identity = _identity(None)

        async def attempt() -> bytes:
            reply = await call(
                "reports.create",
                self._client._transport.reports.create(ReportSubject(cycle=self.identifier), request_id=identity),
                identity,
            )
            if not reply.HasField("file"):
                raise invalid("reports.create", "The Host Returned No Retained Cycle Report", request_id=identity)
            return await download(self._client._transport, reply.file)

        return await settle("reports.create", attempt, self._client._reconnect_timeout)

    async def save(self, directory: str | PathLike[str]) -> tuple[Path, Path]:
        """Write the Sealed Cycle's report.html and evidence.zip Into the Directory, Creating It When Missing."""
        folder = Path(directory)
        folder.mkdir(parents=True, exist_ok=True)
        report, evidence = folder / "report.html", folder / "evidence.zip"
        _replace(report, await self.report())
        _replace(evidence, await self.evidence())
        return report, evidence

    async def note(self, text: str, *, request_id: str | None = None) -> Note:
        return await create_note(self._client._transport, self.identifier, None, text, request_id)

    async def artifact(
        self, name: str, content: bytes | PathLike[str], *, caption: str = "", mime: str = "", request_id: str | None = None
    ) -> Artifact:
        """Attach Bytes or a File; Its Folder Comes From the Name, and Its Type From the Extension Unless mime States It."""
        return await publish_artifact(
            self._client._transport,
            ArtifactScope(cycle_id=self.identifier),
            name,
            content,
            caption=caption,
            mime=mime,
            request_id=request_id,
        )


class Execution:
    _client: Client
    _detail: ExecutionDetail
    _reactions: "_Reactions"
    cycle: Cycle
    case: Case

    def __init__(self) -> None:
        raise TypeError("Obtain an Execution Through a Cycle or client.executions")

    @classmethod
    def _bind(cls, client: Client, detail: ExecutionDetail, cycle: Cycle | None = None, case: Case | None = None) -> "Execution":
        self = object.__new__(cls)
        self._client = client
        if not detail.summary.execution_id or not detail.cycle_id or not detail.summary.case_id:
            raise invalid("executions.get", "The Host Returned an Incomplete Execution Binding")
        if (cycle is not None and detail.cycle_id != cycle.identifier) or (case is not None and detail.summary.case_id != case.identifier):
            raise invalid("executions.create", "The Host Returned an Execution Outside Its Cycle or Case")
        self._detail = ExecutionDetail.FromString(detail.SerializeToString())
        self.cycle = cycle or Cycle._bind(client, CycleSummary(cycle_id=detail.cycle_id))
        self.case = case or Case._bind(
            client, detail.summary.case_id, "", detail.admitted_suite.identifier, detail.admitted_template.identifier, detail.cycle_id
        )
        self._reactions = _Reactions(self)

        return self

    @property
    def identifier(self) -> str:
        return self._detail.summary.execution_id

    @property
    def record_types(self) -> tuple[str, ...]:
        """The Record Types This Execution Froze, as Last Observed."""
        return tuple(row.record_type for row in self._detail.schemas.records)

    @property
    def streams(self) -> tuple[str, ...]:
        """The Streams This Execution Froze, as Last Observed."""
        return tuple(row.stream for row in self._detail.schemas.streams)

    def _observe(self, detail: ExecutionDetail, request_id: str | None = None) -> None:
        if (
            detail.summary.execution_id != self.identifier
            or detail.cycle_id != self.cycle.identifier
            or detail.summary.case_id != self.case.identifier
        ):
            raise invalid("executions.get", "The Host Changed the Bound Execution Identity, Cycle or Case", request_id=request_id)
        self._detail.CopyFrom(detail)

    async def refresh(self) -> "Execution":
        reply = await call("executions.get", self._client._transport.executions.get(self.identifier))
        self._observe(reply.execution)
        return self

    async def start(self, *, request_id: str | None = None) -> None:
        identity = _identity(request_id)
        reply = await call(
            "executions.start",
            self._client._transport.executions.start(
                self.identifier, EXECUTION_MODE_AUTOMATIC, self._client._operator, request_id=identity
            ),
            identity,
        )
        self._observe(reply.execution, identity)
        self._reactions.start()

    async def watch(self) -> AsyncGenerator[Progress]:
        self._reactions.start()
        watch = reopen(
            "executions.progress.watch",
            lambda: self._client._transport.executions.progress.watch(self.identifier),
            self._client._reconnect_timeout,
        )
        last: Progress | None = None
        try:
            async for frame in watch:
                progress = Progress(frame.phase, frame.value.completed, frame.value.total, frame.value.label, frame.sealed)
                # A Reopened Watch Replays the Current Progress First.
                if progress != last:
                    last = progress
                    yield progress
                if progress.sealed:
                    return
            raise invalid("executions.progress.watch", "Execution Observation Closed Without Sealed State")
        finally:
            await watch.aclose()

    async def run(self, *, request_id: str | None = None) -> AsyncGenerator[Progress]:
        await self.start(request_id=request_id)
        watch = self.watch()
        try:
            with _stop_on_interrupt(self):
                async for progress in watch:
                    yield progress
        finally:
            await watch.aclose()

    async def stop(self, *, request_id: str | None = None) -> None:
        identity = _identity(request_id)
        reply = await call("executions.stop", self._client._transport.executions.stop(self.identifier, request_id=identity), identity)
        self._observe(reply.execution, identity)

    async def seal(self, *, request_id: str | None = None) -> Outcome:
        """The Sealed Outcome, Returned Once Every Handler Handled Every Row the Sealed Execution Holds.

        After a Broken Follow, Stopped Handlers or Handlers Idle for a Whole reconnect_timeout, Not Every Row Was Handled:
        seal() Logs the Failure Count and the First Failure Once and Still Returns the Outcome.
        """
        identity = _identity(request_id)
        reply = await settle(
            "executions.seal",
            lambda: call("executions.seal", self._client._transport.executions.seal(self.identifier, request_id=identity), identity),
            self._client._reconnect_timeout,
        )
        try:
            result = outcome(reply.outcome)
        except ValueError as error:
            raise invalid("executions.seal", "The Host Returned No Outcome This SDK Knows", request_id=identity) from error
        await self._reactions.settle()
        return result

    async def outcome(self) -> Outcome:
        """The Result So Far; an Execution That Has Not Ended Has None Yet and Is Refused."""
        await self.refresh()
        try:
            return outcome(self._detail.summary.outcome)
        except ValueError as error:
            raise empty("executions.get", f"Read Outcome: {error}", action="Seal the Execution First") from error

    async def parameters(self) -> dict[str, Scalar]:
        """The Values This Execution Ran With."""
        reply = await call(
            "executions.parameters", self._client._transport.executions.parameters(self.identifier, EXECUTION_PARAMETER_SET_INPUTS)
        )
        return parameters(reply.parameters)

    async def criteria(self) -> tuple[CriterionResult, ...]:
        """Every Criterion in Declared Order, With Its Checks Once Evaluated."""
        reply = await call("executions.steps", self._client._transport.executions.steps(self.identifier))
        return criteria(reply.criteria)

    async def artifacts(self) -> tuple[Artifact, ...]:
        """The Files Attached or Captured So Far."""
        listed, scope = self._client._transport.content.artifacts, ArtifactScope(execution_id=self.identifier)
        pages = _pages("content.artifacts.list", lambda at, page: listed.list(scope, at=at, page=page))
        return tuple([artifact(value) async for reply in pages for value in reply.artifacts])

    async def notes(self) -> tuple[Note, ...]:
        listed, selection = (
            self._client._transport.evidence.notes,
            AnnotationSelection(owner=_owner(self.cycle.identifier, self.identifier)),
        )
        pages = _pages("evidence.notes.list", lambda at, page: listed.list(selection, at=at, page=page))
        return tuple([note(value) async for reply in pages for value in reply.notes])

    async def statistics[N: (int, float)](
        self, field: "FieldExpression[N] | FieldExpression[N | None]", *, step: str | None = None
    ) -> Statistics[N]:
        """Summarize One Stream Field, as in `await run.statistics(Rail.voltage)`; Refused While It Has No Values."""
        stream, name = stream_field(field)
        selected = saved_name("Stream", self.streams, stream)
        reply = await call(
            "evidence.statistics",
            self._client._transport.evidence.statistics(
                selected, [], Window(), [], name, step_name(self, step), scope=EvidenceScope(execution_id=self.identifier)
            ),
        )
        if reply.statistics.count == 0:
            raise empty("evidence.statistics", f"{selected}.{name} Has No Values" + ("" if step is None else f" in Step {step}"))
        return statistics(reply.statistics)

    async def evidence(self) -> bytes:
        return await _archive(self._client, EvidenceSubject(execution=self.identifier))

    async def note(self, text: str, *, request_id: str | None = None) -> Note:
        return await create_note(self._client._transport, self.cycle.identifier, self.identifier, text, request_id)

    async def artifact(
        self, name: str, content: bytes | PathLike[str], *, caption: str = "", mime: str = "", request_id: str | None = None
    ) -> Artifact:
        """Attach Bytes or a File; Its Folder Comes From the Name, and Its Type From the Extension Unless mime States It."""
        return await publish_artifact(
            self._client._transport,
            ArtifactScope(execution_id=self.identifier),
            name,
            content,
            caption=caption,
            mime=mime,
            request_id=request_id,
        )

    @overload
    def records[T: Record](self, record: type[T], *, step: str | None = None) -> "RecordsQuery[T]": ...

    @overload
    def records[T: Record](self, record: str, *, step: str | None = None, row_type: type[T]) -> "RecordsQuery[T]": ...

    @overload
    def records(self, record: str, *, step: str | None = None, row_type: None = None) -> "RecordsQuery[Any]": ...

    def records(
        self, record: "type[Record] | str", *, step: str | None = None, row_type: "type[Record] | None" = None
    ) -> "RecordsQuery[Any]":
        """Read a Record's Rows by Its Class, or by an Identifier Known Only at Run Time, Which row_type Types."""
        return RecordsQuery._for_execution(self, record, step=step, row_type=row_type)

    @overload
    def on_record[T: Record](self, record: type[T], handler: Callable[[RecordRow[T]], Awaitable[None] | None]) -> None: ...

    @overload
    def on_record[T: Record](
        self, record: str, handler: Callable[[RecordRow[T]], Awaitable[None] | None], *, row_type: type[T]
    ) -> None: ...

    @overload
    def on_record(self, record: str, handler: Callable[[RecordRow[Any]], Awaitable[None] | None], *, row_type: None = None) -> None: ...

    def on_record(
        self,
        record: "type[Record] | str",
        handler: Callable[[RecordRow[Any]], Awaitable[None] | None],
        *,
        row_type: "type[Record] | None" = None,
    ) -> None:
        """Handle Every Row in Order Until the Execution Closes, Rows Written Late Included."""
        query: RecordsQuery[Any] = RecordsQuery._for_execution(self, record, row_type=row_type)
        self._reactions.add(_Reaction(handler, query.follow))

    @overload
    def on_sample[T: Stream](
        self, stream: type[T], handler: Callable[[SampleRow[T]], Awaitable[None] | None], *, latest: bool = False
    ) -> None: ...

    @overload
    def on_sample[T: Stream](
        self, stream: str, handler: Callable[[SampleRow[T]], Awaitable[None] | None], *, latest: bool = False, row_type: type[T]
    ) -> None: ...

    @overload
    def on_sample(
        self, stream: str, handler: Callable[[SampleRow[Any]], Awaitable[None] | None], *, latest: bool = False, row_type: None = None
    ) -> None: ...

    def on_sample(
        self,
        stream: "type[Stream] | str",
        handler: Callable[[SampleRow[Any]], Awaitable[None] | None],
        *,
        latest: bool = False,
        row_type: "type[Stream] | None" = None,
    ) -> None:
        """Handle Every Sample in Order Until the Execution Stops Running; with latest, the Newest Each Time the Handler Is Free."""
        query: SamplesQuery[Any] = SamplesQuery(self, stream, row_type=row_type)
        self._reactions.add(_Reaction(handler, lambda: query._follow(latest=latest), latest))

    @overload
    def samples[T: Stream](
        self,
        stream: type[T],
        *,
        fields: Sequence[Expression] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
    ) -> "SamplesQuery[T]": ...

    @overload
    def samples[T: Stream](
        self,
        stream: str,
        *,
        fields: Sequence[str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
        row_type: type[T],
    ) -> "SamplesQuery[T]": ...

    @overload
    def samples(
        self,
        stream: str,
        *,
        fields: Sequence[str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
        row_type: None = None,
    ) -> "SamplesQuery[Any]": ...

    def samples(
        self,
        stream: "type[Stream] | str",
        *,
        fields: Sequence[Expression | str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        step: str | None = None,
        row_type: "type[Stream] | None" = None,
    ) -> "SamplesQuery[Any]":
        """Read a Stream's Samples by Its Class, or by an Identifier Known Only at Run Time, Which row_type Types."""
        return SamplesQuery(self, stream, fields=fields, between=between, step=step, row_type=row_type)


@dataclass(eq=False)
class _Reaction:
    """A Handler and the Follow Feeding It; with latest, Only the Newest Row Waits for the Worker."""

    handler: Callable[[Any], Awaitable[None] | None]
    rows: Callable[[], AsyncGenerator[Any]]
    latest: bool = False
    newest: Any = None
    queued: bool = False


class _Reactions:
    """Run One Execution's Handlers on One Worker, in Registration and Arrival Order; a Failure Is Counted, Never Raised."""

    def __init__(self, execution: Execution) -> None:
        self._execution = execution
        self._registered: list[_Reaction] = []
        self._started = False
        self._followers: dict[_Reaction, asyncio.Task[None]] = {}
        self._queue: asyncio.Queue[tuple[_Reaction, Any] | None] = asyncio.Queue(_REACTION_BACKLOG)
        self._worker: asyncio.Task[None] | None = None
        self._taken = 0
        self._failed = 0
        self._first = ""

    def add(self, reaction: _Reaction) -> None:
        if self._execution._client._close_task is not None:
            raise ValueError("React to Evidence: Connect a New Client After Close")
        self._registered.append(reaction)
        if self._started:
            self._follow(reaction)
        elif self._execution._detail.controls.running:
            # The Execution Already Runs, as Last Observed, So Its Handlers Start Without Waiting for watch().
            self.start()

    def start(self) -> None:
        if not self._started:
            self._started = True
            for reaction in self._registered:
                self._follow(reaction)

    async def settle(self) -> None:
        """Wait Until Every Follow Ended and Each Row Was Handled, Then Log the Failures Once Instead of Raising Them.

        The Worker Ends Only Once Every Follow Ended and Its Rows Were Handled, So Only the Worker Is Awaited; a Worker That Took No
        Row for a Whole reconnect_timeout Is Left Running.
        """
        taken = -1
        while (worker := self._worker) is not None and not worker.done() and taken != self._taken:
            taken = self._taken
            await asyncio.wait([worker], timeout=self._execution._client._reconnect_timeout)
        if worker is not None and not worker.done():
            self._fail("Handlers Handled No Row Within reconnect_timeout")
        elif worker is not None and (worker.cancelled() or worker.exception() is not None):
            # A Dead Worker Handles No Further Row, So Its Follows End Too Instead of Waiting on a Full Backlog.
            self._fail(f"Handlers Stopped: {'Cancelled' if worker.cancelled() else worker.exception()}")
            self._worker = None
            for follower in self._followers.values():
                follower.cancel()
        if self._failed:
            _LOG.error("Execution %s: %d Handler Failures, the First: %s", self._execution.identifier, self._failed, self._first)
            self._failed, self._first = 0, ""

    async def cancel(self) -> None:
        tasks = [*self._followers.values(), *([self._worker] if self._worker is not None else [])]
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)

    def _follow(self, reaction: _Reaction) -> None:
        self._execution._client._reactions.add(self)
        self._followers[reaction] = asyncio.create_task(self._pump(reaction))
        if self._worker is None or self._worker.done():
            self._worker = asyncio.create_task(self._work())

    async def _pump(self, reaction: _Reaction) -> None:
        rows = reaction.rows()
        try:
            async for row in rows:
                if reaction.latest:
                    reaction.newest = row
                    if reaction.queued:
                        continue
                    reaction.queued = True
                await self._queue.put((reaction, row))
        except Exception as error:
            self._fail(f"Follow for Handler {_name(reaction)} Ended: {error}")
        finally:
            # Leave Before Cleanup, So a Failing Cleanup Never Keeps the Worker Waiting for This Follow.
            del self._followers[reaction]
            # Wake an Idle Worker So It Ends Once No Follow Remains.
            if self._queue.empty():
                self._queue.put_nowait(None)
            await rows.aclose()

    async def _work(self) -> None:
        thread = ThreadPoolExecutor(1, thread_name_prefix="dokime-reactions")
        try:
            while self._followers or not self._queue.empty():
                item = await self._queue.get()
                self._taken += 1
                if item is not None:
                    await self._handle(thread, *item)
        finally:
            thread.shutdown(wait=False)
            if not self._followers:
                self._execution._client._reactions.discard(self)

    async def _handle(self, thread: ThreadPoolExecutor, reaction: _Reaction, row: object) -> None:
        if reaction.latest:
            row, reaction.queued = reaction.newest, False
        try:
            if inspect.iscoroutinefunction(reaction.handler):
                await reaction.handler(row)
            else:
                await asyncio.get_running_loop().run_in_executor(thread, reaction.handler, row)
        except Exception as error:
            self._fail(f"Handler {_name(reaction)} Failed: {error}", error)

    def _fail(self, failure: str, error: Exception | None = None) -> None:
        # Each Failure Is Logged as It Happens, Reaching Callers That Never Seal; settle() Reports Their Count Once.
        _LOG.error("Execution %s: %s", self._execution.identifier, failure, exc_info=error)
        self._failed += 1
        self._first = self._first or failure


# === Public Functions === #


async def create_note(
    transport: dokime_sdk._generated.client.Client | HostRoot, cycle: str, execution: str | None, text: str, request_id: str | None
) -> Note:
    identity = _identity(request_id)
    reply = await call(
        "evidence.notes.create",
        transport.evidence.notes.create(_owner(cycle, execution), NoteWritable(message=text), request_id=identity),
        identity,
    )
    return note(reply.note)


# === Private Functions === #


def _owner(cycle: str, execution: str | None) -> AnnotationOwner:
    if execution is None:
        return AnnotationOwner(owner=AnnotationOwnerOwner(cycle_id=cycle))
    return AnnotationOwner(owner=AnnotationOwnerOwner(execution=ExecutionNoteOwner(cycle_id=cycle, execution_id=execution)))


async def _pages(operation: str, read: Callable[[harmos.ReadCut | None, harmos.PageRequest], Awaitable[Any]]) -> AsyncIterator[Any]:
    """Every Page of a List at the First One's Read Cut."""
    at: harmos.ReadCut | None = None
    cursor = harmos.PageRequest()
    while True:
        reply = await call(operation, read(at, cursor))
        yield reply
        if not reply.next_page_token:
            return
        if reply.next_page_token == cursor.page_token:
            raise invalid(operation, "The Host Repeated a Page Token")
        at, cursor = reply.resolved_at, harmos.PageRequest(page_token=reply.next_page_token)


def _prompt_field(item: ParameterMessage) -> PromptField:
    return PromptField(
        item.metadata.identifier,
        item.metadata.label,
        item.unit,
        decode(item.expression.literal) if item.HasField("expression") else None,
        tuple(decode(choice) for choice in item.choices),
        item.required,
    )


def _complete(descriptor: Descriptor, value: object) -> None:
    # Unset Fields Read as null, Matching the Host's JSON for Plugin Calls.
    if descriptor.full_name.startswith("google.protobuf.") or not isinstance(value, dict):
        return
    for field in descriptor.fields:
        item = value.setdefault(field.name, None)
        nested = field.message_type
        if nested is None:
            continue
        if nested.GetOptions().map_entry:
            mapped = nested.fields_by_name["value"].message_type
            if mapped is not None:
                for entry in (item or {}).values():
                    _complete(mapped, entry)
        elif field.is_repeated:
            for entry in item or ():
                _complete(nested, entry)
        else:
            _complete(nested, item)


def _cleanup_failure(error: BaseException) -> Failure:
    if isinstance(error, OperationError):
        return error.value
    if isinstance(error, AioRpcError):
        return transport_error("client.close", error).value
    return Failure(
        classification=CLASSIFICATION_PERMANENT,
        code=type(error).__name__,
        message=str(error),
        action="Resolve the Cleanup Failure and Close Again",
        operation="client.close",
    )


def _name(reaction: _Reaction) -> str:
    return getattr(reaction.handler, "__qualname__", repr(reaction.handler))


@contextmanager
def _stop_on_interrupt(execution: Execution) -> Generator[None]:
    """While run() Iterates on the Main Thread, the First Ctrl+C Requests Each Iterating Run's Stop; the Second Raises."""
    if threading.current_thread() is not threading.main_thread():
        yield
        return
    if not _RUNS:
        _PREVIOUS.update((number, signal.signal(number, _interrupt)) for number in _INTERRUPTS)
    _RUNS[execution] = asyncio.get_running_loop()
    try:
        yield
    finally:
        del _RUNS[execution]
        if not _RUNS:
            for number, handler in _PREVIOUS.items():
                signal.signal(number, signal.SIG_DFL if handler is None else handler)
            _PREVIOUS.clear()


def _interrupt(number: int, frame: FrameType | None) -> None:
    for each in _INTERRUPTS:
        signal.signal(each, signal.default_int_handler)
    for execution, loop in _RUNS.items():
        loop.call_soon_threadsafe(_request_stop, execution)


def _request_stop(execution: Execution) -> None:
    stopping = asyncio.ensure_future(_stop(execution))
    _STOPPING.add(stopping)
    stopping.add_done_callback(_STOPPING.discard)


async def _stop(execution: Execution) -> None:
    try:
        await execution.stop()
    except OperationError as error:
        _LOG.warning("Execution %s: Stop on Ctrl+C Failed: %s", execution.identifier, error)


def _identity(request_id: str | None) -> str:
    if request_id == "":
        raise ValueError("Mutate Resource: Supply a Nonempty Request Identity")
    return request_id if request_id is not None else str(uuid4())


def _replace(path: Path, data: bytes) -> None:
    """Write a Sibling Temporary File, Then Rename It Over the Target, So a Failed Save Never Leaves a Partial File."""
    with NamedTemporaryFile(dir=path.parent, prefix=f".{path.name}.", delete=False) as staged:
        try:
            staged.write(data)
            staged.close()
            replace(staged.name, path)
        except BaseException:
            Path(staged.name).unlink(missing_ok=True)
            raise


async def _archive(client: Client, subject: EvidenceSubject) -> bytes:
    async def attempt() -> bytes:
        reply = await call("evidence.archive", client._transport.evidence.archive(subject))
        if not reply.HasField("file"):
            raise invalid("evidence.archive", "The Host Returned No Retained Archive")
        return await download(client._transport, reply.file)

    return await settle("evidence.archive", attempt, client._reconnect_timeout)


# === Entry Point === #

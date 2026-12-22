# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Dokime Execution Operations on the Pinned Harmos Remote Plugin SDK."""

# === Imports === #

# Standard Library Imports
import asyncio
import inspect
import json
import math
import os
from collections.abc import Awaitable, Callable, Mapping, Sequence
from dataclasses import dataclass
from importlib.metadata import distributions, packages_distributions, version
from pathlib import Path
from types import FunctionType
from typing import Any, ClassVar, cast
from urllib.parse import urlsplit
from urllib.request import url2pathname

# Third Party Imports
import harmos
import harmos.plugin
from google.protobuf.message import Message
from harmos import VISIBILITY_PROTECTED, Declarations
from harmos._columns import columns_type
from harmos.plugin import Catalog, Lane, Publisher, Window, collection, observer, operation, publisher, window_observer

# Local Imports
import dokime_sdk.operations
from dokime_sdk._generated.proto.model.v1.record_contracts_pb2 import RecordContract, RecordContracts, StreamContract, StreamContracts
from dokime_sdk._generated.proto.model.v1.suites_pb2 import Suites

from . import _inputs, _logs
from ._authoring import (
    BoundCase,
    Observer,
    Suite,
    TraceabilityEntry,
    _answer,
    _Template,
    bind_suite,
    suite_templates,
)
from ._configuration import load
from ._connection import connect
from ._generated.host import HostOperation, host_requirement
from ._generated.proto.model.v1.metadata_pb2 import Metadata
from ._generated.proto.model.v1.scalar_pb2 import Value
from ._generated.proto.model.v1.secrets_pb2 import SecretsDeclarations
from ._generated.proto.model.v1.traceability_pb2 import TraceabilityContribution
from ._generated.proto.plugin.v1.criteria_pb2 import CriteriaEvaluateRequest, CriteriaEvaluateResponse
from ._generated.proto.plugin.v1.executions_pb2 import (
    ExecutionsCleanupRequest,
    ExecutionsCleanupResponse,
    ExecutionsInitializeRequest,
    ExecutionsInitializeResponse,
)
from ._generated.proto.plugin.v1.steps_pb2 import StepsExecuteRequest, StepsExecuteResponse
from ._generated.proto.plugin.v1.test_cases_pb2 import TestCasesMaterializeRequest, TestCasesMaterializeResponse
from ._generated.proto.plugin.v1.traceability_pb2 import TraceabilityReadRequest, TraceabilityReadResponse
from ._names import build_identifier, build_label
from ._rows import Record, Samples, Stream
from ._values import Scalar, decode, duration, encode, seconds
from .templates._context import Context
from .templates._observers import BinaryObserver, _Follower

# Type Checking Imports

# === Public Exports === #


# === Constants === #

# === Types === #

# === Classes === #


@dataclass
class _Session:
    instance: Any
    case: BoundCase
    origin: bytes


class Plugin:
    identifier: str
    label: ClassVar[str | None] = None
    description: ClassVar[str] = ""
    tags: ClassVar[Sequence[str]] = ()
    attributes: ClassVar[Mapping[str, Scalar]] = {}
    version: ClassVar[str | None] = None
    suites: ClassVar[Sequence[type[Suite]]] = ()
    lanes: ClassVar[Sequence[Lane]] = ()
    observers: ClassVar[Sequence[type[Observer]]] = ()
    """Observers No Template Lists; Those a Template Lists Come With It, as Do Its Records."""
    operations: ClassVar[Sequence[Callable[..., object]]] = ()
    settings: ClassVar[Sequence[type[dokime_sdk.operations.Settings]]] = ()
    secrets: ClassVar[Sequence[dokime_sdk.operations.Secret]] = ()
    failure: ClassVar[Callable[[Exception], harmos.OperationError | None] | None] = None
    resources: ClassVar[Sequence[type[dokime_sdk.operations.Resource]]] = ()

    def __init__(self) -> None:
        _logs.install(type(self).__module__)
        self.identifier = build_identifier(type(self).__name__, getattr(type(self), "identifier", None), class_name=True)
        self._label = self.label if self.label is not None else build_label(type(self).__name__)
        if not self._label.strip():
            raise ValueError(f"Declare Plugin {self.identifier}: Give It a Label")
        self._version = self.version if self.version is not None else _distribution_version(type(self))
        suites = tuple((suite, suite_templates(suite)) for suite in self.suites)
        drafts = [template for _, templates in suites for template in templates]
        # Templates Declare the Observers and Records They Use; the Plugin Lists Only Observers No Template Uses.
        self._observers = tuple(dict.fromkeys((*self.observers, *(item for template in drafts for item in template.observers))))
        self._retired_follows: list[int] = []
        plugin_methods: dict[str, object] = {}
        for cls in reversed(type(self).__mro__):
            plugin_methods.update(vars(cls))
        producers = {name: vars(method)["__dokime_stream__"] for name, method in plugin_methods.items() if _produces(method)}
        self._streams: dict[type[Stream], str] = {}
        for declaration in (*producers.values(), *(stream for item in self._observers for stream in self._observed(item))):
            if declaration in self._streams:
                raise ValueError(f"Declare Stream {declaration.__name__}: Write It From One Observer or @stream Method")
            self._streams[declaration] = build_identifier("", declaration.identifier, prefix=self.identifier)
        # A Template's Own Stream That Nothing Produces Is Written by Its Steps With ctx.sample.
        self._sampled: list[type[Stream]] = []
        for declaration in dict.fromkeys(item for template in drafts for item in template.declared()[0]):
            local = "." not in declaration.identifier or declaration.identifier.startswith(f"{self.identifier}.")
            if local and declaration not in self._streams:
                self._sampled.append(declaration)
                self._streams[declaration] = build_identifier("", declaration.identifier, prefix=self.identifier)
        written = [record for template in drafts for record in template.declared()[1]]
        written += [record for item in self._observers for record in item.records]
        self._records = {record: build_identifier("", record.identifier, prefix=self.identifier) for record in dict.fromkeys(written)}
        for kind, identities in (("Stream", self._streams), ("Record", self._records)):
            owners: dict[str, type] = {}
            for declaration, identity in identities.items():
                if owners.setdefault(identity, declaration) is not declaration:
                    raise ValueError(
                        f"Declare {kind} {declaration.__name__}: {owners[identity].__name__} Already Uses {identity}; State Another identifier"
                    )
        self._suites = tuple(bind_suite(suite, templates, self.identifier, self._streams, self._records) for suite, templates in suites)
        self._operations = tuple(self.operations)
        self._secrets = tuple(self.secrets)
        self._resources = tuple(self.resources)
        for resource in self._resources:
            if not isinstance(resource, type) or not issubclass(resource, dokime_sdk.operations.Resource):
                raise TypeError("Build Plugin: Declare Resource Classes in resources")
        if len(self._resources) != len(set(self._resources)):
            raise ValueError("Build Plugin: Declare Each Resource Class Once")
        self._resource_locks = {item: asyncio.Lock() for item in self._resources}
        self._resource_values: dict[type[dokime_sdk.operations.Resource], dokime_sdk.operations.Resource] = {}
        self._resources_closed = False
        self._settings = tuple(self.settings)
        for settings in self._settings:
            if not isinstance(settings, type) or not issubclass(settings, dokime_sdk.operations.Settings):
                raise TypeError("Build Plugin: Declare Settings Classes in settings")
        if len(self._settings) != len(set(self._settings)):
            raise ValueError("Build Plugin: Declare Each Settings Class Once")
        self._settings_values: dict[type[dokime_sdk.operations.Settings], dokime_sdk.operations.Settings] = {}
        self._sessions: dict[tuple[str, str], _Session] = {}
        templates = [template for suite in self._suites for template in suite.templates]
        for name, identifiers in (
            ("suite", [item.identifier for item in self._suites]),
            ("template", [item.identifier for item in templates]),
            ("secret", [item.identifier for item in self._secrets]),
        ):
            if any(not item for item in identifiers) or len(identifiers) != len(set(identifiers)):
                raise ValueError(f"Build Plugin: Supply Unique, Nonempty {name.title()} Identifiers")
        methods: dict[str, Callable[..., Awaitable[object]]] = {}
        operation_identities = []
        for index, function in enumerate(self._operations):
            if not isinstance(function, FunctionType) or not hasattr(function, "__dokime_operation__"):
                raise TypeError("Build Plugin: List Decorated Plain Functions in operations")
            explicit, _ = vars(function)["__dokime_operation__"]
            identity = build_identifier(function.__name__, explicit, prefix=self.identifier)
            operation_identities.append(identity)
            methods[f"external_{index}"] = dokime_sdk.operations._bind_operation(function, self, identity)
        if len(operation_identities) != len(set(operation_identities)):
            raise ValueError("Build Plugin: Give Every Operation a Unique Identifier")
        for index, template in enumerate(templates):
            methods[f"materialize_{index}"] = self._materialize(template)
            if template.definition().HasField("initialize"):
                methods[f"initialize_{index}"] = self._execution(template, "initialize")
            methods[f"cleanup_{index}"] = self._execution(template, "cleanup")
            lifecycle: Sequence[tuple[str, Sequence[Any]]] = (("step", template.steps), ("criterion", template.criteria))
            for kind, definitions in lifecycle:
                for position, definition in enumerate(definitions):
                    methods[f"{kind}_{index}_{position}"] = self._execution(
                        template, kind, definition.handler, definition.policy, definition.replay_safe
                    )
        requires = tuple(host_requirement(item) for item in HostOperation)
        for index, (name, declaration) in enumerate(producers.items()):
            methods[f"plugin_stream_{index}"] = self._stream(name, declaration)
        for index, declaration in enumerate(self._observers):
            methods[f"observer_{index}"] = self._observer(declaration)
        methods["initialize"] = self._lifecycle("initialize")
        methods["finalize"] = self._lifecycle("finalize")
        metadata = Metadata(
            identifier=self.identifier,
            label=self._label,
            description=self.description,
            tags=list(self.tags),
            attributes={name: encode(value) for name, value in self.attributes.items()},
        )
        contributions: list[Message] = [metadata]
        if self._suites:
            contributions.append(Suites(suites=[item.definition() for item in self._suites]))
            _inputs.register(self.identifier, self._suites, methods, contributions)
        if self._records:
            contributions.append(
                RecordContracts(
                    records=[
                        RecordContract(
                            metadata={"identifier": identity, "label": record.label},
                            message=record._message().DESCRIPTOR.full_name,
                            fields=record._contracts(),
                        )
                        for record, identity in self._records.items()
                    ],
                )
            )
        if self._streams:
            contributions.append(
                StreamContracts(streams=[self._stream_contract(declaration, identity) for declaration, identity in self._streams.items()])
            )
        if self._secrets:
            contributions.append(SecretsDeclarations(secrets=[item._definition() for item in self._secrets]))
        if type(self).traceability is not Plugin.traceability:
            read = f"{self.identifier}.traceability.read"
            methods["traceability"] = self._traceability(read)
            contributions.append(TraceabilityContribution(read=read))
        adapter = type("DokimeOperations", (), methods)()
        catalog = Catalog(
            adapter,
            requires=requires,
            sections=contributions,
            settings=[field._definition(name) for item in self._settings for name, field in item._fields().items()],
            messages=[row._message() for row in (*self._records, *self._sampled)],
        )
        self._plugin = harmos.plugin.Plugin(
            id=self.identifier,
            version=self._version,
            register=catalog.register,
            lanes=tuple(self.lanes),
            failure_mapper=type(self).failure,
        )

        self._plugin.declarations()

    def declarations(self) -> Declarations:
        return self._plugin.declarations()

    async def initialize(self, ctx: dokime_sdk.operations.Context) -> None:
        pass

    async def traceability(self, ctx: dokime_sdk.operations.Context) -> Sequence[TraceabilityEntry]:
        """Return Defaults the Host Reads Once per Plugin Start for Every Execution."""
        return ()

    async def finalize(self, ctx: dokime_sdk.operations.Context) -> None:
        pass

    async def serve(self) -> None:
        """Run From Launch Credentials, Pairing Configuration or Standalone Defaults."""
        launched = "HARMOS_HOST_ENDPOINT" in os.environ or "HARMOS_LAUNCH_TOKEN" in os.environ
        if launched:
            try:
                await self._plugin.run()
            except asyncio.CancelledError:
                pass
            finally:
                await self._close_resources()
            return
        values = load()
        remote = os.environ.get("DOKIME_REMOTE", values.get("DOKIME_REMOTE", ""))
        client = await connect(remote) if remote else None
        endpoint: harmos.plugin.Endpoint | None = None
        termination: asyncio.Task[bool] | None = None
        try:
            if client is None:
                endpoint = await self._activate()
            else:
                registered = await client.plugins.register(self)
                endpoint = cast(harmos.plugin.Endpoint, registered._endpoint)
            termination = asyncio.create_task(endpoint.server.wait_for_termination())
            await asyncio.shield(termination)
        except asyncio.CancelledError:
            pass
        finally:
            try:
                if client is not None:
                    await client.close()
                elif endpoint is not None:
                    await endpoint.stop()
            finally:
                await self._close_resources()
            if termination is not None:
                await termination

    async def _activate(self, address: str | None = None) -> harmos.plugin.Endpoint:
        if address == "":
            raise ValueError("Start Plugin: Supply a Nonempty Listener Address")
        return await self._plugin.start("127.0.0.1:0" if address is None else address)

    def _traceability(self, identity: str) -> Callable[..., Awaitable[Message]]:
        async def execute(adapter: object, transport: harmos.plugin.Context, request: TraceabilityReadRequest) -> Message:
            context = dokime_sdk.operations.Context(transport, self)
            entries = await _logs.run(context, self.traceability, context)
            return TraceabilityReadResponse(entries=[entry._definition() for entry in entries])

        return operation(
            identity,
            request=TraceabilityReadRequest,
            response=TraceabilityReadResponse,
            visibility=VISIBILITY_PROTECTED,
        )(execute)

    def _materialize(self, template: _Template) -> Callable[..., Awaitable[Message]]:
        async def execute(adapter: object, transport: harmos.plugin.Context, request: TestCasesMaterializeRequest) -> Message:
            try:
                transport.scope()
            except harmos.OperationError as error:
                if error.value.code != "scope_required":
                    raise
            else:
                raise ValueError("Materialize Test Case: Execution Scope Must Be Empty")
            if request.template != template.identifier:
                raise ValueError("Materialize Test Case: Supply the Bound Template Without an Execution Scope")
            return TestCasesMaterializeResponse(test_case=_build(template, request.parameters).message)

        return operation(
            template._lifecycle["materialize"],
            request=TestCasesMaterializeRequest,
            response=TestCasesMaterializeResponse,
            visibility=VISIBILITY_PROTECTED,
        )(execute)

    def _execution(
        self,
        template: _Template,
        kind: str,
        handler: Callable[..., object] | None = None,
        policy: dokime_sdk.operations.OperationPolicy | None = None,
        replay_safe: bool = False,
    ) -> Callable[..., Awaitable[Message]]:
        contracts: dict[str, tuple[type[Message], type[Message]]] = {
            "step": (StepsExecuteRequest, StepsExecuteResponse),
            "criterion": (CriteriaEvaluateRequest, CriteriaEvaluateResponse),
            "initialize": (ExecutionsInitializeRequest, ExecutionsInitializeResponse),
            "cleanup": (ExecutionsCleanupRequest, ExecutionsCleanupResponse),
        }
        request_type, response_type = contracts[kind]

        async def execute(
            adapter: object,
            transport: harmos.plugin.Context,
            request: StepsExecuteRequest | CriteriaEvaluateRequest | ExecutionsInitializeRequest | ExecutionsCleanupRequest,
        ) -> Message:
            if not request.execution or transport.scope() != request.execution:
                raise ValueError(f"{kind.title()} Execution: Execution and Harmos Scope Must Agree")
            origin = request.origin
            if (
                origin.WhichOneof("kind") != "plugin_run"
                or not origin.plugin_run.plugin
                or origin.plugin_run.template != template.identifier
                or origin.plugin_run.test_case != request.test_case
            ):
                raise ValueError(f"{kind.title()} Execution: Origin and Frozen Test Case Must Agree")
            key = (template.identifier, request.execution)
            session = self._sessions.get(key)
            if session is None:
                case = _build(template, request.test_case.parameters)
                if case.message != request.test_case:
                    raise ValueError(
                        f"Run {template.identifier}: Create the Case Again; "
                        "Its Materializer No Longer Builds the Same Case From These Parameters"
                    )
                session = _Session(template.instance(), case, origin.SerializeToString(deterministic=True))
                self._sessions[key] = session
            if session.case.message != request.test_case or session.origin != origin.SerializeToString(deterministic=True):
                raise ValueError(f"{kind.title()} Execution: Frozen Definition Changed")
            try:
                context = Context(
                    transport,
                    self,
                    template,
                    request.test_case,
                    termination=request.termination if isinstance(request, ExecutionsCleanupRequest) else None,
                )
                if template.parameters is not None:
                    values = {name: decode(value) for name, value in request.test_case.parameters.items()}
                    session.instance.parameters = template.parameters._holding(await context._download(values))
                function = handler or template._methods.get(kind)
                arguments: Mapping[str, object] = {}
                if kind in ("step", "criterion"):
                    item_identity = getattr(request, kind)
                    function, arguments = session.case.bindings[kind, item_identity]
                    if function is not handler:
                        raise ValueError(f"{kind.title()} Execution: Item Belongs to Another Operation")
                result = await _logs.run(context, function, session.instance, context, **arguments) if function is not None else None
                if kind == "criterion":
                    return _answer(result)
                return response_type()
            finally:
                if kind == "cleanup":
                    self._sessions.pop(key, None)

        identity = template.resolve(handler) if handler is not None else template._lifecycle[kind]
        return operation(
            identity,
            request=request_type,
            response=response_type,
            visibility=VISIBILITY_PROTECTED,
            policy=policy._definition() if policy is not None else None,
            replay_safe=replay_safe,
        )(execute)

    def _observed(self, declaration: type[Observer]) -> Sequence[type[Stream]]:
        """The Streams an Observer Writes, Once Its Declaration Is Complete."""
        if not isinstance(declaration, type) or not issubclass(declaration, Observer):
            raise TypeError("Declare Observers: List Observer Classes in observers")
        where = f"Declare Observer {declaration.__name__}"
        if any(not (isinstance(item, type) and issubclass(item, Record)) for item in declaration.records):
            raise TypeError(f"{where}: List Record Classes in records")
        if not declaration.streams:
            raise ValueError(f"{where}: List the Streams It Writes, as in streams = (Rail,)")
        if any(not (isinstance(item, type) and issubclass(item, Stream)) for item in declaration.streams):
            raise TypeError(f"{where}: List Stream Classes in streams")
        if len(declaration.streams) > 1 and declaration._windowed():
            raise ValueError(f"{where}: Sample Several Streams One Tick at a Time, Without window")
        if issubclass(declaration, _Follower):
            if not isinstance(getattr(declaration, "source", None), harmos.Source):
                raise TypeError(f"{where}: Give It a source")
            # Bytes From Several Files Cannot Be Joined Meaningfully; Newest Keeps One File per Include.
            if issubclass(declaration, BinaryObserver) and not _one_file(declaration.source):
                raise ValueError(f"{where}: Give It One File, a Path Without Includes or .newest() of One Include")
        return declaration.streams

    def _stream_contract(self, declaration: type[Stream], identity: str) -> StreamContract:
        contract = StreamContract(identifier=identity, fields=declaration._contracts())
        if declaration in self._sampled:
            columns_type(declaration._message(), identity)
            contract.label, contract.row = declaration.label, declaration._message().DESCRIPTOR.full_name
        return contract

    def _observer(self, declaration: type[Observer]) -> Callable[..., Awaitable[object]]:
        interval = declaration.interval
        if not math.isfinite(seconds(interval)) or seconds(interval) <= 0:
            raise ValueError(f"Declare Observer {declaration.__name__}: Supply a Positive interval, in Seconds or a timedelta")
        instance: Observer | None = None

        async def start(transport: harmos.plugin.Context) -> None:
            nonlocal instance
            instance = declaration()

        async def stop(transport: harmos.plugin.Context) -> None:
            nonlocal instance
            closing, instance = instance, None
            if closing is not None:
                await closing.close()

        async def read(transport: harmos.plugin.Context, *arguments: Window) -> object:
            if instance is None:
                raise ValueError("Sample Observer: Start Sampling Before Requesting a Window")
            context = dokime_sdk.operations.Context(transport, self)
            return await _logs.run(context, instance._sample, context, *arguments)

        options: dict[str, Any] = {
            "interval": duration(interval),
            "interval_setting": declaration.interval_setting,
            "window_setting": declaration.window_setting,
            "on_start": start,
            "on_stop": stop,
            "strict": declaration.strict,
        }
        if len(declaration.streams) > 1:
            identities = {item: self._streams[item] for item in declaration.streams}
            names = ", ".join(item.__name__ for item in declaration.streams)

            async def sample_several(adapter: object, transport: harmos.plugin.Context) -> list[tuple[str, Message]]:
                result = await read(transport)
                rows: list[tuple[str, Message]] = []
                for row in result if isinstance(result, tuple | list) else (result,):
                    if not isinstance(row, Stream) or type(row) not in identities:
                        raise TypeError(
                            f"Sample {declaration.__name__}: Return Rows of {names}, or an Empty Tuple, Not {type(row).__name__}"
                        )
                    rows.append((identities[type(row)], row._encode()))
                return rows

            members = [harmos.plugin.Stream(identity, item._message(), description=item.label) for item, identity in identities.items()]
            return collection(streams=members, **options)(sample_several)
        (stream,) = declaration.streams
        identity = self._streams[stream]

        async def sample(adapter: object, transport: harmos.plugin.Context, *arguments: Window) -> Message:
            result = await read(transport, *arguments)
            if arguments:
                if (count := stream._count(result)) != arguments[0].count:
                    raise ValueError(
                        f"Sample {stream.__name__}: Return {arguments[0].count} Samples, One per Instant of the Window, Not {count}"
                    )
                return stream._columns(identity, cast(Samples, result))
            if type(result) is not stream:
                raise TypeError(f"Sample {declaration.__name__}: Return One {stream._instead_of(result)}")
            return result._encode()

        options |= {"row": stream._message(), "description": stream.label}
        if declaration._windowed():
            return window_observer(identity, columns=columns_type(stream._message(), identity), **options)(sample)
        return observer(identity, **options)(sample)

    def _stream(self, name: str, declaration: type[Stream]) -> Callable[..., Awaitable[None]]:

        async def publish(adapter: object, transport: harmos.plugin.Context, publisher: Publisher) -> None:
            context = dokime_sdk.operations.Context(transport, self)

            async def produce() -> None:
                async for result in getattr(self, name)(context):
                    if type(result) is not declaration:
                        raise TypeError(f"Produce Stream {name}: Yield {declaration._instead_of(result)}")
                    await _logs.flush()
                    await publisher.publish(result._encode())

            await _logs.run(context, produce)

        return publisher(self._streams[declaration], row=declaration._message(), description=declaration.label)(publish)

    def _lifecycle(self, name: str) -> Callable[..., Awaitable[None]]:
        async def invoke(adapter: object, transport: harmos.plugin.Context) -> None:
            context = dokime_sdk.operations.Context(transport, self)
            try:
                if name == "initialize":
                    self._resources_closed = False
                    self._settings_values.clear()
                    # The Host Forgot Every Follow When the Previous Activation Stopped.
                    self._retired_follows.clear()

                    async def initialize() -> None:
                        try:
                            if self._settings:
                                snapshot = await transport.settings()
                                self._settings_values = {item: item(snapshot.value) for item in self._settings}
                            await self.initialize(context)
                        except BaseException:
                            await self._close_resources()
                            raise

                    await _logs.run(context, initialize)
                else:

                    async def finalize() -> None:
                        try:
                            await self.finalize(context)
                        finally:
                            await self._close_resources()

                    await _logs.run(context, finalize)
            finally:
                if name == "finalize":
                    self._sessions.clear()

        return invoke

    async def _close_resources(self) -> None:
        self._resources_closed = True
        failures = []
        for lock in self._resource_locks.values():
            async with lock:
                pass
        while self._resource_values:
            resource, value = self._resource_values.popitem()
            try:
                await value.close()
            except Exception as error:
                failures.append(f"{resource.__name__}: {type(error).__name__}: {error}")
        self._settings_values.clear()
        if failures:
            raise harmos.OperationError(
                "permanent",
                code="cleanup_failed",
                message=f"Close Plugin Resources: {'; '.join(failures)}",
                action="Resolve Each Release Failure, Then Restart",
            )


# === Public Functions === #


# === Private Functions === #


def _produces(member: object) -> bool:
    """Whether a Plugin Member Is a Method `@stream` Decorated."""
    return isinstance(member, FunctionType) and hasattr(member, "__dokime_stream__")


def _build(template: _Template, parameters: Mapping[str, Value]) -> BoundCase:
    """Materialize From the Host-Resolved Values; the Case Echoes Their Wire Form, Never a Re-Encoding."""
    case = template.build({key: decode(value) for key, value in parameters.items()})
    case.message.ClearField("parameters")
    for key, value in parameters.items():
        case.message.parameters[key].CopyFrom(value)
    return case


def _distribution_version(plugin: type[Plugin]) -> str:
    owners = packages_distributions().get(plugin.__module__.split(".")[0], ())
    if len(owners) == 1:
        return version(owners[0])
    # Editable Wheels May List Only Their Import Hook, Not the Source Package.
    source = Path(inspect.getfile(plugin)).resolve()
    versions = []
    for distribution in distributions():
        direct_url = json.loads(distribution.read_text("direct_url.json") or "{}")
        if direct_url.get("dir_info", {}).get("editable") is not True:
            continue
        url = urlsplit(direct_url["url"])
        if url.scheme != "file":
            continue
        directory = Path(url2pathname(url.path)).resolve()
        if source.is_relative_to(directory):
            versions.append((len(directory.parts), distribution.version))
    if versions:
        depth = max(depth for depth, _ in versions)
        nearest = [value for candidate, value in versions if candidate == depth]
        if len(nearest) == 1:
            return nearest[0]
    raise ValueError("Build Plugin: Install Its Owning Distribution or Declare version on the Plugin Class")


def _one_file(source: harmos.Source) -> bool:
    """Whether a Source Selects at Most One File: No Includes, or the Newest of One Include."""
    selection = source.message
    return not selection.include or selection.newest and len(selection.include) == 1


# === Entry Point === #

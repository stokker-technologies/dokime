# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Composed Suite Definitions and Python Authoring Decorators."""

# === Imports === #

# Standard Library Imports
import inspect
from collections.abc import Callable, Mapping, Sequence
from copy import copy
from dataclasses import KW_ONLY, dataclass, field
from datetime import timedelta
from fractions import Fraction
from types import FunctionType
from typing import TYPE_CHECKING, Any, ClassVar, cast

# Third Party Imports
from google.protobuf.message import Message

from dokime_sdk._generated.proto.model.v1.documents_pb2 import Document as DocumentMessage
from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk._generated.proto.model.v1.expressions_pb2 import DataExpression, TransformExpression
from dokime_sdk._generated.proto.model.v1.plots_pb2 import Plot
from dokime_sdk._generated.proto.model.v1.suites_pb2 import TestCaseTemplate

# Local Imports
from ._generated.proto.model.v1.execution_pb2 import CriterionCheck, CriterionChecks
from ._generated.proto.model.v1.prompts_pb2 import PROMPT_ARCHETYPE_CHOICE, Prompt
from ._generated.proto.model.v1.scalar_pb2 import Value
from ._generated.proto.model.v1.suites_pb2 import Suite as SuiteMessage
from ._generated.proto.model.v1.traceability_pb2 import TraceabilityEntry as TraceabilityEntryMessage
from ._generated.proto.plugin.v1.criteria_pb2 import CriteriaEvaluateResponse
from ._names import build_identifier, build_label
from ._parameters import Parameter, Parameters
from ._parameters import declared as declared_parameters
from ._rows import Record, Stream
from ._values import Scalar, encode

# Type Checking Imports
if TYPE_CHECKING:
    from . import operations, templates
    from .templates._documents import Document

# === Public Exports === #


# === Constants === #


# === Types === #

# === Classes === #


class Observer:
    """Reads One Instrument Every Interval; Created Anew for Each Sampling Period.

    `async def sample(self, ctx)` returns one row of the stream it lists. With a third argument, `window`, it answers
    `window.count` samples at once: a list of rows, or one array per field.
    """

    streams: ClassVar[Sequence[type[Stream]]] = ()
    records: ClassVar[Sequence[type[Record]]] = ()
    interval: ClassVar[float | timedelta] = 1.0
    interval_setting: ClassVar[str] = ""
    window_setting: ClassVar[str] = ""
    strict: ClassVar[bool] = False
    """End the Execution at the First Failed Sample; by Default a Failed Sample Stays a Noted Hole and Sampling Continues."""

    def __init_subclass__(cls) -> None:
        super().__init_subclass__()
        sample = vars(cls).get("sample")
        if sample is not None:
            require_async(sample, f"Declare Observer {cls.__name__}")

    async def _sample(self, ctx: "operations.Context", *arguments: object) -> object:
        return await getattr(self, "sample")(ctx, *arguments)

    @classmethod
    def _windowed(cls) -> bool:
        """Whether `sample` Takes a Window, So One Call Answers Several Samples."""
        sample = getattr(cls, "sample", None)
        if sample is None:
            raise TypeError(f"Declare Observer {cls.__name__}: Write async def sample(self, ctx)")
        return len(inspect.signature(sample).parameters) > 2

    async def close(self) -> None:
        pass


@dataclass(frozen=True)
class Step:
    """One Step of a Case, as in `Step("Channel 2", self.measure, identifier="channel_2", arguments={"channel": 2})`."""

    label: str
    handler: Callable[..., object]
    _: KW_ONLY
    identifier: str | None = None
    """Its Name Within the Case; by Default the Handler's, So Steps Sharing a Handler Each State Their Own."""
    arguments: Mapping[str, object] = field(default_factory=dict)


@dataclass(frozen=True)
class Criterion:
    """One Criterion of a Case, as in `Criterion("Channel 2", self.settled, identifier="channel_2", arguments={"channel": 2})`."""

    label: str
    handler: Callable[..., object]
    _: KW_ONLY
    identifier: str | None = None
    arguments: Mapping[str, object] = field(default_factory=dict)


@dataclass(frozen=True)
class Check:
    """A Value a Criterion Judged, as in `Check("Ripple", ripple, max=20.0, unit="mV")` or `Check("Firmware", version, equals="1.4.2")`.

    Limits are inclusive, numbers compare exactly, and a value that is not a number fails.
    """

    label: str
    value: Scalar
    _: KW_ONLY
    min: float | Fraction | None = None
    max: float | Fraction | None = None
    equals: Scalar = None
    unit: str = ""

    def __bool__(self) -> bool:
        # `Check(...) and Check(...)` Would Silently Keep Only One of Them.
        raise TypeError(f"Check {self.label}: Dokime Judges It After the Criterion Returns; Return Several Checks as a List")


def _answer(result: object) -> CriteriaEvaluateResponse:
    if isinstance(result, bool):
        return CriteriaEvaluateResponse(passed=result)
    checks = [result] if isinstance(result, Check) else result
    if not isinstance(checks, (list, tuple)) or not all(isinstance(check, Check) for check in checks):
        raise TypeError(f"Evaluate Criterion: Return a bool, a Check or a List of Checks, Not {type(result).__name__}")

    def given(value: Scalar) -> Value | None:
        return None if value is None else encode(value)

    return CriteriaEvaluateResponse(
        checks=CriterionChecks(
            checks=[
                CriterionCheck(
                    label=check.label,
                    value=encode(check.value),
                    min=given(check.min),
                    max=given(check.max),
                    equals=given(check.equals),
                    unit=check.unit,
                )
                for check in cast(Sequence[Check], checks)
            ]
        )
    )


@dataclass(frozen=True)
class Case:
    """What One Parameters Value Runs, Returned by `@materialize`; Whatever It Leaves Out Stays as the Template Declares."""

    _: KW_ONLY
    steps: Sequence[Step] | None = None
    criteria: Sequence[Criterion] | None = None
    streams: Sequence[type[Stream]] | None = None


@dataclass(frozen=True)
class _DeclaredStep:
    label: str
    handler: Callable[..., object]
    identifier: str | None = None
    repeatable: bool = False
    policy: "operations.OperationPolicy | None" = None
    replay_safe: bool = False


@dataclass(frozen=True)
class _DeclaredCriterion:
    label: str
    handler: Callable[..., object]
    identifier: str | None = None
    policy: "operations.OperationPolicy | None" = None
    replay_safe: bool = False


@dataclass(frozen=True)
class TraceabilityEntry:
    """One Line of the Traceability Card, as in `TraceabilityEntry("Serial Number", "A1024", identifier="serial")`."""

    label: str
    value: Scalar
    _: KW_ONLY
    identifier: str
    unit: str = ""
    section: str = ""
    source: str = ""

    def _definition(self) -> TraceabilityEntryMessage:
        return TraceabilityEntryMessage(
            metadata={"identifier": self.identifier, "label": self.label},
            value=encode(self.value),
            source=self.source,
            unit=self.unit,
            section=self.section,
        )


@dataclass(frozen=True)
class PromptDeclaration:
    value: Prompt
    identifier: str | None = None


@dataclass
class _Template:
    instance: type
    label: str = ""
    identifier: str | None = None
    steps: Sequence[_DeclaredStep] = ()
    criteria: Sequence[_DeclaredCriterion] = ()
    parameters: type[Parameters] | None = field(init=False)
    observers: Sequence[type[Observer]] = ()
    streams: Sequence[type[Stream]] = ()
    records: Sequence[type[Record]] = ()
    documents: Mapping[str, "Document"] = field(default_factory=dict)
    prompts: Sequence[PromptDeclaration] = field(init=False)
    _methods: dict[str, Any] = field(init=False, repr=False)
    _identifiers: dict[int, str] = field(default_factory=dict, init=False, repr=False)
    _streams: dict[type[Stream], str] = field(default_factory=dict, init=False, repr=False)
    _records: dict[type[Record], str] = field(default_factory=dict, init=False, repr=False)
    _stream_names: dict[str, str] = field(default_factory=dict, init=False, repr=False)
    _record_names: dict[str, str] = field(default_factory=dict, init=False, repr=False)
    _lifecycle: dict[str, str] = field(default_factory=dict, init=False, repr=False)
    _prompts: dict[int, Prompt] = field(default_factory=dict, init=False, repr=False)
    _documents: dict[str, DocumentMessage] = field(default_factory=dict, init=False, repr=False)
    _root: str = field(default="", init=False, repr=False)

    def __post_init__(self) -> None:
        self._methods = {}
        for cls in reversed(self.instance.__mro__):
            self._methods.update(vars(cls))
        for member in self._methods.values():
            if isinstance(member, Parameter):
                raise ValueError("Declare Parameter: Move It to the Template's Parameters Class")
        self.parameters = declared_parameters(self.instance)
        self.steps = tuple(self.steps) + tuple(
            method.__dokime_step__ for method in self._methods.values() if hasattr(method, "__dokime_step__")
        )
        self.criteria = tuple(self.criteria) + tuple(
            method.__dokime_criterion__ for method in self._methods.values() if hasattr(method, "__dokime_criterion__")
        )
        if any(hasattr(method, "__dokime_stream__") for method in self._methods.values()):
            raise ValueError("Declare Stream: Place Producers on the Plugin and Select Them With streams")
        listed = (("observers", self.observers, Observer), ("streams", self.streams, Stream), ("records", self.records, Record))
        for name, items, kind in listed:
            for item in items:
                if not (isinstance(item, type) and issubclass(item, kind)):
                    raise TypeError(f"Build Template {self.instance.__name__}: List {kind.__name__} Classes in {name}")
        if sum(bool(getattr(method, "__dokime_materialize__", False)) for method in self._methods.values()) > 1:
            raise ValueError("Build Template: Declare Exactly One Custom Materializer")
        self.prompts = tuple(member for member in self._methods.values() if isinstance(member, PromptDeclaration))

    def declared(self) -> tuple[tuple[type[Stream], ...], tuple[type[Record], ...]]:
        """Every Stream and Record This Template Uses: Its Own and Those Its Observers Write."""
        streams = [stream for observer in self.observers for stream in observer.streams]
        records = [record for observer in self.observers for record in observer.records]
        return tuple(dict.fromkeys((*streams, *self.streams))), tuple(dict.fromkeys((*self.records, *records)))

    def bind(self, prefix: str, root: str, streams: Mapping[type[Stream], str], records: Mapping[type[Record], str]) -> "_Template":
        bound = copy(self)
        bound._root = root
        bound.identifier = build_identifier(self.instance.__name__, self.identifier, prefix=prefix, root=root, class_name=True)
        bound._identifiers = {}
        bound._lifecycle = {name: build_identifier(name, prefix=bound.identifier) for name in ("materialize", "initialize", "cleanup")}
        bound._prompts = {}
        own, written = self.declared()
        bound._streams = {stream: streams.get(stream, stream.identifier) for stream in own}
        bound._records = {record: records[record] for record in written}
        # Another Plugin's Stream Keeps the Qualified Identifier Its Declaration States.
        # Documents Name Streams and Records by Their Local Identifiers; Every Declaration of the Plugin May Appear in One.
        bound._stream_names = {stream.identifier: identity for stream, identity in (*streams.items(), *bound._streams.items())}
        bound._record_names = {record.identifier: identity for record, identity in records.items()}
        names: list[str] = []
        declarations: list[tuple[object, str, str | None]] = []
        members: tuple[_DeclaredStep | _DeclaredCriterion, ...] = (*self.steps, *self.criteria)
        for item in members:
            declarations.append((item.handler, getattr(item.handler, "__name__", ""), item.identifier))
        for name, member in self._methods.items():
            if isinstance(member, PromptDeclaration):
                declarations.append((member, name, member.identifier))
        for member, name, explicit in declarations:
            qualified = build_identifier(name, explicit, prefix=bound.identifier, root=root)
            names.append(qualified)
            bound._identifiers[id(member)] = qualified
        if len(names) != len(set(names)) or len(declarations) != len({id(member) for member, _, _ in declarations}):
            raise ValueError("Build Plugin: Give Every Template Member a Unique Declaration and Identifier")
        if any(name in bound._lifecycle.values() for name in names):
            raise ValueError("Build Plugin: Rename Members That Collide with Lifecycle Operations")

        def bind_document(declaration: "Document") -> DocumentMessage:
            document = DocumentMessage()
            document.CopyFrom(declaration.message)
            local = document.metadata.identifier
            if not local:
                raise ValueError("Bind Document: Declare a Nonempty Local Identifier")
            document.metadata.identifier = build_identifier(local, local, prefix=bound.identifier, root=root)
            bound.qualify(document)
            return document

        bound._documents = {name: bind_document(document) for name, document in self.documents.items()}
        for prompt in self.prompts:
            value = Prompt()
            value.CopyFrom(prompt.value)
            value.metadata.identifier = bound.resolve(prompt)
            value.owner_suite = prefix
            value.template = bound.identifier
            bound._prompts[id(prompt)] = value
        return bound

    def qualify(self, document: Message) -> None:
        """Give Every Stream and Record a Document Reads by Its Local Name the Name It Is Stored Under."""
        streams, records = self._stream_names, self._record_names
        pending = [document]
        while pending:
            value = pending.pop()
            if isinstance(value, DataExpression) and value.WhichOneof("kind") == "stream":
                value.stream.identifier = streams.get(value.stream.identifier, value.stream.identifier)
            if isinstance(value, DataExpression) and value.WhichOneof("kind") == "record":
                value.record.identifier = records.get(value.record.identifier, value.record.identifier)
            if isinstance(value, TransformExpression) and value.WhichOneof("kind") == "time_between":
                value.time_between = records.get(value.time_between, value.time_between)
            if isinstance(value, TransformExpression) and value.WhichOneof("kind") == "at":
                value.at.record_type = records.get(value.at.record_type, value.at.record_type)
            if isinstance(value, Plot):
                markers = [records.get(identifier, identifier) for identifier in value.marker_records]
                del value.marker_records[:]
                value.marker_records.extend(markers)
            for descriptor, child in value.ListFields():
                if descriptor.message_type is None:
                    continue
                if descriptor.is_repeated:
                    pending.extend(child.values() if descriptor.message_type.GetOptions().map_entry else child)
                else:
                    pending.append(child)

    def resolve(self, declaration: object) -> str:
        if isinstance(declaration, type) and issubclass(declaration, (Stream, Record)):
            identity = self._streams.get(declaration) if issubclass(declaration, Stream) else self._records.get(declaration)
            if identity is None:
                kind = "Stream" if issubclass(declaration, Stream) else "Record"
                raise ValueError(
                    f"Select {kind} {declaration.__name__}: List It, or the Observer That Writes It, on {self.instance.__name__}"
                )
            return identity
        identity = self._identifiers.get(id(getattr(declaration, "__func__", declaration)))
        if identity is None:
            raise ValueError("Resolve Declaration: Supply a Member of This Template")
        return identity

    def definition(self) -> TestCaseTemplate:
        value = TestCaseTemplate(
            metadata={"identifier": self.identifier, "label": self.label or build_label(self.instance.__name__)},
            materialize=self._lifecycle["materialize"],
            cleanup=self._lifecycle["cleanup"],
            parameters=[item._definition() for item in (self.parameters or Parameters)._parameters.values()],
            execution_document=self._documents.get("execution_document"),
            cycle_document=self._documents.get("cycle_document"),
        )
        if self._methods.get("initialize") is not TestTemplate.initialize:
            value.initialize = self._lifecycle["initialize"]
        # Declare the Procedure on the Template So Catalogs Show It Before Materialization.
        for declared in self.steps:
            entry = value.steps.add(
                metadata={"identifier": self.resolve(declared.handler), "label": declared.label},
                operation=self.resolve(declared.handler),
            )
            entry.repeatable = declared.repeatable
        return value

    def build(self, parameters: Mapping[str, Scalar]) -> "BoundCase":
        case = Case()
        custom = next((method for method in self._methods.values() if getattr(method, "__dokime_materialize__", False)), None)
        if custom is not None:
            instance = self.instance()
            if self.parameters is not None:
                instance.parameters = self.parameters._holding(parameters)
            case = custom(instance)
            if inspect.iscoroutine(case):
                case.close()
                raise TypeError("Materialize Test Case: Use a Synchronous, Pure Materializer")
            if not isinstance(case, Case):
                raise TypeError(f"Materialize Test Case: Return a Case From {self.instance.__name__}.{custom.__name__}")
        return BoundCase(self, case, parameters)


class TestTemplate:
    """One Test: Its Steps, Criteria, Data and Documents.

    Annotate `parameters: SweepParameters` in the body to take parameters; every handler reads them from
    `self.parameters`, from the materializer and `initialize` on.
    """

    identifier: ClassVar[str | None] = None
    label: ClassVar[str | None] = None
    execution_document: ClassVar["Document | None"] = None
    cycle_document: ClassVar["Document | None"] = None
    observers: ClassVar[Sequence[type[Observer]]] = ()
    """What This Template Samples; Their Streams and Records Come With Them."""
    streams: ClassVar[Sequence[type[Stream]]] = ()
    """Data No Observer Here Reads: Another Plugin's Stream, or One a `@stream` Method Produces."""
    records: ClassVar[Sequence[type[Record]]] = ()
    """The Records Its Steps Write."""

    def __init_subclass__(cls) -> None:
        super().__init_subclass__()
        declared_parameters(cls)

    def __init__(self) -> None:
        pass

    async def initialize(self, ctx: "templates.Context") -> None:
        pass

    async def cleanup(self, ctx: "templates.Context") -> None:
        pass


class Suite:
    identifier: ClassVar[str | None] = None
    label: ClassVar[str | None] = None
    templates: ClassVar[Sequence[type[TestTemplate]]] = ()

    def __init__(self) -> None:
        pass


@dataclass(frozen=True)
class _Suite:
    identifier: str
    templates: tuple[_Template, ...]
    label: str

    def definition(self) -> SuiteMessage:
        return SuiteMessage(
            metadata={"identifier": self.identifier, "label": self.label},
            templates=[item.definition() for item in self.templates],
        )


class BoundCase:
    """A Case Under the Identifiers the Host Freezes, With the Handler and Arguments Behind Each Item."""

    def __init__(self, template: _Template, case: Case, parameters: Mapping[str, Scalar]) -> None:
        self._template = template
        streams = template._streams if case.streams is None else case.streams
        self.message = TestCase(
            parameters={key: encode(value) for key, value in parameters.items()},
            streams=[template.resolve(stream) for stream in dict.fromkeys(streams)],
        )
        self.bindings: dict[tuple[str, str], tuple[Callable[..., object], Mapping[str, object]]] = {}
        declared_steps = [Step(item.label, item.handler) for item in template.steps]
        for step in declared_steps if case.steps is None else case.steps:
            definition, identity, operation = self._bind("step", step, template.steps)
            self.message.steps.add(
                metadata={"identifier": identity, "label": step.label}, operation=operation, repeatable=definition.repeatable
            )
        declared_criteria = [Criterion(item.label, item.handler) for item in template.criteria]
        for criterion in declared_criteria if case.criteria is None else case.criteria:
            _, identity, operation = self._bind("criterion", criterion, template.criteria)
            self.message.criteria.add(metadata={"identifier": identity, "label": criterion.label}, operation=operation)

    def _bind[D: (_DeclaredStep, _DeclaredCriterion)](self, kind: str, item: Step | Criterion, declared: Sequence[D]) -> tuple[D, str, str]:
        action = f"Materialize {kind.title()} {item.label}"
        handler = getattr(item.handler, "__func__", item.handler)
        definition = next((entry for entry in declared if entry.handler is handler), None)
        if definition is None:
            raise ValueError(f"{action}: Pass a Method of {self._template.instance.__name__} Decorated With @{kind}")
        try:
            inspect.signature(handler).bind(None, None, **item.arguments)
        except TypeError as error:
            raise TypeError(f"{action}: Pass the Arguments Its Handler Takes; {error}") from error
        operation = self._template.resolve(handler)
        identity = (
            operation
            if item.identifier is None
            else build_identifier("", item.identifier, prefix=self._template.identifier, root=self._template._root)
        )
        if (kind, identity) in self.bindings:
            raise ValueError(f"{action}: Give It an identifier No Other {kind.title()} of the Case Has, Not {identity}")
        self.bindings[kind, identity] = (handler, dict(item.arguments))
        return definition, identity, operation


# === Public Functions === #


def prompt(text: str, *, choices: Sequence[str] = (), label: str = "", identifier: str | None = None) -> PromptDeclaration:
    value = Prompt(archetype=PROMPT_ARCHETYPE_CHOICE, message=text, metadata={"label": label or text})
    for index, choice in enumerate(choices or ("OK",)):
        value.actions.add(identifier=str(index), label=choice)
    return PromptDeclaration(value, identifier)


def step[**P, R](
    label: str,
    *,
    identifier: str | None = None,
    repeatable: bool = False,
    policy: "operations.OperationPolicy | None" = None,
    replay_safe: bool = False,
) -> Callable[[Callable[P, R]], Callable[P, R]]:
    def decorate(handler: Callable[P, R]) -> Callable[P, R]:
        if not isinstance(handler, FunctionType):
            raise TypeError("Register Definition: Supply a Function")
        require_async(handler, f"Declare Step {handler.__name__}")
        vars(handler)["__dokime_step__"] = _DeclaredStep(label, handler, identifier, repeatable, policy, replay_safe)
        return handler

    return decorate


def criterion[**P, R](
    label: str, *, identifier: str | None = None, policy: "operations.OperationPolicy | None" = None, replay_safe: bool = False
) -> Callable[[Callable[P, R]], Callable[P, R]]:
    def decorate(handler: Callable[P, R]) -> Callable[P, R]:
        if not isinstance(handler, FunctionType):
            raise TypeError("Register Definition: Supply a Function")
        require_async(handler, f"Declare Criterion {handler.__name__}")
        vars(handler)["__dokime_criterion__"] = _DeclaredCriterion(label, handler, identifier, policy, replay_safe)
        return handler

    return decorate


def materialize[**P, R](handler: Callable[P, R]) -> Callable[P, R]:
    if not isinstance(handler, FunctionType):
        raise TypeError("Register Materializer: Supply a Function")
    vars(handler)["__dokime_materialize__"] = True
    return handler


def stream[**P, R](declaration: type[Stream]) -> Callable[[Callable[P, R]], Callable[P, R]]:
    """Produce a Stream Whenever Its Rows Arrive: Decorate an `async def` Plugin Method That Yields Them."""
    if not (isinstance(declaration, type) and issubclass(declaration, Stream)):
        raise TypeError("Declare Stream: Pass the Stream Class the Method Yields, as in @stream(Rail)")

    def decorate(handler: Callable[P, R]) -> Callable[P, R]:
        if not isinstance(handler, FunctionType) or not inspect.isasyncgenfunction(handler):
            raise TypeError(f"Declare Stream {declaration.__name__}: Decorate an async def Method That Yields Its Rows")
        vars(handler)["__dokime_stream__"] = declaration
        return cast(Callable[P, R], handler)

    return decorate


def require_async(handler: object, action: str) -> None:
    if not inspect.iscoroutinefunction(handler):
        raise TypeError(f"{action}: Write It as async def, and Run Blocking Calls With await asyncio.to_thread(...)")


# === Private Functions === #


def frozen_step(case: TestCase, template: str, step: str, *, operation: str = "") -> str:
    """The Step of a Frozen Case a Caller Names, by Its Identifier Within the Case or by the Operation of Its Handler."""
    local = {item.metadata.identifier: item.metadata.identifier.removeprefix(f"{template}.") for item in case.steps}
    found = [
        item.metadata.identifier
        for item in case.steps
        if (item.operation == operation if operation else step in (item.metadata.identifier, local[item.metadata.identifier]))
    ]
    if len(found) == 1:
        return found[0]
    choices = ", ".join(local[identity] for identity in found or local) or "None"
    if found:
        raise ValueError(f"Select Step {step}: Several Steps Run It, So Name One by Its Identifier: {choices}")
    raise ValueError(f"Select Step {step}: Name a Step This Case Runs: {choices}")


def suite_templates(declaration: type[Suite]) -> tuple[_Template, ...]:
    if not isinstance(declaration, type) or not issubclass(declaration, Suite):
        raise TypeError("Build Plugin: List Suite Classes in suites")
    templates = []
    for item in tuple(declaration.templates):
        if not isinstance(item, type) or not issubclass(item, TestTemplate):
            raise TypeError("Build Suite: List TestTemplate Classes in templates")
        template = _Template(
            item,
            item.label or build_label(item.__name__),
            item.identifier,
            documents={
                name: document
                for name, document in (("execution_document", item.execution_document), ("cycle_document", item.cycle_document))
                if document is not None
            },
            observers=tuple(item.observers),
            streams=tuple(item.streams),
            records=tuple(item.records),
        )
        templates.append(template)
    return tuple(templates)


def bind_suite(
    declaration: type[Suite],
    templates: Sequence[_Template],
    prefix: str,
    streams: Mapping[type[Stream], str],
    records: Mapping[type[Record], str],
) -> _Suite:
    identity = build_identifier(declaration.__name__, declaration.identifier, prefix=prefix, class_name=True)
    bound = tuple(template.bind(identity, prefix, streams, records) for template in templates)
    return _Suite(identity, bound, declaration.label or build_label(declaration.__name__))


# === Entry Point === #

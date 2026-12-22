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
import re
from collections.abc import Callable, Mapping, Sequence
from copy import copy, deepcopy
from dataclasses import KW_ONLY, dataclass, field
from types import FunctionType, MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar, TypeVar, cast

# Third Party Imports
from google.protobuf.message import Message

from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk._generated.proto.model.v1.expressions_pb2 import DataExpression, TransformExpression
from dokime_sdk._generated.proto.model.v1.plots_pb2 import Plot
from dokime_sdk._generated.proto.model.v1.suites_pb2 import TestCaseTemplate

# Local Imports
from ._generated.proto.model.v1.execution_pb2 import Step as StepMessage
from ._generated.proto.model.v1.prompts_pb2 import PROMPT_ARCHETYPE_CHOICE, Prompt
from ._generated.proto.model.v1.suites_pb2 import Suite as SuiteMessage
from ._generated.proto.model.v1.traceability_pb2 import TraceabilityEntry as TraceabilityEntryMessage
from ._parameters import Parameter, Parameters
from ._payloads import Payload, message_type
from ._values import Scalar, encode

# Type Checking Imports
if TYPE_CHECKING:
    from . import operations, templates
    from .templates._documents import Document
    from .templates._plots import Expression

# === Public Exports === #


# === Constants === #


# === Types === #

# === Classes === #


class Observer[T: Payload = float]:
    """Plugin Sampling State, Created Anew for Each Sampling Period."""

    __type_params__: ClassVar[tuple[TypeVar, ...]]

    identifier: ClassVar[str | None] = None
    label: ClassVar[str | None] = None
    row: type[T] = cast(type[T], float)
    interval_ms: ClassVar[float] = 1000
    interval_setting: ClassVar[str] = ""
    window_setting: ClassVar[str] = ""
    strict: ClassVar[bool] = False
    """End the Execution at the First Failed Sample; by Default a Failed Sample Stays a Noted Hole and Sampling Continues."""
    columns: ClassVar[type[Message] | None] = None
    plots: ClassVar[Sequence["templates.Plot"]] = ()

    @classmethod
    def field(cls, name: str = "value") -> "Expression":
        from .templates._plots import Expression

        identifier = build_identifier(cls.__name__, cls.identifier, class_name=True)
        return Expression(DataExpression(stream={"identifier": identifier, "field": name}))

    def _sample(self, ctx: "operations.Context", *arguments: object) -> object:
        return getattr(self, "sample")(ctx, *arguments)

    async def close(self) -> None:
        pass


@dataclass(frozen=True)
class Step:
    label: str
    handler: Callable[..., object]
    identifier: str | None = None
    repeatable: bool = False
    policy: "operations.OperationPolicy | None" = None
    replay_safe: bool = False


@dataclass(frozen=True)
class Criterion:
    label: str
    handler: Callable[..., object]
    identifier: str | None = None
    policy: "operations.OperationPolicy | None" = None
    replay_safe: bool = False


@dataclass(frozen=True)
class Stream[T: Payload = float]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    identifier: str | None = None
    row: type[T] = field(default_factory=lambda: cast(type[T], float))
    label: str = ""

    def field(self, name: str = "value") -> "Expression":
        from .templates._plots import Expression

        return Expression(DataExpression(stream={"identifier": self.identifier, "field": name}))


@dataclass(frozen=True)
class Record[T: Payload]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    row: type[T]
    _: KW_ONLY
    identifier: str
    label: str = ""

    def __post_init__(self) -> None:
        message_type(self.row)

    def field(self, name: str = "value") -> "Expression":
        from .templates._plots import Expression

        return Expression(DataExpression(record={"identifier": self.identifier, "field": name}))

    def time_since(self, other: "Record[Any]") -> "Expression":
        return self.field()._transform(TransformExpression(time_between=other.identifier))


@dataclass(frozen=True)
class TraceabilityEntry:
    identifier: str
    _: KW_ONLY
    value: Scalar
    label: str = ""
    unit: str = ""
    section: str = ""

    def _definition(self, *, source: str = "") -> TraceabilityEntryMessage:
        return TraceabilityEntryMessage(
            metadata={"identifier": self.identifier, "label": self.label or self.identifier},
            value=encode(self.value),
            source=source,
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
    steps: Sequence[Step] = ()
    criteria: Sequence[Criterion] = ()
    parameters: type[Parameters] | None = None
    streams: Sequence[type[Observer[Any]] | Stream[Any]] = ()
    records: Sequence[Record[Any]] = ()
    execution_document: "Document | None" = None
    cycle_document: "Document | None" = None
    prompts: Sequence[PromptDeclaration] = field(init=False)
    _methods: dict[str, Any] = field(init=False, repr=False)
    _identifiers: dict[int, str] = field(default_factory=dict, init=False, repr=False)
    _lifecycle: dict[str, str] = field(default_factory=dict, init=False, repr=False)
    _prompts: dict[int, Prompt] = field(default_factory=dict, init=False, repr=False)
    _matches: Mapping[Any, Record[Any]] = field(default_factory=dict, init=False, repr=False)
    _root: str = field(default="", init=False, repr=False)

    def __post_init__(self) -> None:
        self._methods = {}
        for cls in reversed(self.instance.__mro__):
            self._methods.update(vars(cls))
        for member in self._methods.values():
            if isinstance(member, Parameter):
                raise ValueError("Declare Parameter: Move It to the Template's Parameters Class")
            if isinstance(member, Record):
                raise ValueError("Declare Record: List It in the Template's records")
            if isinstance(member, Stream) or isinstance(member, type) and issubclass(member, Observer):
                raise ValueError("Declare Stream: List It in the Template's streams")
        if self.parameters is not None and not (isinstance(self.parameters, type) and issubclass(self.parameters, Parameters)):
            raise TypeError("Build Template: Declare a Parameters Subclass in parameters")
        self.steps = tuple(self.steps) + tuple(
            method.__dokime_step__ for method in self._methods.values() if hasattr(method, "__dokime_step__")
        )
        self.criteria = tuple(self.criteria) + tuple(
            method.__dokime_criterion__ for method in self._methods.values() if hasattr(method, "__dokime_criterion__")
        )
        if any(hasattr(method, "__dokime_stream__") for method in self._methods.values()):
            raise ValueError("Declare Stream: Place Producers on the Plugin and Select Them With streams")
        for stream in self.streams:
            if isinstance(stream, type) and issubclass(stream, Observer):
                continue
            if (
                not isinstance(stream, Stream)
                or not stream.identifier
                or not re.fullmatch(r"[a-z0-9_]+(?:\.[a-z0-9_]+)+", stream.identifier)
            ):
                raise ValueError("Use Template Stream: Supply an Observer Class or a Qualified Stream")
        if sum(bool(getattr(method, "__dokime_materialize__", False)) for method in self._methods.values()) > 1:
            raise ValueError("Build Template: Declare Exactly One Custom Materializer")
        self.prompts = tuple(member for member in self._methods.values() if isinstance(member, PromptDeclaration))

    def bind(self, prefix: str, root: str, record_ids: Mapping[str, str]) -> "_Template":
        bound = copy(self)
        bound._root = root
        bound.identifier = build_identifier(self.instance.__name__, self.identifier, prefix=prefix, root=root, class_name=True)
        bound._identifiers = {}
        bound._lifecycle = {name: build_identifier(name, prefix=bound.identifier) for name in ("materialize", "initialize", "cleanup")}
        bound._prompts = {}
        stream_ids = {}
        for stream in self.streams:
            if isinstance(stream, type):
                local = build_identifier(stream.__name__, stream.identifier, class_name=True)
                identity = build_identifier(stream.__name__, stream.identifier, prefix=root, class_name=True)
                bound._identifiers[id(stream)] = identity
                stream_ids[local] = identity
        names: list[str] = []
        declarations: list[tuple[object, str, str | None]] = []
        members: tuple[Step | Criterion, ...] = (*self.steps, *self.criteria)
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

        def bind_document(declaration: "Document | None") -> "Document | None":
            if declaration is None:
                return None
            document = deepcopy(declaration)
            local = document.message.metadata.identifier
            if not local:
                raise ValueError("Bind Document: Declare a Nonempty Local Identifier")
            qualified = build_identifier(local, local, prefix=bound.identifier, root=root)
            bound._identifiers[id(declaration)] = qualified
            document.message.metadata.identifier = qualified
            pending: list[Message] = [document.message]
            while pending:
                value = pending.pop()
                if isinstance(value, DataExpression) and value.WhichOneof("kind") == "stream":
                    value.stream.identifier = stream_ids.get(value.stream.identifier, value.stream.identifier)
                if isinstance(value, DataExpression) and value.WhichOneof("kind") == "record":
                    value.record.identifier = record_ids.get(value.record.identifier, value.record.identifier)
                if isinstance(value, TransformExpression) and value.WhichOneof("kind") == "time_between":
                    value.time_between = record_ids.get(value.time_between, value.time_between)
                if isinstance(value, TransformExpression) and value.WhichOneof("kind") == "at":
                    value.at.record_type = record_ids.get(value.at.record_type, value.at.record_type)
                if isinstance(value, Plot):
                    markers = [record_ids.get(identifier, identifier) for identifier in value.marker_records]
                    del value.marker_records[:]
                    value.marker_records.extend(markers)
                for descriptor, child in value.ListFields():
                    if descriptor.message_type is None:
                        continue
                    if descriptor.is_repeated:
                        pending.extend(child.values() if descriptor.message_type.GetOptions().map_entry else child)
                    else:
                        pending.append(child)
            return document

        bound.execution_document = bind_document(self.execution_document)
        bound.cycle_document = bind_document(self.cycle_document)
        for prompt in self.prompts:
            value = Prompt()
            value.CopyFrom(prompt.value)
            value.metadata.identifier = bound.resolve(prompt)
            value.owner_suite = prefix
            value.template = bound.identifier
            bound._prompts[id(prompt)] = value
        return bound

    def resolve(self, declaration: object) -> str:
        member = getattr(declaration, "__func__", declaration)
        if isinstance(member, Stream) and any(member is stream for stream in self.streams):
            assert member.identifier is not None
            return member.identifier
        identity = self._identifiers.get(id(member))
        if identity is None:
            raise ValueError("Resolve Declaration: Supply a Member of This Template")
        return identity

    def record(self, declaration: object) -> Record[Any]:
        """The Record to Read: a Text Observer Stands for the Matches It Writes."""
        record = self._matches.get(declaration) if isinstance(declaration, type) else declaration
        if not isinstance(record, Record):
            raise TypeError("Read Records: Select a Record or Text Observer This Plugin Declares; Other Observers Write Samples Only")
        return record

    def definition(self) -> TestCaseTemplate:
        value = TestCaseTemplate(
            metadata={"identifier": self.identifier, "label": self.label or build_label(self.instance.__name__)},
            materialize=self._lifecycle["materialize"],
            cleanup=self._lifecycle["cleanup"],
            parameters=[item._definition() for item in (self.parameters or Parameters)._fields().values()],
            execution_document=self.execution_document.message if self.execution_document else None,
            cycle_document=self.cycle_document.message if self.cycle_document else None,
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

    def build(self, parameters: Mapping[str, Scalar]) -> "Materialization":
        case = Materialization(self, parameters)
        custom = next((method for method in self._methods.values() if getattr(method, "__dokime_materialize__", False)), None)
        if custom is not None:
            result = custom(self.instance(), case, (self.parameters or Parameters)(case.parameters))
            if inspect.isawaitable(result):
                if inspect.iscoroutine(result):
                    result.close()
                raise TypeError("Materialize Test Case: Use a Synchronous, Pure Materializer")
            return case
        for value in self.steps:
            case.step(value.label, value.handler, identifier=None)
        for criterion in self.criteria:
            case.criterion(criterion.label, criterion.handler, identifier=None)
        return case


class TestTemplate:
    identifier: ClassVar[str | None] = None
    label: ClassVar[str | None] = None
    execution_document: ClassVar["Document | None"] = None
    cycle_document: ClassVar["Document | None"] = None
    parameters: ClassVar[type[Parameters] | None] = None
    streams: ClassVar[Sequence[type[Observer[Any]] | Stream[Any]]] = ()
    records: ClassVar[Sequence[Record[Any]]] = ()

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


class Materialization:
    def __init__(self, template: _Template, parameters: Mapping[str, Scalar]) -> None:
        self.template = template
        self.parameters: Mapping[str, Scalar] = MappingProxyType(deepcopy(parameters))
        self.message = TestCase(
            parameters={key: encode(value) for key, value in parameters.items()},
            streams=list(dict.fromkeys(template.resolve(item) for item in template.streams)),
        )
        self.bindings: dict[tuple[str, str], tuple[Callable[..., object], dict[str, object]]] = {}

    def step(self, label: str, handler: Callable[..., object], *, identifier: str | None = None, **arguments: object) -> None:
        self._add("step", label, handler, identifier, arguments)

    def criterion(self, label: str, handler: Callable[..., object], *, identifier: str | None = None, **arguments: object) -> None:
        self._add("criterion", label, handler, identifier, arguments)

    def _add(self, kind: str, label: str, handler: Callable[..., object], identifier: str | None, arguments: dict[str, object]) -> None:
        handler = getattr(handler, "__func__", handler)
        definitions = self.template.steps if kind == "step" else self.template.criteria
        definition = next((item for item in definitions if item.handler is handler), None)
        if definition is None:
            raise ValueError(f"Materialize {kind.title()}: Declare the Handler on This Template Before Adding It")
        identity = (
            self.template.resolve(handler)
            if identifier is None
            else build_identifier(getattr(handler, "__name__", ""), identifier, prefix=self.template.identifier, root=self.template._root)
        )
        if not identity or (kind, identity) in self.bindings:
            raise ValueError(f"Materialize {kind.title()}: Supply a Unique, Nonempty Local Identifier: {identity}")
        operation = self.template.resolve(handler)
        entries = self.message.steps if kind == "step" else self.message.criteria
        value = entries.add(metadata={"identifier": identity, "label": label}, operation=operation)
        if isinstance(definition, Step) and isinstance(value, StepMessage):
            value.repeatable = definition.repeatable
        self.bindings[kind, identity] = (handler, arguments)


# === Public Functions === #


def build_identifier(
    name: str, explicit: str | None = None, *, prefix: str | None = None, root: str | None = None, class_name: bool = False
) -> str:
    if explicit is not None:
        local = explicit
    else:
        if class_name:
            name = re.sub(r"(?:TestTemplate|Plugin|Suite)$", "", name)
        name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
        name = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name)
        local = name.lower()
    if not re.fullmatch(r"[a-z0-9_]+(?:\.[a-z0-9_]+)*", local):
        raise ValueError("Build Plugin: Supply Nonempty Lowercase Declaration Identifier Segments")
    if explicit is not None and (root or prefix) and local.startswith(f"{root or prefix}."):
        return local
    return f"{prefix}.{local}" if prefix else local


def prompt(
    text: str | Prompt,
    *,
    choices: Sequence[str] = (),
    label: str = "",
    identifier: str | None = None,
) -> PromptDeclaration:
    value = Prompt()
    if isinstance(text, Prompt):
        value.CopyFrom(text)
        if identifier is None and value.metadata.identifier:
            identifier = value.metadata.identifier
    else:
        value.archetype = PROMPT_ARCHETYPE_CHOICE
        value.message = text
        value.metadata.label = label or text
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
        vars(handler)["__dokime_step__"] = Step(label, handler, identifier, repeatable, policy, replay_safe)
        return handler

    return decorate


def criterion[**P, R](
    label: str, *, identifier: str | None = None, policy: "operations.OperationPolicy | None" = None, replay_safe: bool = False
) -> Callable[[Callable[P, R]], Callable[P, R]]:
    def decorate(handler: Callable[P, R]) -> Callable[P, R]:
        if not isinstance(handler, FunctionType):
            raise TypeError("Register Definition: Supply a Function")
        vars(handler)["__dokime_criterion__"] = Criterion(label, handler, identifier, policy, replay_safe)
        return handler

    return decorate


def materialize[**P, R](handler: Callable[P, R]) -> Callable[P, R]:
    if not isinstance(handler, FunctionType):
        raise TypeError("Register Materializer: Supply a Function")
    vars(handler)["__dokime_materialize__"] = True
    return handler


def stream[**P, R](label: str, *, identifier: str | None = None, row: type[Payload] = float) -> Callable[[Callable[P, R]], Callable[P, R]]:
    if not label.strip():
        raise ValueError("Declare Stream: Give It a Label")
    message_type(row)

    def decorate(handler: Callable[P, R]) -> Callable[P, R]:
        if not isinstance(handler, FunctionType):
            raise TypeError("Register Definition: Supply a Function")
        vars(handler)["__dokime_stream__"] = Stream(identifier, row, label)
        return handler

    return decorate


def build_label(name: str) -> str:
    name = re.sub(r"(?:TestTemplate|Plugin|Suite)$", "", name)
    name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1 \2", name)
    name = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", name)
    words = name.replace("_", " ").split()
    minor = {"a", "an", "the", "and", "but", "or", "nor", "as", "at", "by", "for", "in", "of", "on", "per", "to", "via"}
    return " ".join(
        word if word.isupper() else word.lower() if 0 < index < len(words) - 1 and word.lower() in minor else word.capitalize()
        for index, word in enumerate(words)
    )


# === Private Functions === #


def bind_suite(declaration: type[Suite], prefix: str, record_ids: Mapping[str, str]) -> _Suite:
    if not isinstance(declaration, type) or not issubclass(declaration, Suite):
        raise TypeError("Build Plugin: List Suite Classes in suites")
    identity = build_identifier(declaration.__name__, declaration.identifier, prefix=prefix, class_name=True)
    templates = []
    for item in tuple(declaration.templates):
        if not isinstance(item, type) or not issubclass(item, TestTemplate):
            raise TypeError("Build Suite: List TestTemplate Classes in templates")
        template = _Template(
            item,
            item.label or build_label(item.__name__),
            item.identifier,
            execution_document=item.execution_document,
            cycle_document=item.cycle_document,
            parameters=item.parameters,
            streams=tuple(item.streams),
            records=tuple(item.records),
        ).bind(identity, prefix, record_ids)
        templates.append(template)
    return _Suite(identity, tuple(templates), declaration.label or build_label(declaration.__name__))


# === Entry Point === #

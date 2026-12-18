# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Typed Product Operations With Request and Reply Models."""

# === Imports === #

# Standard Library Imports
import inspect
import math
import re
from collections.abc import Awaitable, Callable, Coroutine
from dataclasses import dataclass
from datetime import timedelta
from enum import IntEnum
from functools import partial
from types import FunctionType, NoneType
from typing import TYPE_CHECKING, Any, Protocol, cast, get_type_hints

# Third Party Imports
import harmos
from harmos import plugin
from harmos.plugin import reply_type

# Local Imports
from . import _context, _logs, _messages, _payloads
from ._authoring import build_identifier

# Type Checking Imports
if TYPE_CHECKING:
    from ._plugin import Plugin


# === Public Exports === #

Context = _context.Context
StreamSubscription = _context.StreamSubscription
Model = _payloads.Model
Payload = _payloads.Payload
Request = _payloads.Request

OperationError = harmos.OperationError


# === Constants === #

# === Types === #

# === Classes === #


class _Declare(Protocol):
    """Declares an Async Handler Taking ctx and a Request[Reply] Model, So Type Checkers Flag Another Request."""

    def __call__[Q: Request[Any], R: Model | None](
        self, handler: Callable[[Context, Q], Coroutine[Any, Any, R]], /
    ) -> Callable[[Context, Q], Coroutine[Any, Any, R]]: ...


class Visibility(IntEnum):
    PRIVATE = int(harmos.VISIBILITY_PRIVATE)
    PROTECTED = int(harmos.VISIBILITY_PROTECTED)
    PUBLIC = int(harmos.VISIBILITY_PUBLIC)


@dataclass(frozen=True)
class RetryPolicy:
    total_attempts: int
    initial: timedelta = timedelta()
    maximum: timedelta | None = None
    deterministic_jitter: bool = False

    def __post_init__(self) -> None:
        if type(self.total_attempts) is not int or self.total_attempts < 1:
            raise ValueError("Declare Retry Policy: Supply Positive total_attempts")


@dataclass(frozen=True)
class OperationPolicy:
    timeout: timedelta | None = None
    attempt_timeout: timedelta | None = None
    cancellation_timeout: timedelta | None = None
    retries: RetryPolicy | None = None

    @classmethod
    def no_retry(cls) -> "OperationPolicy":
        """One Attempt and No Backoff; the Callee's Declared Timeouts Still Apply."""
        return cls(retries=RetryPolicy(total_attempts=1))

    def __post_init__(self) -> None:
        for duration in (self.timeout, self.attempt_timeout, self.cancellation_timeout):
            if duration is not None and (not math.isfinite(duration.total_seconds()) or duration <= timedelta()):
                raise ValueError("Declare Operation Policy: Supply Positive Finite Durations")

    def _validate(self, operation: str) -> None:
        if self.retries is None or self.retries.total_attempts == 1:
            return
        if not math.isfinite(self.retries.initial.total_seconds()) or self.retries.initial <= timedelta():
            raise ValueError(f"Declare Operation {operation}: Set retries.initial to a Positive Finite Backoff")
        if self.retries.maximum is not None and self.retries.maximum < self.retries.initial:
            raise ValueError(f"Declare Operation {operation}: Set retries.maximum at Least retries.initial")

    def _definition(self) -> _messages.OperationPolicy:
        value = _messages.OperationPolicy()
        for name in ("timeout", "attempt_timeout", "cancellation_timeout"):
            duration = getattr(self, name)
            if duration is not None:
                getattr(value, name).FromTimedelta(duration)
        if self.retries is not None:
            value.retries.total_attempts = self.retries.total_attempts
            if self.retries.total_attempts > 1:
                value.retries.initial.FromTimedelta(self.retries.initial)
            if self.retries.maximum is not None:
                value.retries.maximum.FromTimedelta(self.retries.maximum)
            value.retries.deterministic_jitter = self.retries.deterministic_jitter
        return value


@dataclass(frozen=True)
class Setting:
    title: str
    description: str
    default: harmos.SettingValue
    minimum: harmos.SettingValue | None = None
    maximum: harmos.SettingValue | None = None
    choices: tuple[harmos.SettingValue, ...] = ()
    required: bool = False

    @staticmethod
    def flag(title: str, *, default: bool, description: str = "", choices: tuple[bool, ...] = (), required: bool = False) -> bool:
        return cast(
            bool,
            Setting(
                title,
                description,
                harmos.SettingValue(flag=default),
                choices=tuple(harmos.SettingValue(flag=item) for item in choices),
                required=required,
            ),
        )

    @staticmethod
    def integer(
        title: str,
        *,
        default: int,
        min: int | None = None,
        max: int | None = None,
        description: str = "",
        choices: tuple[int, ...] = (),
        required: bool = False,
    ) -> int:
        return cast(
            int,
            Setting(
                title,
                description,
                harmos.SettingValue(integer=default),
                harmos.SettingValue(integer=min) if min is not None else None,
                harmos.SettingValue(integer=max) if max is not None else None,
                choices=tuple(harmos.SettingValue(integer=item) for item in choices),
                required=required,
            ),
        )

    @staticmethod
    def number(
        title: str,
        *,
        default: float,
        min: float | None = None,
        max: float | None = None,
        description: str = "",
        choices: tuple[float, ...] = (),
        required: bool = False,
    ) -> float:
        return cast(
            float,
            Setting(
                title,
                description,
                harmos.SettingValue(number=default),
                harmos.SettingValue(number=min) if min is not None else None,
                harmos.SettingValue(number=max) if max is not None else None,
                choices=tuple(harmos.SettingValue(number=item) for item in choices),
                required=required,
            ),
        )

    @staticmethod
    def text(title: str, *, default: str, description: str = "", choices: tuple[str, ...] = (), required: bool = False) -> str:
        return cast(
            str,
            Setting(
                title,
                description,
                harmos.SettingValue(text=default),
                choices=tuple(harmos.SettingValue(text=item) for item in choices),
                required=required,
            ),
        )

    @staticmethod
    def duration(
        title: str,
        *,
        default: timedelta,
        min: timedelta | None = None,
        max: timedelta | None = None,
        description: str = "",
        choices: tuple[timedelta, ...] = (),
        required: bool = False,
    ) -> timedelta:
        value = harmos.SettingValue()
        value.duration.FromTimedelta(default)
        minimum = harmos.SettingValue() if min is not None else None
        maximum = harmos.SettingValue() if max is not None else None
        if minimum is not None and min is not None:
            minimum.duration.FromTimedelta(min)
        if maximum is not None and max is not None:
            maximum.duration.FromTimedelta(max)
        encoded_choices = []
        for item in choices:
            encoded = harmos.SettingValue()
            encoded.duration.FromTimedelta(item)
            encoded_choices.append(encoded)
        return cast(timedelta, Setting(title, description, value, minimum, maximum, tuple(encoded_choices), required))

    def _definition(self, name: str) -> harmos.SettingDeclaration:
        return harmos.SettingDeclaration(
            name=name,
            title=self.title,
            description=self.description,
            default=self.default,
            minimum=self.minimum,
            maximum=self.maximum,
            choices=self.choices,
            required=self.required,
        )

    def __get__(self, instance: "Settings | None", owner: "type[Settings]") -> object:
        if instance is None:
            return self
        for name, declaration in owner._fields().items():
            if declaration is self:
                return instance._values[name]
        raise ValueError("Read Settings: Declare the Setting on a Settings Class")

    def __set__(self, instance: "Settings", value: object) -> None:
        raise AttributeError("Change Settings: Save Values on the Host, Then Retry or Restart the Plugin")


class Settings:
    """Typed Settings Read From One Activation Snapshot."""

    def __init__(self, values: harmos.SettingValues) -> None:
        self._values: dict[str, object] = {}
        for name, declaration in self._fields().items():
            if name not in values.values:
                raise ValueError(f"Read Settings: Configure {name}, Then Retry the Plugin")
            value = values.values[name]
            kind = value.WhichOneof("value")
            if kind != declaration.default.WhichOneof("value"):
                raise ValueError(f"Read Settings: Save the Declared Type for {name}, Then Retry the Plugin")
            self._values[name] = value.duration.ToTimedelta() if kind == "duration" else getattr(value, kind)

    @classmethod
    def _fields(cls) -> dict[str, Setting]:
        fields: dict[str, Setting] = {}
        for parent in reversed(cls.__mro__):
            for name, value in vars(parent).items():
                fields.pop(name, None)
                if isinstance(value, Setting):
                    fields[name] = value
        return fields


@dataclass(frozen=True)
class Secret:
    """A Secret Read by Its Identifier; a Default Is Stored When the Host Registers the Plugin While Secret Storage Lacks It."""

    identifier: str
    label: str
    default: str | None = None

    def __post_init__(self) -> None:
        if self.default is not None and (not self.default or "\0" in self.default):
            raise ValueError(f"Declare Secret {self.identifier}: Supply a Nonempty Default Without NUL, or None")

    def _definition(self) -> _messages.SecretDeclaration:
        return _messages.SecretDeclaration(
            metadata={"identifier": self.identifier, "label": self.label}, required=True, default=self.default
        )


class Resource:
    """A Lazily Opened Class Released When the Plugin Activation Ends."""

    async def open(self, ctx: Context) -> None:
        pass

    async def close(self) -> None:
        pass


# === Public Functions === #


def operation(
    identifier: str | None = None,
    *,
    visibility: Visibility = Visibility.PUBLIC,
    policy: OperationPolicy | None = None,
    description: str = "",
    replay_safe: bool = False,
    lane: plugin.Lane | None = None,
) -> _Declare:
    def decorate[H: Callable[..., object]](handler: H) -> H:
        name = getattr(handler, "__name__", repr(handler))
        if not isinstance(handler, FunctionType) or not inspect.iscoroutinefunction(handler):
            raise TypeError(f"Declare Operation {name}: Supply an Async Plain Function")
        parameters = tuple(inspect.signature(handler).parameters.values())
        if len(parameters) != 2 or any(item.kind not in (item.POSITIONAL_ONLY, item.POSITIONAL_OR_KEYWORD) for item in parameters):
            raise TypeError(f"Declare Operation {name}: Annotate Exactly ctx and One Request Argument")
        try:
            annotations = get_type_hints(handler)
            request = annotations[parameters[1].name]
            response = annotations["return"]
        except (KeyError, NameError, TypeError) as error:
            raise TypeError(f"Declare Operation {name}: Supply Resolvable Request and Reply Annotations ({error})") from error
        if not isinstance(request, type) or not issubclass(request, Request):
            found = request.__name__ if isinstance(request, type) else repr(request)
            raise TypeError(
                f"Declare Operation {name}: Annotate {parameters[1].name} With a Request[Reply] Model Instead of {found}; "
                "Declare One as class Measure(Request[Voltage])"
            )
        reply = reply_type(request)
        if response is not (NoneType if reply is None else reply):
            expected = "None" if reply is None else reply.__name__
            found = response.__name__ if isinstance(response, type) else repr(response)
            raise TypeError(f"Declare Operation {name}: Return {expected}, the Reply of {request.__name__}, Instead of {found}")
        identity = identifier if identifier is not None else build_identifier(handler.__name__)
        if not isinstance(visibility, Visibility):
            raise TypeError(f"Declare Operation {identity}: Supply a Visibility Member")
        if not re.fullmatch(r"[a-z0-9_]+(?:\.[a-z0-9_]+)*", identity):
            raise ValueError(f"Declare Operation {identity}: Supply a Lowercase Dotted Identifier")
        if policy is not None:
            policy._validate(identity)
        if policy is not None and policy.retries is not None and policy.retries.total_attempts > 1 and not replay_safe:
            raise ValueError(f"Declare Operation {identity}: Mark Retried Operations replay_safe")
        # The Plugin Qualifies the Identity, Then Harmos Declares the Request and Its Reply.
        vars(handler)["__dokime_operation__"] = (
            identity,
            partial(
                plugin.operation,
                request=request,
                visibility=cast(Any, visibility.value),
                policy=policy._definition() if policy is not None else None,
                description=description,
                replay_safe=replay_safe,
                lane=lane,
            ),
        )
        return handler

    return cast(_Declare, decorate)


# === Private Functions === #


def _bind_operation(handler: Callable[..., object], owner: "Plugin", identifier: str) -> Callable[..., Awaitable[Model | None]]:
    _, declare = vars(handler)["__dokime_operation__"]

    async def execute(adapter: object, transport: plugin.Context, request: Model) -> Model | None:
        context = Context(transport, owner)
        return cast(Model | None, await _logs.run(context, handler, context, request))

    return declare(identifier)(execute)


# === Entry Point === #

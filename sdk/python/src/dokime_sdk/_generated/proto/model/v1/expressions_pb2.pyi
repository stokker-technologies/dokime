from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from dokime_sdk._generated.proto.model.v1 import scalar_pb2 as _scalar_pb2
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Aggregate(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    AGGREGATE_UNSPECIFIED: _ClassVar[Aggregate]
    AGGREGATE_COUNT: _ClassVar[Aggregate]
    AGGREGATE_SUM: _ClassVar[Aggregate]
    AGGREGATE_MIN: _ClassVar[Aggregate]
    AGGREGATE_MAX: _ClassVar[Aggregate]
    AGGREGATE_MEAN: _ClassVar[Aggregate]
    AGGREGATE_STDDEV: _ClassVar[Aggregate]
    AGGREGATE_MEDIAN: _ClassVar[Aggregate]
    AGGREGATE_PERCENTILE: _ClassVar[Aggregate]
    AGGREGATE_FIRST: _ClassVar[Aggregate]
    AGGREGATE_LAST: _ClassVar[Aggregate]
    AGGREGATE_RMS: _ClassVar[Aggregate]

class ArithmeticOperator(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ARITHMETIC_OPERATOR_UNSPECIFIED: _ClassVar[ArithmeticOperator]
    ARITHMETIC_OPERATOR_ADD: _ClassVar[ArithmeticOperator]
    ARITHMETIC_OPERATOR_SUBTRACT: _ClassVar[ArithmeticOperator]
    ARITHMETIC_OPERATOR_MULTIPLY: _ClassVar[ArithmeticOperator]
    ARITHMETIC_OPERATOR_DIVIDE: _ClassVar[ArithmeticOperator]

class FilterOperator(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    FILTER_OPERATOR_UNSPECIFIED: _ClassVar[FilterOperator]
    FILTER_OPERATOR_EQ: _ClassVar[FilterOperator]
    FILTER_OPERATOR_NE: _ClassVar[FilterOperator]
    FILTER_OPERATOR_GT: _ClassVar[FilterOperator]
    FILTER_OPERATOR_GE: _ClassVar[FilterOperator]
    FILTER_OPERATOR_LT: _ClassVar[FilterOperator]
    FILTER_OPERATOR_LE: _ClassVar[FilterOperator]
    FILTER_OPERATOR_CONTAINS: _ClassVar[FilterOperator]
    FILTER_OPERATOR_EXISTS: _ClassVar[FilterOperator]
AGGREGATE_UNSPECIFIED: Aggregate
AGGREGATE_COUNT: Aggregate
AGGREGATE_SUM: Aggregate
AGGREGATE_MIN: Aggregate
AGGREGATE_MAX: Aggregate
AGGREGATE_MEAN: Aggregate
AGGREGATE_STDDEV: Aggregate
AGGREGATE_MEDIAN: Aggregate
AGGREGATE_PERCENTILE: Aggregate
AGGREGATE_FIRST: Aggregate
AGGREGATE_LAST: Aggregate
AGGREGATE_RMS: Aggregate
ARITHMETIC_OPERATOR_UNSPECIFIED: ArithmeticOperator
ARITHMETIC_OPERATOR_ADD: ArithmeticOperator
ARITHMETIC_OPERATOR_SUBTRACT: ArithmeticOperator
ARITHMETIC_OPERATOR_MULTIPLY: ArithmeticOperator
ARITHMETIC_OPERATOR_DIVIDE: ArithmeticOperator
FILTER_OPERATOR_UNSPECIFIED: FilterOperator
FILTER_OPERATOR_EQ: FilterOperator
FILTER_OPERATOR_NE: FilterOperator
FILTER_OPERATOR_GT: FilterOperator
FILTER_OPERATOR_GE: FilterOperator
FILTER_OPERATOR_LT: FilterOperator
FILTER_OPERATOR_LE: FilterOperator
FILTER_OPERATOR_CONTAINS: FilterOperator
FILTER_OPERATOR_EXISTS: FilterOperator

@final
class DataExpression(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    STREAM_FIELD_NUMBER: _ClassVar[int]
    RECORD_FIELD_NUMBER: _ClassVar[int]
    PARAMETER_FIELD_NUMBER: _ClassVar[int]
    DIMENSION_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_FIELD_NUMBER: _ClassVar[int]
    AGGREGATE_FIELD_NUMBER: _ClassVar[int]
    TRANSFORM_FIELD_NUMBER: _ClassVar[int]
    LITERAL_FIELD_NUMBER: _ClassVar[int]
    ARITHMETIC_FIELD_NUMBER: _ClassVar[int]
    label: str
    stream: FieldReference
    record: FieldReference
    parameter: str
    dimension: str
    artifact: str
    aggregate: AggregateExpression
    transform: TransformExpression
    literal: _scalar_pb2.Value
    arithmetic: ArithmeticExpression
    def __init__(self, label: _Optional[str] = ..., stream: _Optional[_Union[FieldReference, _Mapping]] = ..., record: _Optional[_Union[FieldReference, _Mapping]] = ..., parameter: _Optional[str] = ..., dimension: _Optional[str] = ..., artifact: _Optional[str] = ..., aggregate: _Optional[_Union[AggregateExpression, _Mapping]] = ..., transform: _Optional[_Union[TransformExpression, _Mapping]] = ..., literal: _Optional[_Union[_scalar_pb2.Value, _Mapping]] = ..., arithmetic: _Optional[_Union[ArithmeticExpression, _Mapping]] = ...) -> None: ...

@final
class FieldReference(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    IDENTIFIER_FIELD_NUMBER: _ClassVar[int]
    FIELD_FIELD_NUMBER: _ClassVar[int]
    identifier: str
    field: str
    def __init__(self, identifier: _Optional[str] = ..., field: _Optional[str] = ...) -> None: ...

@final
class AggregateExpression(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    INPUT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PERCENTILE_FIELD_NUMBER: _ClassVar[int]
    input: DataExpression
    kind: Aggregate
    percentile: float
    def __init__(self, input: _Optional[_Union[DataExpression, _Mapping]] = ..., kind: _Optional[_Union[Aggregate, str]] = ..., percentile: _Optional[float] = ...) -> None: ...

@final
class ArithmeticExpression(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    LEFT_FIELD_NUMBER: _ClassVar[int]
    OPERATOR_FIELD_NUMBER: _ClassVar[int]
    RIGHT_FIELD_NUMBER: _ClassVar[int]
    left: DataExpression
    operator: ArithmeticOperator
    right: DataExpression
    def __init__(self, left: _Optional[_Union[DataExpression, _Mapping]] = ..., operator: _Optional[_Union[ArithmeticOperator, str]] = ..., right: _Optional[_Union[DataExpression, _Mapping]] = ...) -> None: ...

@final
class TransformExpression(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    INPUT_FIELD_NUMBER: _ClassVar[int]
    DETAIL_FIELD_NUMBER: _ClassVar[int]
    TIME_BETWEEN_FIELD_NUMBER: _ClassVar[int]
    PER_CASE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    input: DataExpression
    detail: str
    time_between: str
    per_case: bool
    at: AtExpression
    def __init__(self, input: _Optional[_Union[DataExpression, _Mapping]] = ..., detail: _Optional[str] = ..., time_between: _Optional[str] = ..., per_case: _Optional[bool] = ..., at: _Optional[_Union[AtExpression, _Mapping]] = ...) -> None: ...

@final
class AtExpression(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    RECORD_TYPE_FIELD_NUMBER: _ClassVar[int]
    WITHIN_S_FIELD_NUMBER: _ClassVar[int]
    record_type: str
    within_s: float
    def __init__(self, record_type: _Optional[str] = ..., within_s: _Optional[float] = ...) -> None: ...

@final
class DocumentFilter(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    EXPRESSION_FIELD_NUMBER: _ClassVar[int]
    OPERATOR_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    expression: DataExpression
    operator: FilterOperator
    value: _scalar_pb2.Value
    def __init__(self, expression: _Optional[_Union[DataExpression, _Mapping]] = ..., operator: _Optional[_Union[FilterOperator, str]] = ..., value: _Optional[_Union[_scalar_pb2.Value, _Mapping]] = ...) -> None: ...

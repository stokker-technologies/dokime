from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from dokime_sdk._generated.proto.model.v1 import metadata_pb2 as _metadata_pb2
from dokime_sdk._generated.proto.model.v1 import scalar_pb2 as _scalar_pb2
from harmos._generated.proto.model.v1 import callers_pb2 as _callers_pb2
from harmos._generated.proto.model.v1 import position_pb2 as _position_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class FieldType(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    FIELD_TYPE_UNSPECIFIED: _ClassVar[FieldType]
    FIELD_TYPE_BOOLEAN: _ClassVar[FieldType]
    FIELD_TYPE_INTEGER: _ClassVar[FieldType]
    FIELD_TYPE_INT64: _ClassVar[FieldType]
    FIELD_TYPE_UINT64: _ClassVar[FieldType]
    FIELD_TYPE_FLOAT64: _ClassVar[FieldType]
    FIELD_TYPE_TEXT: _ClassVar[FieldType]
    FIELD_TYPE_DATETIME: _ClassVar[FieldType]
    FIELD_TYPE_SEVERITY: _ClassVar[FieldType]
    FIELD_TYPE_OBJECT: _ClassVar[FieldType]
    FIELD_TYPE_ARRAY: _ClassVar[FieldType]

class ElapsedUnit(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ELAPSED_UNIT_UNSPECIFIED: _ClassVar[ElapsedUnit]
    ELAPSED_UNIT_SECONDS: _ClassVar[ElapsedUnit]
    ELAPSED_UNIT_MILLISECONDS: _ClassVar[ElapsedUnit]
    ELAPSED_UNIT_MINUTES: _ClassVar[ElapsedUnit]

class UnitFamily(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    UNIT_FAMILY_UNSPECIFIED: _ClassVar[UnitFamily]
    UNIT_FAMILY_COUNT: _ClassVar[UnitFamily]
    UNIT_FAMILY_DISTANCE: _ClassVar[UnitFamily]
    UNIT_FAMILY_DURATION: _ClassVar[UnitFamily]
    UNIT_FAMILY_FREQUENCY: _ClassVar[UnitFamily]
    UNIT_FAMILY_POWER: _ClassVar[UnitFamily]
    UNIT_FAMILY_TEMPERATURE: _ClassVar[UnitFamily]
    UNIT_FAMILY_VOLTAGE: _ClassVar[UnitFamily]
    UNIT_FAMILY_RATIO: _ClassVar[UnitFamily]
    UNIT_FAMILY_CUSTOM: _ClassVar[UnitFamily]
FIELD_TYPE_UNSPECIFIED: FieldType
FIELD_TYPE_BOOLEAN: FieldType
FIELD_TYPE_INTEGER: FieldType
FIELD_TYPE_INT64: FieldType
FIELD_TYPE_UINT64: FieldType
FIELD_TYPE_FLOAT64: FieldType
FIELD_TYPE_TEXT: FieldType
FIELD_TYPE_DATETIME: FieldType
FIELD_TYPE_SEVERITY: FieldType
FIELD_TYPE_OBJECT: FieldType
FIELD_TYPE_ARRAY: FieldType
ELAPSED_UNIT_UNSPECIFIED: ElapsedUnit
ELAPSED_UNIT_SECONDS: ElapsedUnit
ELAPSED_UNIT_MILLISECONDS: ElapsedUnit
ELAPSED_UNIT_MINUTES: ElapsedUnit
UNIT_FAMILY_UNSPECIFIED: UnitFamily
UNIT_FAMILY_COUNT: UnitFamily
UNIT_FAMILY_DISTANCE: UnitFamily
UNIT_FAMILY_DURATION: UnitFamily
UNIT_FAMILY_FREQUENCY: UnitFamily
UNIT_FAMILY_POWER: UnitFamily
UNIT_FAMILY_TEMPERATURE: UnitFamily
UNIT_FAMILY_VOLTAGE: UnitFamily
UNIT_FAMILY_RATIO: UnitFamily
UNIT_FAMILY_CUSTOM: UnitFamily

@final
class RecordSchemasGetRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    NAME_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    name: str
    parent: str
    at: _position_pb2.ReadCut
    def __init__(self, name: _Optional[str] = ..., parent: _Optional[str] = ..., at: _Optional[_Union[_position_pb2.ReadCut, _Mapping]] = ...) -> None: ...

@final
class RecordSchemasGetResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_AT_FIELD_NUMBER: _ClassVar[int]
    value: RecordSchema
    resolved_at: _position_pb2.ReadCut
    def __init__(self, value: _Optional[_Union[RecordSchema, _Mapping]] = ..., resolved_at: _Optional[_Union[_position_pb2.ReadCut, _Mapping]] = ...) -> None: ...

@final
class RecordSchemasListRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    parent: str
    at: _position_pb2.ReadCut
    def __init__(self, parent: _Optional[str] = ..., at: _Optional[_Union[_position_pb2.ReadCut, _Mapping]] = ...) -> None: ...

@final
class RecordSchemasListResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    VALUES_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_AT_FIELD_NUMBER: _ClassVar[int]
    values: _containers.RepeatedCompositeFieldContainer[RecordSchema]
    resolved_at: _position_pb2.ReadCut
    def __init__(self, values: _Optional[_Iterable[_Union[RecordSchema, _Mapping]]] = ..., resolved_at: _Optional[_Union[_position_pb2.ReadCut, _Mapping]] = ...) -> None: ...

@final
class Field(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    ID_FIELD_NUMBER: _ClassVar[int]
    VALUE_TYPE_FIELD_NUMBER: _ClassVar[int]
    NULLABLE_FIELD_NUMBER: _ClassVar[int]
    UNIT_FIELD_NUMBER: _ClassVar[int]
    id: str
    value_type: FieldType
    nullable: bool
    unit: str
    def __init__(self, id: _Optional[str] = ..., value_type: _Optional[_Union[FieldType, str]] = ..., nullable: _Optional[bool] = ..., unit: _Optional[str] = ...) -> None: ...

@final
class SchemaField(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    METADATA_FIELD_NUMBER: _ClassVar[int]
    VALUE_TYPE_FIELD_NUMBER: _ClassVar[int]
    REQUIRED_FIELD_NUMBER: _ClassVar[int]
    NULLABLE_FIELD_NUMBER: _ClassVar[int]
    UNIT_FIELD_NUMBER: _ClassVar[int]
    metadata: _metadata_pb2.Metadata
    value_type: _scalar_pb2.ValueType
    required: bool
    nullable: bool
    unit: str
    def __init__(self, metadata: _Optional[_Union[_metadata_pb2.Metadata, _Mapping]] = ..., value_type: _Optional[_Union[_scalar_pb2.ValueType, str]] = ..., required: _Optional[bool] = ..., nullable: _Optional[bool] = ..., unit: _Optional[str] = ...) -> None: ...

@final
class RecordSchema(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    RECORD_TYPE_FIELD_NUMBER: _ClassVar[int]
    SCHEMA_VERSION_FIELD_NUMBER: _ClassVar[int]
    METADATA_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_NAME_FIELD_NUMBER: _ClassVar[int]
    record_type: str
    schema_version: int
    metadata: _metadata_pb2.Metadata
    fields: _containers.RepeatedCompositeFieldContainer[SchemaField]
    message_name: str
    def __init__(self, record_type: _Optional[str] = ..., schema_version: _Optional[int] = ..., metadata: _Optional[_Union[_metadata_pb2.Metadata, _Mapping]] = ..., fields: _Optional[_Iterable[_Union[SchemaField, _Mapping]]] = ..., message_name: _Optional[str] = ...) -> None: ...

@final
class Schema(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    IDENTITY_FIELD_NUMBER: _ClassVar[int]
    VERSIONS_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    identity: str
    versions: _containers.RepeatedScalarFieldContainer[int]
    fields: _containers.RepeatedCompositeFieldContainer[Field]
    def __init__(self, identity: _Optional[str] = ..., versions: _Optional[_Iterable[int]] = ..., fields: _Optional[_Iterable[_Union[Field, _Mapping]]] = ...) -> None: ...

@final
class TelemetrySchema(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    STREAM_FIELD_NUMBER: _ClassVar[int]
    SCHEMA_VERSION_FIELD_NUMBER: _ClassVar[int]
    METADATA_FIELD_NUMBER: _ClassVar[int]
    COLUMNS_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_NAME_FIELD_NUMBER: _ClassVar[int]
    stream: str
    schema_version: int
    metadata: _metadata_pb2.Metadata
    columns: _containers.RepeatedCompositeFieldContainer[SchemaField]
    message_name: str
    def __init__(self, stream: _Optional[str] = ..., schema_version: _Optional[int] = ..., metadata: _Optional[_Union[_metadata_pb2.Metadata, _Mapping]] = ..., columns: _Optional[_Iterable[_Union[SchemaField, _Mapping]]] = ..., message_name: _Optional[str] = ...) -> None: ...

@final
class AbsoluteTimeFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    PATTERN_FIELD_NUMBER: _ClassVar[int]
    pattern: str
    def __init__(self, pattern: _Optional[str] = ...) -> None: ...

@final
class ElapsedFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    UNIT_FIELD_NUMBER: _ClassVar[int]
    unit: ElapsedUnit
    def __init__(self, unit: _Optional[_Union[ElapsedUnit, str]] = ...) -> None: ...

@final
class EngineeringFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    SIGNIFICANT_DIGITS_FIELD_NUMBER: _ClassVar[int]
    significant_digits: int
    def __init__(self, significant_digits: _Optional[int] = ...) -> None: ...

@final
class FixedFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    DECIMALS_FIELD_NUMBER: _ClassVar[int]
    decimals: int
    def __init__(self, decimals: _Optional[int] = ...) -> None: ...

@final
class MeasurementUnit(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    METADATA_FIELD_NUMBER: _ClassVar[int]
    FAMILY_FIELD_NUMBER: _ClassVar[int]
    SYMBOL_FIELD_NUMBER: _ClassVar[int]
    metadata: _metadata_pb2.Metadata
    family: UnitFamily
    symbol: str
    def __init__(self, metadata: _Optional[_Union[_metadata_pb2.Metadata, _Mapping]] = ..., family: _Optional[_Union[UnitFamily, str]] = ..., symbol: _Optional[str] = ...) -> None: ...

@final
class NormalFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    MAX_FRACTION_DIGITS_FIELD_NUMBER: _ClassVar[int]
    max_fraction_digits: int
    def __init__(self, max_fraction_digits: _Optional[int] = ...) -> None: ...

@final
class ScientificFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    SIGNIFICANT_DIGITS_FIELD_NUMBER: _ClassVar[int]
    significant_digits: int
    def __init__(self, significant_digits: _Optional[int] = ...) -> None: ...

@final
class SiPrefixFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    SIGNIFICANT_DIGITS_FIELD_NUMBER: _ClassVar[int]
    significant_digits: int
    def __init__(self, significant_digits: _Optional[int] = ...) -> None: ...

@final
class ValueFormat(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    KIND_FIELD_NUMBER: _ClassVar[int]
    kind: ValueFormatKind
    def __init__(self, kind: _Optional[_Union[ValueFormatKind, _Mapping]] = ...) -> None: ...

@final
class ValueFormatKind(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    NORMAL_FIELD_NUMBER: _ClassVar[int]
    FIXED_FIELD_NUMBER: _ClassVar[int]
    SCIENTIFIC_FIELD_NUMBER: _ClassVar[int]
    ENGINEERING_FIELD_NUMBER: _ClassVar[int]
    SI_PREFIX_FIELD_NUMBER: _ClassVar[int]
    ABSOLUTE_TIME_FIELD_NUMBER: _ClassVar[int]
    ELAPSED_SINCE_RUN_FIELD_NUMBER: _ClassVar[int]
    ELAPSED_SINCE_CYCLE_FIELD_NUMBER: _ClassVar[int]
    normal: NormalFormat
    fixed: FixedFormat
    scientific: ScientificFormat
    engineering: EngineeringFormat
    si_prefix: SiPrefixFormat
    absolute_time: AbsoluteTimeFormat
    elapsed_since_run: ElapsedFormat
    elapsed_since_cycle: ElapsedFormat
    def __init__(self, normal: _Optional[_Union[NormalFormat, _Mapping]] = ..., fixed: _Optional[_Union[FixedFormat, _Mapping]] = ..., scientific: _Optional[_Union[ScientificFormat, _Mapping]] = ..., engineering: _Optional[_Union[EngineeringFormat, _Mapping]] = ..., si_prefix: _Optional[_Union[SiPrefixFormat, _Mapping]] = ..., absolute_time: _Optional[_Union[AbsoluteTimeFormat, _Mapping]] = ..., elapsed_since_run: _Optional[_Union[ElapsedFormat, _Mapping]] = ..., elapsed_since_cycle: _Optional[_Union[ElapsedFormat, _Mapping]] = ...) -> None: ...

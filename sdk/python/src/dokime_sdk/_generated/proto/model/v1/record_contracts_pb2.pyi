from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from dokime_sdk._generated.proto.model.v1 import metadata_pb2 as _metadata_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

@final
class RecordContracts(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    RECORDS_FIELD_NUMBER: _ClassVar[int]
    records: _containers.RepeatedCompositeFieldContainer[RecordContract]
    def __init__(self, records: _Optional[_Iterable[_Union[RecordContract, _Mapping]]] = ...) -> None: ...

@final
class RecordContract(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    METADATA_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    metadata: _metadata_pb2.Metadata
    message: str
    fields: _containers.RepeatedCompositeFieldContainer[FieldContract]
    def __init__(self, metadata: _Optional[_Union[_metadata_pb2.Metadata, _Mapping]] = ..., message: _Optional[str] = ..., fields: _Optional[_Iterable[_Union[FieldContract, _Mapping]]] = ...) -> None: ...

@final
class FieldContract(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    IDENTIFIER_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    UNIT_FIELD_NUMBER: _ClassVar[int]
    identifier: str
    label: str
    unit: str
    def __init__(self, identifier: _Optional[str] = ..., label: _Optional[str] = ..., unit: _Optional[str] = ...) -> None: ...

@final
class StreamContracts(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    STREAMS_FIELD_NUMBER: _ClassVar[int]
    streams: _containers.RepeatedCompositeFieldContainer[StreamContract]
    def __init__(self, streams: _Optional[_Iterable[_Union[StreamContract, _Mapping]]] = ...) -> None: ...

@final
class StreamContract(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    IDENTIFIER_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    ROW_FIELD_NUMBER: _ClassVar[int]
    identifier: str
    fields: _containers.RepeatedCompositeFieldContainer[FieldContract]
    label: str
    row: str
    def __init__(self, identifier: _Optional[str] = ..., fields: _Optional[_Iterable[_Union[FieldContract, _Mapping]]] = ..., label: _Optional[str] = ..., row: _Optional[str] = ...) -> None: ...

@final
class Listeners(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    LISTENERS_FIELD_NUMBER: _ClassVar[int]
    listeners: _containers.RepeatedCompositeFieldContainer[RecordListener]
    def __init__(self, listeners: _Optional[_Iterable[_Union[RecordListener, _Mapping]]] = ...) -> None: ...

@final
class RecordListener(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    OPERATION_FIELD_NUMBER: _ClassVar[int]
    RECORD_FIELD_NUMBER: _ClassVar[int]
    operation: str
    record: str
    def __init__(self, operation: _Optional[str] = ..., record: _Optional[str] = ...) -> None: ...

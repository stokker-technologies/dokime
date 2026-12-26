from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from dokime_sdk._generated.proto.model.v1 import metadata_pb2 as _metadata_pb2
from dokime_sdk._generated.proto.model.v1 import scalar_pb2 as _scalar_pb2
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

@final
class TraceabilityEntry(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    METADATA_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    UNIT_FIELD_NUMBER: _ClassVar[int]
    SECTION_FIELD_NUMBER: _ClassVar[int]
    metadata: _metadata_pb2.Metadata
    value: _scalar_pb2.Value
    source: str
    unit: str
    section: str
    def __init__(self, metadata: _Optional[_Union[_metadata_pb2.Metadata, _Mapping]] = ..., value: _Optional[_Union[_scalar_pb2.Value, _Mapping]] = ..., source: _Optional[str] = ..., unit: _Optional[str] = ..., section: _Optional[str] = ...) -> None: ...

@final
class TraceabilityContribution(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    READ_FIELD_NUMBER: _ClassVar[int]
    read: str
    def __init__(self, read: _Optional[str] = ...) -> None: ...

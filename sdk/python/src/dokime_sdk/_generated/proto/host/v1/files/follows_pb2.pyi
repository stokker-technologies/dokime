from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from dokime_sdk._generated.proto.model.v1 import files_pb2 as _files_pb2
from harmos._generated.proto.model.v1 import callers_pb2 as _callers_pb2
from harmos._generated.proto.model.v1 import source_pb2 as _source_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

@final
class FollowsOpenRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    source: _source_pb2.Source
    def __init__(self, source: _Optional[_Union[_source_pb2.Source, _Mapping]] = ...) -> None: ...

@final
class FollowsOpenResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    FOLLOW_ID_FIELD_NUMBER: _ClassVar[int]
    follow_id: int
    def __init__(self, follow_id: _Optional[int] = ...) -> None: ...

@final
class FollowsReadRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    FOLLOW_ID_FIELD_NUMBER: _ClassVar[int]
    follow_id: int
    def __init__(self, follow_id: _Optional[int] = ...) -> None: ...

@final
class FollowsReadResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    CHUNKS_FIELD_NUMBER: _ClassVar[int]
    chunks: _containers.RepeatedCompositeFieldContainer[FollowedChunk]
    def __init__(self, chunks: _Optional[_Iterable[_Union[FollowedChunk, _Mapping]]] = ...) -> None: ...

@final
class FollowsCloseRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    FOLLOW_ID_FIELD_NUMBER: _ClassVar[int]
    follow_id: int
    def __init__(self, follow_id: _Optional[int] = ...) -> None: ...

@final
class FollowsCloseResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    def __init__(self) -> None: ...

@final
class FollowedChunk(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    PATH_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    CHANGE_FIELD_NUMBER: _ClassVar[int]
    path: str
    data: bytes
    change: _files_pb2.CaptureGapReason
    def __init__(self, path: _Optional[str] = ..., data: _Optional[bytes] = ..., change: _Optional[_Union[_files_pb2.CaptureGapReason, str]] = ...) -> None: ...

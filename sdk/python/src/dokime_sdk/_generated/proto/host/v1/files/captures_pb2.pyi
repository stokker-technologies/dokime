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
class CapturesCopyRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_FIELD_NUMBER: _ClassVar[int]
    source: _source_pb2.Source
    output: str
    def __init__(self, source: _Optional[_Union[_source_pb2.Source, _Mapping]] = ..., output: _Optional[str] = ...) -> None: ...

@final
class CapturesCopyResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    GAPS_FIELD_NUMBER: _ClassVar[int]
    artifacts: _containers.RepeatedCompositeFieldContainer[_files_pb2.CapturedArtifact]
    gaps: _containers.RepeatedCompositeFieldContainer[_files_pb2.CaptureGap]
    def __init__(self, artifacts: _Optional[_Iterable[_Union[_files_pb2.CapturedArtifact, _Mapping]]] = ..., gaps: _Optional[_Iterable[_Union[_files_pb2.CaptureGap, _Mapping]]] = ...) -> None: ...

@final
class CapturesStreamRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_FIELD_NUMBER: _ClassVar[int]
    INTERVAL_MS_FIELD_NUMBER: _ClassVar[int]
    source: _source_pb2.Source
    output: str
    interval_ms: int
    def __init__(self, source: _Optional[_Union[_source_pb2.Source, _Mapping]] = ..., output: _Optional[str] = ..., interval_ms: _Optional[int] = ...) -> None: ...

@final
class CapturesStreamResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    CAPTURE_ID_FIELD_NUMBER: _ClassVar[int]
    capture_id: int
    def __init__(self, capture_id: _Optional[int] = ...) -> None: ...

@final
class CapturesMirrorRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_FIELD_NUMBER: _ClassVar[int]
    INTERVAL_MS_FIELD_NUMBER: _ClassVar[int]
    source: _source_pb2.Source
    output: str
    interval_ms: int
    def __init__(self, source: _Optional[_Union[_source_pb2.Source, _Mapping]] = ..., output: _Optional[str] = ..., interval_ms: _Optional[int] = ...) -> None: ...

@final
class CapturesMirrorResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    CAPTURE_ID_FIELD_NUMBER: _ClassVar[int]
    capture_id: int
    def __init__(self, capture_id: _Optional[int] = ...) -> None: ...

@final
class CapturesStopRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    CAPTURE_ID_FIELD_NUMBER: _ClassVar[int]
    capture_id: int
    def __init__(self, capture_id: _Optional[int] = ...) -> None: ...

@final
class CapturesStopResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    GAPS_FIELD_NUMBER: _ClassVar[int]
    artifacts: _containers.RepeatedCompositeFieldContainer[_files_pb2.CapturedArtifact]
    gaps: _containers.RepeatedCompositeFieldContainer[_files_pb2.CaptureGap]
    def __init__(self, artifacts: _Optional[_Iterable[_Union[_files_pb2.CapturedArtifact, _Mapping]]] = ..., gaps: _Optional[_Iterable[_Union[_files_pb2.CaptureGap, _Mapping]]] = ...) -> None: ...

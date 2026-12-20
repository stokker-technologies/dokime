from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class CaptureGapReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    CAPTURE_GAP_REASON_UNSPECIFIED: _ClassVar[CaptureGapReason]
    CAPTURE_GAP_REASON_TRUNCATED: _ClassVar[CaptureGapReason]
    CAPTURE_GAP_REASON_REPLACED: _ClassVar[CaptureGapReason]
    CAPTURE_GAP_REASON_VANISHED: _ClassVar[CaptureGapReason]
    CAPTURE_GAP_REASON_INTERRUPTED: _ClassVar[CaptureGapReason]
CAPTURE_GAP_REASON_UNSPECIFIED: CaptureGapReason
CAPTURE_GAP_REASON_TRUNCATED: CaptureGapReason
CAPTURE_GAP_REASON_REPLACED: CaptureGapReason
CAPTURE_GAP_REASON_VANISHED: CaptureGapReason
CAPTURE_GAP_REASON_INTERRUPTED: CaptureGapReason

@final
class FilesContribution(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    READ_FIELD_NUMBER: _ClassVar[int]
    read: str
    def __init__(self, read: _Optional[str] = ...) -> None: ...

@final
class CapturedArtifact(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    ARTIFACT_FIELD_NUMBER: _ClassVar[int]
    SIZE_BYTES_FIELD_NUMBER: _ClassVar[int]
    artifact: str
    size_bytes: int
    def __init__(self, artifact: _Optional[str] = ..., size_bytes: _Optional[int] = ...) -> None: ...

@final
class CaptureGap(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    PATH_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    path: str
    offset: int
    reason: CaptureGapReason
    def __init__(self, path: _Optional[str] = ..., offset: _Optional[int] = ..., reason: _Optional[_Union[CaptureGapReason, str]] = ...) -> None: ...

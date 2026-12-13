from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from dokime_sdk._generated.proto.model.v1 import pages_pb2 as _pages_pb2
from harmos._generated.proto.model.v1 import callers_pb2 as _callers_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

@final
class PagesGetRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    NAME_FIELD_NUMBER: _ClassVar[int]
    name: str
    def __init__(self, name: _Optional[str] = ...) -> None: ...

@final
class PagesGetResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    STATUSES_FIELD_NUMBER: _ClassVar[int]
    page: _pages_pb2.PluginPage
    statuses: _containers.RepeatedCompositeFieldContainer[_pages_pb2.PluginStatus]
    def __init__(self, page: _Optional[_Union[_pages_pb2.PluginPage, _Mapping]] = ..., statuses: _Optional[_Iterable[_Union[_pages_pb2.PluginStatus, _Mapping]]] = ...) -> None: ...

@final
class PagesActRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    name: str
    action: str
    def __init__(self, name: _Optional[str] = ..., action: _Optional[str] = ...) -> None: ...

@final
class PagesActResponse(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    REPLY_FIELD_NUMBER: _ClassVar[int]
    reply: _pages_pb2.PluginActionReply
    def __init__(self, reply: _Optional[_Union[_pages_pb2.PluginActionReply, _Mapping]] = ...) -> None: ...

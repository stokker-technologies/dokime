from google.protobuf.reflection import GeneratedProtocolMessageType
from typing import final

from harmos._generated.proto.host.v1 import plugins_pb2 as _plugins_pb2
from harmos._generated.proto.model.v1 import callers_pb2 as _callers_pb2
from harmos._generated.proto.model.v1 import file_pb2 as _file_pb2
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

@final
class PluginsCreateRequest(_message.Message, metaclass=GeneratedProtocolMessageType):
    __slots__: tuple[str, ...]
    NAME_FIELD_NUMBER: _ClassVar[int]
    PLACEMENT_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    ORIGIN_FIELD_NUMBER: _ClassVar[int]
    SDK_VERSION_FIELD_NUMBER: _ClassVar[int]
    BUNDLE_FIELD_NUMBER: _ClassVar[int]
    name: str
    placement: _plugins_pb2.PluginPlacement
    value: _plugins_pb2.PluginValue
    origin: str
    sdk_version: str
    bundle: _file_pb2.FileReference
    def __init__(self, name: _Optional[str] = ..., placement: _Optional[_Union[_plugins_pb2.PluginPlacement, _Mapping]] = ..., value: _Optional[_Union[_plugins_pb2.PluginValue, _Mapping]] = ..., origin: _Optional[str] = ..., sdk_version: _Optional[str] = ..., bundle: _Optional[_Union[_file_pb2.FileReference, _Mapping]] = ...) -> None: ...

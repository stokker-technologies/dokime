# ***
#
# Thermal Example
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Row Schemas Shared by the Thermal Fixture and Client."""

# === Imports === #

# Standard Library Imports

# Third Party Imports
from dokime_sdk.operations import Model
from google.protobuf.descriptor_pb2 import DescriptorProto, FieldDescriptorProto, FileDescriptorProto
from google.protobuf.descriptor_pool import Default
from google.protobuf.message_factory import GetMessageClass

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# Model Integers Are Signed, So the Exact Unsigned Counter and Its Window Columns Stay Protobuf.
DEFINITION = FileDescriptorProto(
    name="thermal/rows.proto",
    package="thermal",
    syntax="proto3",
    message_type=[
        DescriptorProto(name="Counter", field=[FieldDescriptorProto(name="value", number=1, type=FieldDescriptorProto.TYPE_UINT64)]),
        DescriptorProto(
            name="CounterColumns",
            field=[
                FieldDescriptorProto(
                    name="value",
                    number=1,
                    type=FieldDescriptorProto.TYPE_UINT64,
                    label=FieldDescriptorProto.LABEL_REPEATED,
                )
            ],
        ),
    ],
)
POOL = Default()
POOL.Add(DEFINITION)


# === Types === #

# === Classes === #


# The Same Messages as the Rust Example, So Both Languages Declare One Row Shape.
class Temperature(Model, package="thermal"):
    celsius: float


class Door(Model, package="thermal"):
    closed: bool


Counter = GetMessageClass(POOL.FindMessageTypeByName("thermal.Counter"))
CounterColumns = GetMessageClass(POOL.FindMessageTypeByName("thermal.CounterColumns"))


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

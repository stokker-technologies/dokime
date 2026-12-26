# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Strictly Compare SDK APIs and Resource Stubs with the Installed Wheel."""

# === Imports === #

# Standard Library Imports
from collections.abc import Iterator
from typing import Annotated, TypeAliasType, get_args, get_origin

# Third Party Imports
from mypy import nodes, stubtest
from mypy.options import Options

# Local Imports
from dokime_sdk.templates import Expression

# Type Checking Imports

# === Public Exports === #

# === Constants === #

MODULES = [
    "dokime_sdk",
    "dokime_sdk.operations",
    "dokime_sdk.templates",
    "dokime_sdk.testing",
    "dokime_sdk._archive",
    "dokime_sdk._authoring",
    "dokime_sdk._client",
    "dokime_sdk._context",
    "dokime_sdk._logs",
    "dokime_sdk._parameters",
    "dokime_sdk._plugin",
    "dokime_sdk._configuration",
    "dokime_sdk._connection",
    "dokime_sdk._evidence",
    "dokime_sdk._transport",
    "dokime_sdk._values",
    "dokime_sdk.templates._context",
    "dokime_sdk.templates._documents",
    "dokime_sdk.templates._plots",
    "dokime_sdk.templates._captures",
    "dokime_sdk.templates._observers",
    "dokime_sdk._generated.client",
]

# === Types === #

# === Classes === #

# === Public Functions === #


@stubtest.verify.register(nodes.TypeAlias)
def verify_typealias(stub: nodes.TypeAlias, runtime: object, object_path: list[str]) -> Iterator[stubtest.Error]:
    """Verify PEP 695 and Annotated Alias Values Through the Same Strict Alias Checker."""
    if isinstance(runtime, TypeAliasType):
        runtime = runtime.__value__
    if get_origin(runtime) is Annotated:
        runtime = get_args(runtime)[0]
    yield from stubtest.verify_typealias(stub, runtime, object_path)


@stubtest.verify.register(nodes.Var)
def verify_var(stub: nodes.Var, runtime: object, object_path: list[str]) -> Iterator[stubtest.Error]:
    """A Row's Field Reads as an Expression on Its Class, Which Stubtest Does Not Learn From the Descriptor."""
    if not isinstance(runtime, Expression):
        yield from stubtest.verify_var(stub, runtime, object_path)


def main() -> int:
    # Protocol metaclasses are verified against descriptors by generated.py.
    # Stubtest checks every authored SDK module and the generated resource API.
    options = Options()
    options.incremental = False
    modules = stubtest.build_stubs(MODULES, options)
    errors = [error for module in modules for error in stubtest.test_module(module)]
    for error in errors:
        print(error.get_description())
    print(f"Strict SDK Stubtest: {len(modules)} Modules, {len(errors)} Errors")
    return int(bool(errors))


# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    raise SystemExit(main())

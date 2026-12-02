# ***
#
# Starter Project
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Echo Operations."""

# === Imports === #

# Standard Library Imports

# Third Party Imports
from dokime_sdk.operations import Context, Model, Request, Visibility, operation

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Echoed(Model):
    confirmed: bool


class Echo(Request[Echoed]):
    confirmed: bool


# === Public Functions === #


@operation("example.echo", visibility=Visibility.PUBLIC)
async def echo(ctx: Context, request: Echo) -> Echoed:
    return Echoed(confirmed=request.confirmed)


# === Private Functions === #

# === Entry Point === #

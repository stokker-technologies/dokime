# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""A Client Calls Served Operations by Identifier With Dict Payloads."""

# === Imports === #

# Standard Library Imports
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from unittest import IsolatedAsyncioTestCase

# Local Imports
from dokime_sdk import Plugin
from dokime_sdk.operations import Context, Model, OperationError, Request, operation

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Site(Model):
    text: str
    number: float | None


class Probe(Model):
    identifier: str
    label: str
    tags: list[str]
    site: Site | None
    origin: Site | None


class Describe(Request[Probe]):
    identifier: str
    site: Site | None


class Relay(Request[Probe]):
    identifier: str
    site: Site | None


@operation("probe.describe")
async def describe(ctx: Context, request: Describe) -> Probe:
    return Probe(identifier=request.identifier, label=f"Probe {request.identifier}", tags=[], site=request.site, origin=None)


@operation("probe.relay")
async def relay(ctx: Context, request: Relay) -> Probe:
    return await ctx.operation(Describe(identifier=request.identifier, site=request.site))


class ProbePlugin(Plugin):
    version = "1.0.0"
    operations = (describe, relay)


class ClientOperationStory(IsolatedAsyncioTestCase):
    async def test_client_calls_operations_by_identifier(self) -> None:
        specification = spec_from_file_location("operation_host", Path(__file__).resolve().parents[1] / "support/host.py")
        assert specification is not None and specification.loader is not None
        module = module_from_spec(specification)
        specification.loader.exec_module(module)
        host = await module.Host.start(self)
        await host.client.plugins.register(ProbePlugin())

        # Replies Use Proto Field Names With Every Field Present; Unset Optionals and Messages Read as null.
        request = {"identifier": "bench", "site": {"text": "lab"}}
        reply = await host.client.operation("probe.describe", request)
        self.assertEqual((reply["label"], reply["tags"], reply["origin"]), ("Probe bench", [], None))
        self.assertEqual(reply["site"], {"text": "lab", "number": None})

        # The Plugin Relays the Request to Its Own Operation as a Typed Call; the Client Reads the Same Dict.
        self.assertEqual(await host.client.operation("probe.relay", request), reply)

        # Host Operations Answer Through Their gRPC Projection.
        discovered = await host.client.operation("dokime.host.v1.Operations/Get", {"id": "probe.relay"})
        self.assertEqual(discovered["operation"]["owner"], "probe")

        # Unknown Identifiers and Mistyped Requests Are Refused With an Action.
        for operation_id, payload, code in (
            ("probe.missing", None, "operation_not_found"),
            ("probe.describe", {"identifier": 1}, "invalid_request"),
        ):
            with self.subTest(code=code), self.assertRaises(OperationError) as refusal:
                await host.client.operation(operation_id, payload)
            self.assertEqual((refusal.exception.operation, refusal.exception.value.code), (operation_id, code))
            self.assertTrue(refusal.exception.action)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

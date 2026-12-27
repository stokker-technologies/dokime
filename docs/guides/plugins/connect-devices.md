# Connect Devices

Open a connection once, use it in every step and observer, and close it when the plugin stops.

## Share a Connection

A **resource** opens the first time something asks for it and closes with the plugin:

```python
import asyncio

from dokime_sdk import Plugin
from dokime_sdk.operations import Resource, Setting, Settings


class SupplySettings(Settings):
    host: str = Setting.text("Supply Host", default="192.168.1.40")
    port: int = Setting.integer("Supply Port", default=5025, min=1, max=65535)


class Supply(Resource):
    async def open(self, ctx):
        settings = ctx.settings(SupplySettings)
        self.reader, self.writer = await asyncio.open_connection(settings.host, settings.port)
        self.lock = asyncio.Lock()

    async def close(self):
        self.writer.close()
        await self.writer.wait_closed()

    async def query(self, command: str) -> str:
        async with self.lock:
            self.writer.write(f"{command}\n".encode())
            await self.writer.drain()
            return (await self.reader.readline()).decode().strip()


class BenchPlugin(Plugin):
    resources = [Supply]
    settings = [SupplySettings]
```

The lock keeps an observer and a step from talking over each other.

Use it anywhere there is a context:

```python
class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.1

    async def sample(self, ctx):
        supply = await ctx.resource(Supply)
        return Rail(voltage=float(await supply.query("MEAS:VOLT?")))
```

## Use a Blocking Driver

Most instrument libraries block. Call them in a thread, so sampling goes on meanwhile:

```python
voltage = await asyncio.to_thread(instrument.query_ascii_values, "MEAS:VOLT?")
```

## Leave the Bench Safe

`cleanup` runs after every test, also when a step failed or the operator stopped it:

```python
    async def cleanup(self, ctx):
        supply = await ctx.resource(Supply)
        await supply.query("OUTP OFF;*OPC?")
```

## Secrets

Declare a password or token, and let the operator store it under **Settings > Secrets**. It never appears in the code, the
evidence or a report.

```python
from dokime_sdk.operations import Secret

TOKEN = Secret("Supply Token", identifier="supply_token")


class BenchPlugin(Plugin):
    secrets = [TOKEN]
```

Read it with `await ctx.secret(TOKEN)`. If it is missing, the run fails with a message that says which secret to store.

## Record What Was Tested

Serial numbers and firmware versions belong to the evidence:

```python
from dokime_sdk import TraceabilityEntry

await ctx.traceability(TraceabilityEntry("Firmware", "1.4.2", identifier="firmware"))
```

Dokime adds its own version, the operator, the PC and the versions of your plugins.

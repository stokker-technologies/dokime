# Operations and Settings

An **operation** is a function other programs can call through the host, such as "read the serial number". A **setting** is a
value the operator changes in the app, such as an address.

## Declare an Operation

Describe the request and its reply, then write the function:

```python
from dokime_sdk import Plugin
from dokime_sdk.operations import Model, Request, Visibility, operation


class Voltage(Model):
    volts: float


class Measure(Request[Voltage]):
    channel: int


@operation("supply.measure", visibility=Visibility.PUBLIC, description="Measure One Channel")
async def measure(ctx, request: Measure) -> Voltage:
    return Voltage(volts=12.0)


class BenchPlugin(Plugin):
    operations = [measure]
```

`Request[None]` declares a request without a reply.

| Visibility | Who can call it |
| --- | --- |
| `PUBLIC` | Clients, [assistants](../app/assistants.md) and other plugins |
| `PROTECTED` | Other plugins |
| `PRIVATE` | This plugin only |

## Call It

From a test of the same plugin, with the types you declared:

```python
reading = await ctx.operation(Measure(channel=1))
print(reading.volts)
```

From another plugin or a client, by name:

```python
reading = await client.operation("bench.supply.measure", {"channel": 1})
```

From a terminal:

```sh
dokime --remote lab.pair operation call bench.supply.measure --json '{"channel": 1}'
```

## Share a Device Safely

A **lane** limits how many operations run at once. With a serial lane, calls to one instrument wait for each other:

```python
from dokime_sdk import Lane

instrument = Lane("instrument", serial=True)


@operation("supply.reset", lane=instrument)
async def reset(ctx, request: Reset) -> None: ...


class BenchPlugin(Plugin):
    lanes = [instrument]
    operations = [reset]
```

## Retry and Time Out

```python
from dokime_sdk.operations import OperationPolicy, RetryPolicy

patient = OperationPolicy(timeout=60, retries=RetryPolicy(total_attempts=3, initial=0.5, maximum=5))
```

Pass it as `policy=` to `@operation`, `@step` or a single call. Only retry what is safe to do twice.

Raise an `OperationError` to say whether trying again can help:

```python
from dokime_sdk.operations import OperationError

raise OperationError("transient", message="The supply did not answer", action="Check the Cable")
```

A driver raises its own exceptions. Turn them into an `OperationError` in one place, on the plugin:

```python
def explain(error: Exception) -> OperationError | None:
    if isinstance(error, ConnectionError):
        return OperationError("transient", message=str(error), action="Reconnect the Supply")
    return None


class BenchPlugin(Plugin):
    failure = explain
```

An exception it returns `None` for is not tried again, and its text is the message.

## Settings

```python
from datetime import timedelta

from dokime_sdk.operations import Setting, Settings


class SupplySettings(Settings):
    address: str = Setting.text("Supply Address", default="192.168.1.40:5025")
    timeout: timedelta = Setting.duration("Answer Timeout", default=2, max=30)


class BenchPlugin(Plugin):
    settings = [SupplySettings]
```

Operators change them under **Settings > Plugins**. Read them anywhere with `ctx.settings(SupplySettings).address`. New
values apply when the plugin restarts.

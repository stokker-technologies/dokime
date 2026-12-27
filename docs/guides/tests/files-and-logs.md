# Files and Logs

Keep the files a device writes with the run, and turn its log lines into data.

## Attach a File

```python
await ctx.artifact("scope/burst-01.png", Path("burst-01.png"), caption="Load Step at 5 A")
```

The name can hold a folder. Bytes work as well as a path, and a large file is sent in parts.

## Capture Files From a Device

A `Source` says where files are:

| | |
| --- | --- |
| `Source.plugin(path)` | On the PC the plugin runs on |
| `Source.host(path)` | On the PC the host runs on |
| `Source.ftp(url, secret=...)` | On an FTP server the host can reach |

Three calls take them in, each on `ctx`:

| | |
| --- | --- |
| `ctx.copy` | Copies the files once, now |
| `ctx.stream` | Follows files that grow, such as logs, and appends each new part |
| `ctx.mirror` | Copies every new or changed file whole, and keeps the latest version |

```python
from dokime_sdk.templates import Source, TestTemplate, step


class Soak(TestTemplate):
    @step("Soak")
    async def soak(self, ctx):
        await ctx.copy(Source.plugin("/etc/device/config.toml"), "config.toml")
        logs = await ctx.stream(Source.plugin("/var/log/device", include=("*.log",)), "logs")
        await ctx.sleep(60)
        result = await logs.stop()
        await ctx.note(f"{len(result.artifacts)} logs, {len(result.gaps)} gaps")
```

`include` and `exclude` take patterns, and `.newest()` keeps only the newest match. Without `include`, the path is one
file. `stream` starts where a file ends now, so it holds what was
written during the run. A capture you don't stop ends with the run. A **gap** says where a file could not be followed, for example because the
device replaced it.

## Search a Log

A `TextObserver` follows files and matches every new line. Each hit becomes a record:

```python
from dokime_sdk.templates import Source, TextObserver, criterion


class DeviceLog(TextObserver):
    source = Source.plugin("/var/log/device", include=("*.log",))
    patterns = {"fault": r"FAULT (?P<code>\w+)", "reboot": r"Booting"}


class LoggedSoak(TestTemplate):
    observers = (DeviceLog,)

    @criterion("No Faults")
    async def no_faults(self, ctx):
        hits = await ctx.records(DeviceLog.matches).read()
        return not any(hit.value.pattern == "fault" for hit in hits)
```

A hit keeps the pattern's name, the file, the line and the named groups, here `code`. Lines written before the run started
are left out. Files are read every second; set `interval` to change that.

For a binary file, subclass `BinaryObserver`: its `sample(self, ctx, data)` receives the new bytes.

## Read Over FTP

Declare the password as a [secret](../plugins/connect-devices.md#secrets) of your plugin and name its identifier in the source:

```python
from dokime_sdk.operations import Secret

FTP_PASSWORD = Secret("FTP Password", identifier="ftp_password")

logs = Source.ftp("ftp://user@192.168.1.50/logs", secret="ftp_password", include=("*.log",))
```

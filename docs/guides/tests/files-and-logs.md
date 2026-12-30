# Capture Files and Logs

A device often keeps its own evidence: a log, a waveform file, a picture. Store it with the run, so nobody has to look for
it later.

| You want to | Do this |
| --- | --- |
| Keep a file your test made | [Attach it](#attach-a-file) |
| Keep files a device writes during the test | [Capture them](#capture-files-from-a-device) |
| React to lines in a log | [Search the log](#search-a-log) |

## Attach a File

Give it a name, which can include a folder, and a caption for the report. Pictures, audio and video show in the app.

```rust
let picture = ArtifactFile {
    caption: "Load step at 5 A".into(),
    ..ArtifactFile::new("scope/burst-01.png", Path::new("burst-01.png"))
};
ctx.artifact(picture).await?;
```

```python
await ctx.artifact("scope/burst-01.png", Path("burst-01.png"), caption="Load step at 5 A")
```

```csharp
await context.ArtifactAsync("scope/burst-01.png", new FileInfo("burst-01.png"), caption: "Load step at 5 A");
```

```cpp
ctx.artifact("scope/burst-01.png", std::filesystem::path("burst-01.png"), {.caption = "Load step at 5 A"});
```

You can pass bytes instead of a path. Size doesn't matter, because a large file is sent in parts.

## Capture Files From a Device

First say where the files are. A **source** is a path on the plugin's PC, on the host's PC or on an FTP server. Then choose
how to take them:

| | |
| --- | --- |
| **Copy** | Takes the files once, now. For a configuration file |
| **Stream** | Follows files that grow and stores each new part. For logs |
| **Mirror** | Copies a file again whenever it changes and keeps the latest version. For a status file |

This step copies a configuration, then follows the logs for a minute:

```rust
async fn soak(ctx: &Context) -> Result<()> {
    ctx.copy(Source::plugin("/etc/device/config.toml"), "config.toml").await?;

    let logs = Source { include: vec!["*.log".into()], ..Source::plugin("/var/log/device") };
    let capture = ctx.stream(logs, "logs", Duration::from_secs(1)).await?;
    ctx.sleep(Duration::from_secs(60)).await?;
    let result = capture.stop().await?;

    ctx.note(format!("{} logs, {} gaps", result.artifacts.len(), result.gaps.len())).await?;
    Ok(())
}
```

```python
from dokime_sdk.templates import Source


class SoakTest(TestTemplate):
    @step("Soak")
    async def soak(self, ctx):
        await ctx.copy(Source.plugin("/etc/device/config.toml"), "config.toml")

        logs = await ctx.stream(Source.plugin("/var/log/device", include=("*.log",)), "logs")
        await ctx.sleep(60)
        result = await logs.stop()

        await ctx.note(f"{len(result.artifacts)} logs, {len(result.gaps)} gaps")
```

```csharp
[Step("Soak")]
public async Task Soak(Context context)
{
  await context.CopyAsync(Source.Plugin("/etc/device/config.toml"), "config.toml");

  var logs = await context.StreamAsync(Source.Plugin("/var/log/device", include: ["*.log"]), "logs");
  await context.SleepAsync(TimeSpan.FromMinutes(1));
  var result = await logs.StopAsync(context);

  await context.NoteAsync($"{result.Artifacts.Count} logs, {result.Gaps.Count} gaps");
}
```

```cpp
void soak(Context &ctx) {
  ctx.copy(Source::plugin("/etc/device/config.toml"), "config.toml");

  const auto logs = ctx.stream(Source::plugin("/var/log/device", {.include = {"*.log"}}), "logs");
  ctx.sleep(std::chrono::minutes(1));
  const auto result = logs.stop(ctx);

  ctx.note(std::to_string(result.artifacts.size()) + " logs, " + std::to_string(result.gaps.size()) + " gaps");
}
```

Good to know:

- A path without a pattern is one file. With a pattern, it is a folder. `*.log` looks in the folder itself, `**/*.log` also in
  the folders below.
- **Stream** starts at the end of each file, so you get what was written during the run and not last week's lines.
- A capture you don't stop ends with the run.
- A **gap** tells you where a file could not be followed, for example because the device replaced it.

## Search a Log

A **text observer** reads each new line and compares it with your patterns. Every match becomes a record, which you can plot,
list in the report or judge:

```rust
#[derive(Default)]
struct DeviceLog;

impl Schedule for DeviceLog {}

impl TextObserver for DeviceLog {
    const PATTERNS: &'static [(&'static str, &'static str)] = &[("fault", r"FAULT (?P<code>\w+)")];

    fn source(&self) -> Source {
        Source { include: vec!["*.log".into()], ..Source::plugin("/var/log/device") }
    }
}

async fn no_faults(ctx: &Context) -> Result<bool> {
    Ok(ctx.records(DeviceLog::matches()).count().await? == 0)
}

fn template() -> Template {
    Template {
        observers: vec![ObserverType::text::<DeviceLog>()],
        criteria: vec![Criterion::new("No Faults", no_faults)],
        ..Template::of::<LoggedSoak>()
    }
}
```

```python
from dokime_sdk.templates import TextObserver, criterion


class DeviceLog(TextObserver):
    source = Source.plugin("/var/log/device", include=("*.log",))
    patterns = {"fault": r"FAULT (?P<code>\w+)"}


class LoggedSoak(TestTemplate):
    observers = (DeviceLog,)

    @criterion("No Faults")
    async def no_faults(self, ctx):
        return await ctx.records(DeviceLog.matches).count() == 0
```

```csharp
public sealed class DeviceLog : TextObserver<DeviceLog>
{
  public override Source Source => Source.Plugin("/var/log/device", include: ["*.log"]);
  public override IReadOnlyDictionary<string, string> Patterns =>
    new Dictionary<string, string> { ["fault"] = @"FAULT (?<code>\w+)" };
}

public sealed class LoggedSoak : TestTemplate
{
  public override IReadOnlyList<Observer> Observers => [new DeviceLog()];

  [Criterion("No Faults")]
  public async Task<bool> NoFaults(Context context) => await context.Records(DeviceLog.Matches).CountAsync() == 0;
}
```

```cpp
struct DeviceLog : TextObserver<DeviceLog> {
  static Source source() {
    return Source::plugin("/var/log/device", {.include = {"*.log"}});
  }
  static std::vector<Pattern> patterns() {
    return {{"fault", R"(FAULT (?P<code>\w+))"}};
  }
};

class LoggedSoak : public TestTemplate {
public:
  bool no_faults(Context &ctx) {
    return ctx.records<LogMatch>(DeviceLog::matches()).count() == 0;
  }

  static Template definition() {
    const auto criterion = Criterion::method<&LoggedSoak::no_faults>("No Faults");
    return Template::from<LoggedSoak>({}, {.criteria = {criterion}, .observers = {Observer::from<DeviceLog>()}});
  }
};
```

Each match keeps the pattern's name, the file, the whole line and the named groups, such as `code` here. The log is read
every second. Set the observer's interval to change that.

## Read Over FTP

Store the password as a [secret](../plugins/settings-and-secrets.md#declare-a-secret), and name it in the source:

```rust
const FTP_PASSWORD: Secret = Secret::new("FTP Password", "ftp_password");

fn logs() -> Source {
    Source {
        include: vec!["*.log".into()],
        secret: FTP_PASSWORD.identifier.into(),
        ..Source::ftp("ftp://user@bench-pc/logs")
    }
}
```

```python
from dokime_sdk.operations import Secret

FTP_PASSWORD = Secret("FTP Password", identifier="ftp_password")

logs = Source.ftp("ftp://user@bench-pc/logs", secret="ftp_password", include=("*.log",))
```

```csharp
var password = new Dokime.Operations.Secret("FTP Password", "ftp_password");

var logs = Source.Ftp("ftp://user@bench-pc/logs", include: ["*.log"], secret: password);
```

```cpp
const dokime::operations::Secret ftp_password{.label = "FTP Password", .identifier = "ftp_password"};

const auto logs = Source::ftp("ftp://user@bench-pc/logs", {.include = {"*.log"}}, ftp_password);
```

The **host** opens this connection, so the FTP server must be reachable from the host's PC.

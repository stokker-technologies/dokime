# Connect a Device

Open the connection to your instrument once. Every step and observer then shares it, and Dokime closes it with the plugin.

## Declare a Resource

A **resource** is something that is opened and closed, such as a connection. This one talks to a power supply over the
network. `query` waits its turn, so an observer and a step never talk over each other:

```rust
use dokime::operations::{Context, Resource};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufStream};
use tokio::net::TcpStream;
use tokio::sync::Mutex;

struct Supply(Mutex<BufStream<TcpStream>>);

impl Resource for Supply {
    async fn open(_: &Context) -> Result<Self> {
        let stream = TcpStream::connect("192.168.1.40:5025").await?;
        Ok(Self(Mutex::new(BufStream::new(stream))))
    }
}

impl Supply {
    async fn query(&self, command: &str) -> Result<String> {
        let mut stream = self.0.lock().await;
        stream.write_all(format!("{command}\n").as_bytes()).await?;
        stream.flush().await?;
        let mut answer = String::new();
        stream.read_line(&mut answer).await?;
        Ok(answer.trim().into())
    }
}
```

```python
import asyncio

from dokime_sdk.operations import Resource


class Supply(Resource):
    async def open(self, ctx):
        self.reader, self.writer = await asyncio.open_connection("192.168.1.40", 5025)
        self.lock = asyncio.Lock()

    async def close(self):
        self.writer.close()

    async def query(self, command: str) -> str:
        async with self.lock:
            self.writer.write(f"{command}\n".encode())
            return (await self.reader.readline()).decode().strip()
```

```csharp
using System.Net.Sockets;

public sealed class Supply : Dokime.Operations.Resource
{
  private readonly SemaphoreSlim turn = new(1);
  private readonly TcpClient client = new();
  private StreamReader? reader;

  public override async Task OpenAsync(Dokime.Operations.Context context)
  {
    await client.ConnectAsync("192.168.1.40", 5025);
    reader = new StreamReader(client.GetStream());
  }

  public override Task CloseAsync()
  {
    client.Dispose();
    return Task.CompletedTask;
  }

  public async Task<string> QueryAsync(string command)
  {
    await turn.WaitAsync();
    try
    {
      await client.GetStream().WriteAsync(System.Text.Encoding.ASCII.GetBytes($"{command}\n"));
      return await reader!.ReadLineAsync() ?? throw new IOException("The supply closed the connection");
    }
    finally
    {
      turn.Release();
    }
  }
}
```

```cpp
class Supply : public dokime::operations::Resource {
public:
  void open(dokime::operations::Context &) override {
    driver_.connect("192.168.1.40", 5025); // Your vendor's driver.
  }
  void close() override {
    driver_.disconnect();
  }

  std::string query(const std::string &command) {
    const std::lock_guard turn(mutex_);
    return driver_.query(command);
  }

private:
  Driver driver_;
  std::mutex mutex_;
};
```

List it on the plugin:

```rust
Plugin { resources: vec![PluginResource::of::<Supply>()], ..Plugin::of::<BenchPlugin>("1.0.0") }
```

```python
class BenchPlugin(Plugin):
    resources = [Supply]
```

```csharp
public sealed class BenchPlugin : Dokime.Plugin
{
  public override IReadOnlyList<Type> Resources => [typeof(Supply)];
}
```

```cpp
class BenchPlugin : public dokime::Plugin {
public:
  BenchPlugin()
      : dokime::Plugin(dokime::Plugin::from<BenchPlugin>("1.0.0", {.resources = {dokime::PluginResource::of<Supply>()}})) {}
};
```

The address doesn't belong in the code, because it differs from bench to bench. Make it a
[setting](settings-and-secrets.md).

## Use It

Ask the context for the resource, in a step, an observer or an operation. The first one to ask opens the connection:

```rust
async fn sample(&mut self, ctx: &operations::Context) -> Result<Rail> {
    let supply = ctx.resource::<Supply>().await?;
    let voltage = supply.query("MEAS:VOLT?").await?;
    Ok(Rail { voltage: voltage.parse().map_err(dokime::Error::other)? })
}
```

```python
async def sample(self, ctx):
    supply = await ctx.resource(Supply)
    return Rail(voltage=float(await supply.query("MEAS:VOLT?")))
```

```csharp
public override async Task<Rail> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default)
{
  var supply = await context.Resource<Supply>();
  return new Rail { Voltage = double.Parse(await supply.QueryAsync("MEAS:VOLT?"), CultureInfo.InvariantCulture) };
}
```

```cpp
Rail sample(dokime::operations::Context &ctx) {
  auto supply = ctx.resource<Supply>();
  return {.voltage = std::stod(supply->query("MEAS:VOLT?"))};
}
```

If opening fails, the step fails with the driver's message, and the next one to ask tries again.

## Keep Slow Calls From Blocking

Many instrument drivers wait inside a call until the device answers.

- **Python and Rust** run your steps and observers on a shared event loop. A call that blocks also stops the sampling of
  everything else, so move it to a thread.
- **C#** shares a pool of threads. Prefer the driver's `Async` methods, or use `Task.Run`.
- **C++** runs each handler on a thread of its own, so a blocking call is fine.

```rust
let voltage = tokio::task::spawn_blocking(move || driver.read_voltage()).await.map_err(dokime::Error::other)?;
```

```python
voltage = await asyncio.to_thread(driver.read_voltage)
```

```csharp
var voltage = await Task.Run(driver.ReadVoltage);
```

## Leave the Bench Safe

Turn the output off in the template's [cleanup](../tests/criteria.md#always-clean-up), not in `close`. Cleanup runs after every
test. `close` runs only when the plugin stops, which can be hours later.

## Say Which Device You Tested

Read serial numbers and firmware versions from the device and store them as **traceability**. They show in the report:

```rust
ctx.traceability("firmware", "1.4.2".into(), "Firmware", "", "").await?;
```

```python
from dokime_sdk import TraceabilityEntry

await ctx.traceability(TraceabilityEntry("Firmware", "1.4.2", identifier="firmware"))
```

```csharp
await context.TraceabilityAsync("firmware", "1.4.2", "Firmware");
```

```cpp
dokime::model::v1::Value version;
version.set_text("1.4.2");
ctx.traceability("firmware", version, "Firmware");
```

Dokime adds its own version, the operator, the PC and your plugins' versions by itself.

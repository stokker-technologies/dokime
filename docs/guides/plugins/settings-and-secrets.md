# Add Settings and Secrets

The same plugin often runs on several benches, each with its own addresses and passwords. Declare them, and whoever installs
the plugin fills them in without touching the code.

- A **setting** is a value anyone may see, such as an address or a timeout.
- A **secret** is a password or a token. It is stored encrypted by the operating system and never appears in results.

## Declare a Setting

```rust
use dokime::{Setting, SettingKind};

fn address() -> Setting {
    Setting {
        identifier: "supply_address".into(),
        label: "Supply Address".into(),
        description: "Host and port of the power supply".into(),
        kind: SettingKind::Text { default: "192.168.1.40:5025".into(), choices: vec![] },
        required: false,
    }
}

fn plugin() -> Plugin {
    Plugin { settings: vec![address()], ..Plugin::of::<BenchPlugin>("1.0.0") }
}
```

```python
from datetime import timedelta

from dokime_sdk.operations import Setting, Settings


class SupplySettings(Settings):
    address: str = Setting.text("Supply Address", default="192.168.1.40:5025", description="Host and port of the power supply")
    timeout: timedelta = Setting.duration("Answer Timeout", default=2, max=30)


class BenchPlugin(Plugin):
    settings = [SupplySettings]
```

```csharp
public sealed class SupplySettings : Dokime.Operations.Settings
{
  public string Address => Read<string>("supply_address");
  public TimeSpan Timeout => Read<TimeSpan>("answer_timeout");

  public override IReadOnlyList<Setting> Declarations =>
  [
    new TextSetting("Supply Address", "supply_address", "192.168.1.40:5025", Description: "Host and port of the power supply"),
    new DurationSetting("Answer Timeout", "answer_timeout", TimeSpan.FromSeconds(2), Maximum: TimeSpan.FromSeconds(30)),
  ];
}

public sealed class BenchPlugin : Dokime.Plugin
{
  public override IReadOnlyList<Type> Settings => [typeof(SupplySettings)];
}
```

```cpp
class SupplySettings : public dokime::operations::Settings {
public:
  using Settings::Settings;
  const std::string address = setting<std::string>("Supply Address", "supply_address", "192.168.1.40:5025",
                                                   {.description = "Host and port of the power supply"});
  const std::chrono::duration<double> timeout =
      setting("Answer Timeout", "answer_timeout", std::chrono::duration<double>(2), {.maximum = std::chrono::seconds(30)});
};

class BenchPlugin : public dokime::Plugin {
public:
  BenchPlugin()
      : dokime::Plugin(dokime::Plugin::from<BenchPlugin>("1.0.0", {.settings = {dokime::PluginSettings::of<SupplySettings>()}})) {}
};
```

A setting is a text, a whole number, a number, a switch or a duration. It can have limits or a list of choices, and Dokime
refuses anything else. Mark it as required if there is no sensible default. The plugin then doesn't start until someone
enters a value.

## Read It

```rust
let address: String = ctx.setting("supply_address").await?;
```

```python
address = ctx.settings(SupplySettings).address
```

```csharp
var address = context.Settings<SupplySettings>().Address;
```

```cpp
const auto address = ctx.settings<SupplySettings>().address;
```

Operators change settings in the app under **Settings > Plugins**. A new value applies once the plugin restarts.

## Declare a Secret

```rust
const TOKEN: Secret = Secret::new("Supply Token", "supply_token");

fn plugin() -> Plugin {
    Plugin { secrets: vec![TOKEN], ..Plugin::of::<BenchPlugin>("1.0.0") }
}
```

```python
from dokime_sdk.operations import Secret

TOKEN = Secret("Supply Token", identifier="supply_token")


class BenchPlugin(Plugin):
    secrets = [TOKEN]
```

```csharp
public sealed class BenchPlugin : Dokime.Plugin
{
  public static readonly Secret Token = new("Supply Token", "supply_token");

  public override IReadOnlyList<Secret> Secrets => [Token];
}
```

```cpp
const dokime::operations::Secret token{.label = "Supply Token", .identifier = "supply_token"};

class BenchPlugin : public dokime::Plugin {
public:
  BenchPlugin() : dokime::Plugin(dokime::Plugin::from<BenchPlugin>("1.0.0", {.secrets = {token}})) {}
};
```

Then read it where you need it:

```rust
let token = String::from_utf8(ctx.secret(&TOKEN).await?).map_err(dokime::Error::other)?;
```

```python
token = await ctx.secret(TOKEN)
```

```csharp
var token = System.Text.Encoding.UTF8.GetString(await context.SecretAsync(BenchPlugin.Token));
```

```cpp
const auto value = ctx.secret(token);
```

Operators store the value under **Settings > Secrets**. If it is missing, the test fails with a message that says which secret to
store. `dokime plugin secrets list bench` shows which of a plugin's secrets are
stored.

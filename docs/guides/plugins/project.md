# Set Up a Plugin Project

A **plugin** is a normal project in your language. It holds your tests, the code that talks to your devices, and a
`dokime.toml` that tells Dokime how to build and start it.

## Create It

```sh
dokime plugin new my-project --lang python
```

`--lang` also takes `rust`, `csharp` and `cpp`. You get a project that runs right away:

```text
my-project/
├── dokime.toml            Name, version and start command
├── mise.toml              The tools and tasks of the project
├── src/my_project/plugin/
│   ├── __init__.py        The plugin and what it offers
│   ├── operations/        Functions for other programs
│   └── suites/            One folder per suite, one file per test
└── tests/                 Tests of your plugin
```

This is the Python layout. The other languages follow the same idea.

## Declare What It Offers

A **suite** groups tests that belong together, and the plugin lists its suites. Dokime doesn't search your code, so operators
see exactly what you list:

```rust
use dokime::{Plugin, Result, Suite};

struct ClimateSuite;
struct ChamberPlugin;

fn climate() -> Suite {
    Suite { templates: vec![SoakTest::template()], ..Suite::of::<ClimateSuite>() }
}

pub fn plugin() -> Plugin {
    Plugin { suites: vec![climate()], ..Plugin::of::<ChamberPlugin>("1.0.0") }
}

fn main() -> Result<()> {
    plugin().run()
}
```

```python
from dokime_sdk import Plugin, Suite


class ClimateSuite(Suite):
    templates = [SoakTest]


class ChamberPlugin(Plugin):
    suites = [ClimateSuite]


if __name__ == "__main__":
    ChamberPlugin().run()
```

```csharp
public sealed class ClimateSuite : Suite
{
  public override IReadOnlyList<Type> Templates => [typeof(SoakTest)];
}

public sealed class ChamberPlugin : Dokime.Plugin
{
  public override IReadOnlyList<Type> Suites => [typeof(ClimateSuite)];
}

public static class Program
{
  public static Task Main() => new ChamberPlugin().RunAsync();
}
```

```cpp
class ClimateSuite : public dokime::Suite {
public:
  static dokime::Suite definition() {
    return dokime::Suite::from<ClimateSuite>({}, {.templates = {SoakTest::definition()}});
  }
};

class ChamberPlugin : public dokime::Plugin {
public:
  ChamberPlugin() : dokime::Plugin(dokime::Plugin::from<ChamberPlugin>("1.0.0", {.suites = {ClimateSuite::definition()}})) {}
};

int main() {
  ChamberPlugin{}.serve();
}
```

:::note[Version 0.1.28]
With the released Rust, C# and C++ packages of version 0.1.28, give each suite its full identifier, such as `chamber.climate`.
Later versions add the first part themselves.
:::

## Choose Names That Last

Names come from your classes. The class `SoakTest` in the suite `ClimateSuite` of `ChamberPlugin` becomes
`chamber.climate.soak_test`. That is its **identifier**, and stored results refer to it. Operators see a readable label instead,
such as "Soak Test".

You can rename a label at any time. If you rename the identifier, Dokime treats it as a different test, and its old results
stay under the old name. To rename a class and keep the history, set the identifier yourself.
[Names and Identifiers](../../explanation/names.md) explains the idea.

## Work on It

| Command | What it does |
| --- | --- |
| `dokime plugin dev .` | Builds the plugin and opens it on a temporary host |
| `dokime plugin check .` | Finds wrong declarations without running a test |
| `mise run test` | Runs the tests of your plugin |
| `mise run check` | Checks style, types and declarations |

After a change, stop `dokime plugin dev` with Ctrl+C and start it again. Its data is temporary, so you can try anything.

## Next

- [Connect a Device](connect-devices.md)
- [Package and Install a Plugin](package.md)
- [`dokime.toml`](../../reference/manifest.md)

# Names and Identifiers

Everything you declare in a plugin has two names. The **label** is for people. The **identifier** is for programs and for the
stored results.

| | Label | Identifier |
| --- | --- | --- |
| **Looks like** | Output Voltage | `chamber.climate.soak_test` |
| **Seen by** | Operators and readers of a report | Scripts, the `dokime` command, saved evidence |
| **Can you change it?** | Any time | Only if you accept that Dokime sees something new |

## Where They Come From

You rarely write either. Dokime takes both from the names in your code:

- The identifier is the class name in lower case with underscores: `LoadPoint` becomes `load_point`.
- The label is the same name in words: "Load Point".
- For a plugin, a suite and a test template, the endings `Plugin`, `Suite` and `TestTemplate` are dropped. `ClimateSuite` becomes
  `climate`.

A plugin puts its own identifier in front of everything it declares, so that two plugins can both have a `rail`:

```text
chamber                       the plugin       ChamberPlugin
chamber.climate               a suite          ClimateSuite
chamber.climate.soak_test     a test           SoakTest
chamber.thermal               a stream         Thermal
```

## Why Renaming Matters

Stored results refer to the identifier. If you rename the class `SoakTest` to `ThermalSoak`, its identifier changes too. Dokime then
sees a new test. Yesterday's runs keep the old name, and a script that asks for the old one finds nothing.

You can avoid that. Rename the class and state the old identifier next to it:

```rust
Template { identifier: "soak_test".into(), ..Template::of::<ThermalSoak>() }
```

```python
class ThermalSoak(TestTemplate):
    identifier = "soak_test"
```

```csharp
public sealed class ThermalSoak : TestTemplate
{
  public override string Identifier => "soak_test";
}
```

```cpp
Template::from<ThermalSoak>({}, {.identifier = "soak_test"});
```

If the meaning changes, let the identifier change too. A stream that used to hold volts and now holds millivolts should not
continue under the old name.

## Why Labels Have No Units

Write "Output Voltage" and give the unit in its own field. Dokime places the unit where it belongs: next to the value in a tile,
on the axis of a plot, inside the input field of a parameter. With the unit inside the label, you'd see it twice or in the wrong
place.

## Related

- [Set Up a Plugin Project](../guides/plugins/project.md#choose-names-that-last)
- [Manifest](../reference/manifest.md): the plugin's identifier in `dokime.toml`.

# Project Guidance

## Project Tooling

- Use `mise tasks`. Run focused work with `mise run`.
- Branch names follow the conventional commit conventions. (e.g. `feat: storage engine` becomes `feat/storage-engine`)

## Development Policies

- The `dokime` project is in development, breaking APIs and storage formats is allowed. Legacy compatibility is out of scope.
- Breaking changes are encouraged if they leader to cleaner, more idiomatic or streamlined code.
- There must be no unjustified increase in project complexity - a reduction in managed lines of code is always a win.

## Machine Resources

- Every process makes maximal use of the machine: spread work across all CPU cores, and use the GPU wherever it fits (rendering, plotting, bulk numeric work).
- Long work such as report production, sealing, finalization, exports and plot reads runs in parallel and never queues behind one thread, lock or connection while cores sit idle.
- Interactive views stay live: background work never holds a resource that a view's read waits on.

## API Style

- Build public APIs, in every language and SDK, as standalone values composed together: constructors or initializers with named fields, with collections passed in. Never use fluent setter chains or builders nested inside one another.
- Keep one way to write each thing; do not offer a chained form beside the composed one.
- Methods that derive a new value from an existing one (such as an expression transform) are fine; methods that fill in a value under construction are not.

```python
# Avoid: nested, chained builders
Section("Supply").plot(time_series(voltage).trace(Trace(current).axis(TraceAxis.RIGHT)).label("Supply Rails"))

# Prefer: standalone values, then compose them
current = Trace(PSU.field("output_current"), axis=TraceAxis.RIGHT)
rails = TimeSeries("Supply Rails", traces=[Trace(voltage), current])
supply = Section("Supply", cards=[rails])
```

## Documentation

- Use documentation in `docs/` as a source of truth for the project.
- Never edit documentation in `docs/`. This is user managed.
- Do not add tests for docs and the related sites and frontends.

## Plugins

- Plugins in `plugins/` are self contained and nothing except acceptance and system tests and benchmarks can reference them.

# Test Behavior

The exact rules a running test follows. They are the same in every language. For the reasons behind them, read
[Life of a Test](../explanation/life-of-a-test.md) and [How Results Are Decided](../explanation/results.md).

## Parameters

| Value | Rust | Python | C# | C++ |
| --- | --- | --- | --- | --- |
| Yes or no | `bool` | `bool` | `bool` | `bool` |
| Whole number | `i64`, `i32` | `int` | `long`, `int` | `std::int64_t`, `std::int32_t` |
| Whole number from zero | `u64`, `u32` | `UInt64` | `ulong`, `uint` | `std::uint64_t`, `std::uint32_t` |
| Number | `f64` | `float` | `double` | `double` |
| Text | `String` | `str` | `string` | `std::string` |
| File | `File` | `File` | `File` | `dokime::File` |
| List | `Vec<T>` | `list[T]` | `IReadOnlyList<T>` | `std::vector<T>` |
| May be left out | `Option<T>` | `T \| None` | `T?` | `std::optional<T>` |

- A parameter has a default or a sweep, not both.
- A parameter without either must be filled in, unless its type allows a missing value.
- `min` and `max` are inclusive. They must be finite, and `min` can't exceed `max`.
- A default must be one of the choices, if there are any.
- A sweep makes one case per value. Several sweeps are combined, so two sweeps of three values make nine cases.
- A list is one value of one case. It doesn't make more cases.
- The host checks limits and choices whoever creates the case: the app, a script or the command.
- A case is built when it's created and again when it runs. Both must give the same steps, so build it from its parameters alone.

## Stream and Record Fields

| Value | Rust | Python | C# | C++ |
| --- | --- | --- | --- | --- |
| Number | `f64`, `f32` | `float` | `double`, `float` | `double`, `float` |
| Whole number | `i64`, `i32`, `u64`, `u32` | `int`, `UInt64` | `long`, `int`, `ulong`, `uint` | 32 or 64 bit integers |
| Yes or no, text | `bool`, `String` | `bool`, `str` | `bool`, `string` | `bool`, `std::string` |
| Bytes | `Vec<u8>` | `bytes` | `ByteString` | `std::vector<std::uint8_t>` |
| May be missing | `Option<T>` | `T \| None` | `T?` | `std::optional<T>` |
| Several values | `Vec<T>` | `list[T]` | `IReadOnlyList<T>` | `std::vector<T>` |

Python also takes a text or whole-number `Enum`, `Literal["idle", "charging"]`, `datetime` with a time zone, `date`, `timedelta`,
`dict[str, T]` and a `Model` with fields of its own.

## Sampling

- An observer samples once per second unless it states an interval, or names a duration setting that holds one.
- Sampling starts after `initialize` and ends with the last step. While criteria and `cleanup` run, nothing is sampled.
- Each run gets a fresh observer. Its `close` runs when sampling ends.
- One read can fill several streams. It may leave a stream out, or return several rows for it.
- **A failed read** leaves a gap in every stream of that observer. The run gets a note when reading fails and another when it
  works again.
- **A strict observer** ends the run as interrupted at its first failed read.
- **A late observer** skips the samples it missed, and the stream gets a gap.
- **A window observer** returns many rows per call, one for each sample of the window it was asked for. Use it for fast streams.

## Samples a Step Writes

A step can write many rows at once to a stream that no observer fills.

- `interval` is the time between two rows. `start` is the time of the first.
- Without `start`, the last row lands at the current time. If that would overlap the samples before, the rows follow the last one
  instead.
- A `start` before the stream's last sample is refused.
- A long call is sent in parts. If it is cut short, the parts already sent stay.
- A step that is tried again adds its rows after those of the failed attempt.
- If a run ends and such a stream is still empty, the log has a warning that names it.

C# counts time in units of 100 ns. The other languages take nanoseconds.

## Reading Data Back

- A summary holds `count`, `min`, `max`, `first`, `last`, `sum`, `mean`, `stddev`, `median`, and the percentiles 5, 95 and 99.
- `min`, `max`, `first` and `last` have the type of the field, so a 64-bit counter stays exact. The others are floating-point
  numbers, except `sum`, which stays a whole number for whole numbers.
- A field without values can't be summarized, and asking is an error. Ask for the number of samples first if it may be empty.
- Only declared fields have a summary. For a calculated value, use a [tile](../guides/tests/documents.md) or calculate in your code.
- Asking for the last record is an error when there is none.
- Reading by step returns only what was stored while that step ran. Samples between two steps belong to neither.
- If several steps run the same function, name the step by its identifier.

## Checks

- Limits are inclusive.
- Whole numbers are compared exactly, never rounded.
- A value that isn't a number (NaN) fails its limits.
- A check needs at least one limit, or a value to equal. One without is an error.
- A criterion that returns an empty list of checks is an error.
- A criterion that has an error counts as **Errored**, and those after it are not evaluated.

## Prompts

- A prompt without choices has **Submit** and **Cancel**. With choices, they take the place of Submit.
- A form opens with the values you give it, and returns what the operator submitted.
- A field that is required and has no value keeps the form from being submitted.
- Cancel raises an error in the step. If the step doesn't handle it, the step fails and isn't tried again.
- The test's clock keeps running while a prompt waits, and observers keep sampling.

### Answers From a Script

- An answer is matched by the text of the question or the label of the form.
- A field you leave out keeps the value the test filled in.
- A prompt without an answer stops the run with an error.
- So does an answer that no prompt asked for. It usually points to a typing mistake.

## Files and Captures

- A path without `include` is one file. With it, the path is a folder.
- `exclude` wins over `include`, and needs one.
- `newest` keeps the newest match of each `include`.
- A capture passes every second unless you state an interval or name a duration setting.
- Following a file starts at its current end, so the run holds what was written while it ran.
- A capture that you don't stop ends with the run.
- A gap names the file, the position and the reason, for example that the device replaced the file.
- A log line is read as UTF-8. Bytes that aren't valid are replaced.
- A line without an end is held back until the end arrives, or until it reaches 1 MiB.

## Retries

- A step, criterion or operation runs once, unless its policy says otherwise.
- Retries happen only if you also mark it as safe to repeat. Switching on a supply twice may be harmless. Firing a pulse twice may
  not be.
- `total_attempts` includes the first one.
- `timeout` covers all attempts together, and `attempt_timeout` a single one.
- A pause between attempts follows the test's clock.

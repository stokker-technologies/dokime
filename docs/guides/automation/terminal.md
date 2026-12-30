# Run Tests From a Terminal

The `dokime` command can do most of what the app can. Use it over SSH on a bench without a screen, or in a shell script.

If you want to act on results, such as "stop when a board fails", [write a script with an SDK](scripts.md) instead. It gives
you typed values where the command gives you text.

## Choose the Host

Every command needs to know which host to talk to. Set it once:

```sh
export DOKIME_REMOTE=http://127.0.0.1:7000
```

For a host on another PC, use its [access file](../hosts/remote-access.md), such as `DOKIME_REMOTE=lab.pair`. In PowerShell,
write `$env:DOKIME_REMOTE = "lab.pair"`.

## See What Is There

```sh
dokime plugin list
dokime catalog list
dokime cycle list
```

They show the installed plugins, the suites with their tests, and your cycles with their results. `dokime catalog show thermal.climate`
lists the tests of one suite.

## Start a Test

First write the parameters to a file. Each one has a list of values, and each value makes a case:

```json title="parameters.json"
{ "target": [{ "number": 60.0 }, { "number": 85.0 }] }
```

Then make the cases, and start them in a new cycle:

```sh
dokime plan materialize --suite thermal.climate --template thermal.climate.thermal_soak \
  --parameters parameters.json --out cases.bin
dokime cycle create --cases cases.bin --label "Enclosure Rev C" --id-file cycle.txt
```

Without `--parameters` you get the test's own defaults and sweeps. The cycle starts at once, and `cycle.txt` holds its
identifier.

:::caution
The cases of a new cycle run at the same time. If they share an instrument, make one cycle for each case, or use a
[script](scripts.md#run-several-cases-together).
:::

## Follow It

List the runs of the cycle, and wait for one of them to end:

```sh
dokime execution list --cycle "$(cat cycle.txt)"
dokime execution wait <execution>
```

`wait` prints each phase and the result. Its exit code says only whether waiting worked. It is 0 for a failed test too.

`dokime execution stop <execution>` stops a run. It still cleans up.

## Answer a Prompt

If a run waits for an operator, show the question and answer it:

```sh
dokime execution prompt next <execution>
dokime execution prompt answer <execution> --choice Yes
```

A form takes `--value NAME=VALUE` for each field you want to change.

## Save the Results

Seal the cycle, then download the report and the evidence:

```sh
dokime cycle seal "$(cat cycle.txt)"
dokime cycle report "$(cat cycle.txt)" --out report.html
dokime cycle export "$(cat cycle.txt)" --out evidence.zip
```

`dokime cycle rerun` starts the same cases again in a new cycle.

## Use the Output in a Program

Most commands take `--json`. This prints the identifiers of all runs in a cycle:

```sh
dokime execution list --cycle "$(cat cycle.txt)" --json | jq -r '.executions[].summary.execution_id'
```

## Related

- [Command Line](../../reference/cli.md): every command and option.
- [Offer Operations](../plugins/operations.md#call-it): call a function of a plugin.

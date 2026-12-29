# Life of a Test

This page follows one test from the moment someone picks it to the moment nobody can change its result. Knowing the order helps
you decide where to put your code.

```d2 title="What the host does, in order"
direction: right
build: Build the Case
init: Initialize
run: Run the Steps
judge: Judge the Criteria
cleanup: Clean Up
seal: Seal
build -> init -> run -> judge -> cleanup -> seal
run -> cleanup: a step fails or someone stops {style.stroke-dash: 4}
init -> cleanup: fails {style.stroke-dash: 4}
```

## 1. The Case Is Built

An operator fills in the parameters, and the host asks your plugin for the resulting case: its steps and its criteria. Nothing has
touched the bench yet. This may happen days before the test runs, and it happens again when it does.

That's why a test that [chooses its steps](../guides/tests/parameters.md#choose-steps-from-the-parameters) may only look at its
parameters. If it asked an instrument or the clock, the test that runs could differ from the one the operator saw.

## 2. The Bench Is Prepared

When the test starts, the host calls `initialize`. Use it for what every step needs, such as opening a connection or switching the
supply to a known state. Then the observers begin to sample.

## 3. The Steps Run

Steps run one after the other, in the order you wrote them. Observers keep sampling the whole time, also during a long wait inside
a step.

**If a step fails, the rest is skipped.** Later steps usually rely on earlier ones. Heating a chamber makes no sense if its door
check failed.

## 4. The Results Are Judged

After the last step, sampling stops and the host calls each criterion. All of them run, even when an early one fails, because you want to know
everything that is wrong and not only the first thing.

Criteria judge stored data, not live instruments. So the judgment rests on the same numbers that end up in the report.

If a step failed or someone stopped the test, the criteria are left out. The data is incomplete, and a verdict on it would mislead.

## 5. The Bench Is Made Safe

`cleanup` runs last. It runs after a success, after a failure, after a stop, and even when `initialize` failed. Switch off outputs
and heaters here. In a normal step they'd stay on whenever an earlier step fails.

## 6. The Run Is Sealed

The host stores the last samples and seals the execution. It's read-only now. The report is built from the stored data.

## Pause, Stop and Crash

**Pause** stops the test's clock. A step that waits for ten minutes and is paused after four still has six to go, however long the
pause lasts. This works only if the test waits with Dokime's own sleep. The sleep of your language knows nothing about the pause.

**Stop** ends the current step, skips the rest and goes straight to cleanup.

**If the plugin crashes**, the host notices and ends the run as interrupted. `cleanup` can't run then, because the program that
contains it is gone. For anything that could cause harm, rely on the instrument's own protection as well.

## Related

- [How Results Are Decided](results.md): the status each of these endings gives.
- [Judge Results With Criteria](../guides/tests/criteria.md): fail a step on purpose, and clean up.
- [Test Behavior](../reference/test-behavior.md): the exact rules.

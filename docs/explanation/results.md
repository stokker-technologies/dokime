# How Results Are Decided

A result should mean one thing: someone looked at the evidence, and it was good enough. Dokime follows from there. It never calls a
run passed unless a criterion said so, and it keeps "the device failed" apart from "we don't know".

## The Status of a Run

| Status | What it tells you |
| --- | --- |
| **Passed** | Every criterion passed |
| **Failed** | A criterion didn't pass, or a step failed |
| **Completed** | The test ran to its end but has no criteria, so there was nothing to judge |
| **Stopped** | Someone stopped it |
| **Interrupted** | Something went wrong around the test, such as a crashed plugin or a cleanup that failed |
| **Not Run** | The cycle was sealed before the run started |

## Why "Completed" Isn't "Passed"

A test without criteria measures, but it judges nothing. If it showed as passed, a test whose author forgot the criteria would look
like a good one. **Completed** says what is true: the test ran, and the verdict is yours.

## Why Interrupted Beats Passed

Suppose every criterion passed and then `cleanup` couldn't switch off the supply. The measurements are good, but the bench is not in
the state the test promised. Somebody should look at it before the next run. Dokime shows the run as **Interrupted**, with the
reason, and you still see that the criteria passed.

## The Status of a Criterion

| Status | What it tells you |
| --- | --- |
| **Passed** | It judged the data and was satisfied |
| **Failed** | It judged the data and wasn't |
| **Errored** | Its code failed, so it judged nothing |
| **Not Evaluated** | The run ended before its turn |

**Errored** usually means a problem in the test, not in the device. A typical cause is a criterion that asks for the lowest voltage
when no voltage was ever stored. The run doesn't pass, because nobody knows whether it should.

## What Happens When

| What happened | Remaining steps | Criteria | Cleanup | Run |
| --- | --- | --- | --- | --- |
| Every criterion passed | | Passed | Runs | **Passed** |
| A criterion failed | | All judged | Runs | **Failed** |
| A criterion had an error | | Errored, and the ones after it are not evaluated | Runs | **Failed** |
| A step failed | Skipped | Not evaluated | Runs | **Failed** |
| `initialize` failed | Skipped | Not evaluated | Runs | **Failed** |
| Someone stopped the run | Skipped | Not evaluated | Runs | **Stopped** |
| `cleanup` failed | | Keep their verdicts | Failed | **Interrupted** |
| The plugin crashed | Skipped | Not evaluated | Can't run | **Interrupted** |

## Missing Samples

A failed read doesn't fail the test. The stream gets a gap, the run gets a note, and sampling goes on. One lost reading in an hour
rarely matters, and you can see where it is.

If a gap does make the result worthless, make the observer
[strict](../guides/tests/measurements.md#when-a-read-fails). The first failed read then ends the run.

## Related

- [Judge Results With Criteria](../guides/tests/criteria.md)
- [Life of a Test](life-of-a-test.md)
- [Evidence](evidence.md)

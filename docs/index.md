---
title: Dokime
description: Write a hardware test in code, watch it live and hand over the evidence as one HTML file.
---

Dokime runs hardware tests. You write a test in Python, Rust, C# or C++, an operator watches it live, and the finished
run becomes a report anyone can open.

![A cycle of three thermal soaks running live: two passed, the third crossing its temperature limit](screenshots/hero-light.png)

## Start Here

- **New to Dokime?** [Install it](getting-started/installation.md), then run your first plugin in the
  [Quickstart](getting-started/quickstart.md).
- **Writing a test?** Follow [Write Your First Test](tutorials/first-test.md), from an empty project to a finished report.
- **Running tests others wrote?** Go to [Run a Test](guides/app/run-tests.md).
- **Looking something up?** See the [command line](reference/cli.md), the [Python API](reference/python-authoring.md) or the
  [plot kinds](reference/plots.md).

## What It Does

| | |
| --- | --- |
| **Measure** | Sample instruments on a schedule, or write whole waveforms at once. [Streams and Records](guides/tests/measurements.md) |
| **Judge** | Compare each value with its limits and keep both in the evidence. [Criteria](guides/tests/criteria.md) |
| **Ask** | Pause for an operator's answer or a filled-in form. [Prompts](guides/tests/prompts.md) |
| **Plot** | Eleven plot kinds, live during the run and unchanged in the report. [Plots](guides/tests/plots.md) |
| **Prove** | One HTML report, and a ZIP of SQLite, Arrow and your own files. [Reports and Evidence](guides/app/reports-and-evidence.md) |
| **Automate** | Run the same test from a script or a CI job. [Automate a Test](tutorials/automate.md) |
| **Share** | Leave the host at the bench and work from any PC. [Remote Access](guides/hosts/remote-access.md) |

Dokime is open source under Apache-2.0. It is pre-1.0, so a release can change APIs and the storage format; see
[Back Up and Upgrade](guides/hosts/backup-and-upgrade.md).

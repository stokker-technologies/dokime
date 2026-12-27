---
title: Roadmap
description: What is being worked on and what is decided next.
---

What we are working on and what is decided next. There are no dates: a feature ships when it is finished and tested. The
[changelog](https://github.com/stokker-technologies/dokime/releases) lists what each release holds.

## In Progress

- **Faster plots over long runs.** Changing a plot from the last minute to a whole day should feel immediate.

## Planned

- **Signed Windows installers.** Windows will show who published Dokime when you install it, and administrators can allow it by
  publisher.
- **Files over SSH.** A [capture](guides/tests/files-and-logs.md) reads files on the plugin's PC, on the host or on an FTP
  server today. SSH is written, but not yet part of the released builds.

## Recently Finished

In [0.1.28](https://github.com/stokker-technologies/dokime/releases/tag/v0.1.28):

- One way to write tests in all four languages, with typed fields for streams, records, parameters and prompts.
- Criteria that show each value beside its limits.
- [Assistants](guides/app/assistants.md) that plan, run and read tests.
- Plots that share one cursor.

## Until 1.0

Dokime is pre-1.0, and a release can change the APIs and the storage format. The release notes say so when it happens, and
[Back Up and Upgrade](guides/hosts/backup-and-upgrade.md) shows how to keep your results.

## Have a Say

Missing something? Open an [issue](https://github.com/stokker-technologies/dokime/issues) and describe the test you want to run.

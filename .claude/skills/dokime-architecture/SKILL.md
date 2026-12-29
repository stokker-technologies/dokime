---
name: dokime-architecture
description: Define Dokime domain, runtime, shell and packaging ownership and lifecycle boundaries.
---

# Dokime Architecture

Read [Architecture](../../../docs/explanation/architecture.md) as the maintained source of
architectural invariants, their reasons, status and guarding proof. Quote the
invariant a proposal touches and update that document in the same delivery.
Establish a mechanism's purpose from its handler, tests and design, or the owner,
before removing, merging or replacing it.

Verify current behavior in the cited source and tests. The execution host is the current implementation; removed source does not
establish proof in this tree. The native desktop is outside workspace membership
until its separate host switch merges.
Keep implementation and authoring instructions in their owning SDK guides and
project skills rather than restating invariants here.

## Machine Resources

Riccardo's standing rule for every Dokime process: use the whole machine.

- Split CPU work across all cores: per plot, per stream, per chunk or per file,
  on blocking workers or a thread pool, never serially on one task.
- Use the GPU where it fits, such as plot rendering in the desktop and bulk
  numeric transforms.
- Never let a single writer, lock or connection serialize work that could run
  in parallel. Reads never wait on the writer, and background work never
  starves interactive reads.
- Report production, sealing, finalization and exports must take the same short
  time for a short run and a multi-day run. Keep their inputs maintained while
  data arrives, and do the remaining work in parallel.

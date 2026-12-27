# Dokime Protocol Contracts

The Protocol Buffers contracts that Dokime hosts, plugins and clients exchange.
Get them with `dokime proto export --out proto`, or as `dokime-proto-<version>.zip`
from a [release](https://github.com/stokker-technologies/dokime/releases).
[Protocol Contracts](https://github.com/stokker-technologies/dokime/blob/dev/proto/export.md)
shows how to compile them with protoc or Buf.

The rest of this page is for changing them.

## Layout

| Folder | Holds |
| --- | --- |
| `dokime/model/v1` | Values that hosts, plugins and clients exchange |
| `dokime/host/v1` | Operations a host serves |
| `dokime/plugin/v1` | Operations a host calls on a plugin |

One file owns each resource: its service, its requests and responses, and its values.
Nested resources use subfolders. Every file has the same sections in the same order:
Imports, Options, Services, Requests and Responses, Resources and Enums.

The contracts import `harmos/`, which is not checked in: generation takes it from the
Harmos release pinned in `Cargo.lock` and stages both under `target/protocol`.

## Rules

- Every host operation states who may call it, with `harmos.model.v1.callers` as
  `CLIENTS`, `PLUGINS` or `ALL`. Operations in `plugin/v1` omit it, because only the host calls them.
- Dokime declares its own service for each Harmos operation that clients use, with the
  library's unchanged request and response messages.
- Everything stays at `v1` while Dokime is pre-1.0. A host refuses storage of another
  format and never resets it by itself.

## Regenerate

```sh
mise run generate             # the protocol crate and the four SDKs
mise run generate -- --check  # fail when a checked-in file is out of date
mise run check -- --repository
```

The last command checks format and lint of the contracts with Buf.

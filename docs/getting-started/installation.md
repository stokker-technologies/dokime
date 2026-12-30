# Installation

To run tests you need the desktop app. To write them you also need an SDK, which a new project brings along.

## Desktop App

Download the file for your system from the table at the top of the
[latest release](https://github.com/stokker-technologies/dokime/releases/latest):

| System | File |
| --- | --- |
| Windows x64 | `dokime-<version>-x86_64-pc-windows-msvc-setup.exe` |
| Debian, Ubuntu x64 | `dokime-<version>-x86_64-unknown-linux-gnu.deb` |
| Fedora, RHEL x64 | `dokime-<version>-x86_64-unknown-linux-gnu.rpm` |

The Windows installer needs no administrator rights. The app brings everything it takes to run tests, including the `dokime`
command. There are no builds for Windows or Linux on ARM.

### Mac Preview

Macs with Apple Silicon have a preview, which changes with every nightly build and is not signed yet. Download
`dokime-<version>-aarch64-apple-darwin.dmg` from the
[nightly build](https://github.com/stokker-technologies/dokime/releases/tag/nightly), open it and drag Dokime to
**Applications**. On the first start macOS says "Not Opened":

1. Choose **Done**, not **Move to Trash**.
2. Open **System Settings > Privacy & Security** and choose **Open Anyway**.

### Check the Download

`SHA256SUMS` in the same release holds the checksum of every file. Releases since v0.1.29 also hold its signature,
`SHA256SUMS.minisig`. To check a download on Linux, save both files beside it and run
[minisign](https://jedisct1.github.io/minisign/):

```sh
minisign -Vm SHA256SUMS -P RWRe8Q6mgoOQfRrmgCHjIKyCuz7rWG8PdnPiffl/XED88VzbGDWEo1f0 \
  && sha256sum --check --ignore-missing SHA256SUMS
```

The first command checks that the checksums come from Stokker Technologies, the second that your download matches them.

## Command Only

A build server or a bench PC without a screen needs only the `dokime` command. Install it with
[mise](https://mise.jdx.dev):

```sh
mise use -g "github:stokker-technologies/dokime[matching=dokime-cli]"
```

Without mise, unpack `dokime-cli-<version>` from the release and put `dokime` on your `PATH`. Check it:

```sh
dokime --version
```

`dokime completions <shell>` prints completions for your shell.

## SDK

You can skip this for now. `dokime plugin new` creates a project with the SDK already in it, as the [Quickstart](quickstart.md)
shows. To add it to a project you already have:

| Language | Command | Requires |
| --- | --- | --- |
| [Python](../guides/sdks/python.md) | `uv add "dokime-sdk[polars]"` | Python 3.13 |
| [Rust](../guides/sdks/rust.md) | `cargo add dokime` | |
| [C#](../guides/sdks/csharp.md) | `dotnet add package Dokime` | .NET 10 |
| [C++](../guides/sdks/cpp.md) | See [Toolchain](../guides/sdks/cpp.md#toolchain) | C++20 |

The Python package is `dokime-sdk`. The `dokime` package on PyPI is an unrelated project.

## Next

Run your first test in the [Quickstart](quickstart.md).

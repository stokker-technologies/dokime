# Deploy in an Organization

This guide is for administrators who install Dokime on many PCs. You can fix settings for everyone and build an installer that
already contains your plugins.

## Set Policies

A policy fixes a setting for every user of a PC. A policy that is not set leaves the choice to the user.

| Policy | Linux key | Values |
| --- | --- | --- |
| Update checks | `update_mode` | `disabled`, `manual`, `automatic_check` |
| Update source | `update_manifest` | HTTPS address of your own update manifest |
| Allow remote access | `remote_access` | `false` keeps the listener off and refuses new access files |
| Allow plugin changes | `plugin_install` | `false` refuses installing, updating and removing plugins |
| Allow usage statistics | `usage_statistics` | `false` keeps [usage statistics](../../reference/usage-statistics.md) off and never asks; no value turns them on |

**Windows.** Use Group Policy or Intune with `Dokime.admx`, in the `policy` folder of the Windows `dokime-distribution` archive of
each [release](https://github.com/stokker-technologies/dokime/releases). The values live under
`SOFTWARE\Policies\Stokker\Dokime` as `UpdateMode`, `UpdateManifest`, `RemoteAccess`, `PluginInstall` and `UsageStatistics`. The
machine's policy wins over the user's.

**Linux.** Write `/etc/dokime/policy.toml`:

```toml
update_mode = "manual"
remote_access = false
plugin_install = false
usage_statistics = false
```

If a policy cannot be read, Dokime applies the strictest one: no updates, no remote access, no plugin
changes and no usage statistics.

## Build Your Own Installer

`dokime installer package` builds an installer that already contains your plugins:

```toml title="installer.toml"
[installer]
version = "1.0.0"
identifier = "com.example.dokime"
formats = ["nsis"]

[dokime]
version = "0.1.28"
target = "x86_64-pc-windows-msvc"

[[plugin]]
path = "plugins/chamber.dokime"
```

```sh
dokime installer package --manifest installer.toml --output dist
```

The command downloads that release, adds the plugins and writes the installer to `dist`. `exclude_plugins` leaves out bundled
plugins. `--artifacts` uses a downloaded distribution on a PC without internet access.

The terminal shows the running step and how much has been downloaded. When the connection drops, or receives nothing for 30
seconds, the download retries and continues where it stopped. If it gives up, or you stop it, run the command again: the
release download continues from there.

## Check What You Install

Every release holds `SHA256SUMS` ([signed](../../getting-started/installation.md#desktop-app) since v0.1.29) and notes on each
change that open with the vulnerabilities it fixes. For a review, download its Compliance archive: licenses, a component list
per download, the vulnerability audit with its accepted exceptions, and a test summary.
Report a vulnerability as described in the [security policy](../../../.github/SECURITY.md).

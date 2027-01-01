# Package and Install a Plugin

While you develop, `dokime plugin dev` runs your plugin from its folder. To use it on a bench, pack it into one file and install that
file on the bench's host.

## Make the File

Raise the version, check the project, then pack it. Write the file outside the project, so that it doesn't end up in the next one:

```sh
dokime plugin check .
dokime plugin bundle . --out ../my-project.dokime
```

The `.dokime` file holds the files of your project, not a finished program. To see what is inside:

```sh
dokime plugin inspect --bundle ../my-project.dokime
```

## Install It

In the app, open **Settings > Plugins > Install or Update** and choose the file.

![The Plugins page in Settings](../../screenshots/plugins-light.png)

You can do the same from a terminal, for a bench you reach over the network:

```sh
dokime --remote bench.pair plugin install my-project.dokime
```

The host builds the plugin and starts it, with the commands in [`dokime.toml`](../../reference/manifest.md). It does this on its own
PC, so that PC needs the tools those commands use, such as `uv` for Python.

:::caution
A plugin is a program that runs with your rights. Install only files from people you trust.
:::

## Update It

Pack the new version and install it over the old one. The settings and secrets on that bench stay as they are, and so do all earlier
results.

## Run It Without Installing

A plugin can also run on another PC than the host. That helps when an instrument is plugged into a PC that can't be the host. Start the
plugin there and tell it which host to join:

```sh
DOKIME_REMOTE=bench.pair uv run python -m my_project.plugin
```

It appears in the app for as long as it runs.

:::caution
Do this only in a network you trust. The host's calls to a plugin on another PC, and the samples it sends back, are not encrypted yet.
:::

## Related

- [Reach a Bench From Another PC](../hosts/remote-access.md): create the `.pair` file.
- [Manifest](../../reference/manifest.md): every field of `dokime.toml`.
- [Deploy in an Organization](../hosts/organizations.md): give a whole team the same plugins.

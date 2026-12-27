# Package and Install

Bundle a plugin into one `.dokime` file and install it on any bench.

## Bundle

```sh
dokime plugin check .
dokime plugin bundle . --out ../my-project.dokime
```

Write the bundle outside the project folder. `dokime plugin inspect --bundle ../my-project.dokime` shows what it holds.

## Install

In the app: **Settings > Plugins > Install or Update**, then choose the file.

![The Plugins page in Settings](../../screenshots/plugins-light.png)

From a terminal:

```sh
dokime --remote bench.pair plugin install my-project.dokime
```

The host builds and starts the plugin with the commands in [`dokime.toml`](../../reference/manifest.md), so the bench PC needs
the tools they name, such as `uv` for Python.

## Update

Raise the version, bundle again and install over the old one. Settings and secrets stay.

## Run It Somewhere Else

A plugin does not have to run on the host's PC. Start it where the instrument is and let it register itself:

```sh
DOKIME_REMOTE=bench.pair uv run python -m my_project.plugin
```

It appears in the app as long as it runs.

:::caution
A plugin is a program with your user's rights. Install only bundles you trust.
:::

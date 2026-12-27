# Troubleshooting

## A Test Is Missing From the Library

Its plugin is not running. **Settings > Plugins** shows the state and the reason, and the console (Ctrl+`) shows what the plugin
printed. In the project, this finds most mistakes without a host:

```sh
dokime plugin check .
```

## The Plugin Stops When It Starts

The message ends with the last lines the plugin printed. Two common ones:

- **"Already Uses …; State Another identifier"**: two streams, records or suites have the same name. Rename one class or give
  it an `identifier`.
- **A command was not found**: the PC lacks a tool the plugin starts with, such as `uv`. Install it for the user that runs
  Dokime.

## Sampling Has Gaps

Something blocks the plugin. A blocking driver call in one handler holds up all the others, so
[run it in a thread](plugins/connect-devices.md#use-a-blocking-driver). When a single read fails, the run gets a note with the
reason.

## Several Cases Disturb Each Other

Cases started together run at the same time. If they share an instrument, turn off **Continue Automatically** on the cycle and
start them one by one, or [run them from a script](../tutorials/automate.md).

## The Result Stays Pending

The test has no criteria. Add [one](tests/criteria.md).

## A Client Cannot Connect

- The access file is older than the listener's address or certificate. Create a new one.
- A firewall blocks the port. On Windows, **Settings > Sharing** checks this and can allow it.
- `DOKIME_REMOTE` points somewhere else. The `dokime` command takes only an access file there. For an address, use
  `--endpoint http://127.0.0.1:7000`.

## Dokime Does Not Open Its Data

The data comes from another version. See [Back Up and Upgrade](hosts/backup-and-upgrade.md#when-the-format-changed).

## Report a Problem

**Settings > Diagnostics > Download Bundle** saves the logs of the host and its plugins. Look through it before you share it,
then open an [issue](https://github.com/stokker-technologies/dokime/issues). Report a security problem
[privately](../../.github/SECURITY.md).

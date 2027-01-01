# Configuration

Where settings live, for the app, the host and your scripts.

## Environment Variables

| Variable | |
| --- | --- |
| `DOKIME_REMOTE` | The host to use. An access file or an address such as `http://127.0.0.1:7000`. The SDKs also read it from a `.env` file |
| `DOKIME_CREDENTIAL_NAMESPACE` | Where secrets are kept, to separate two hosts on one PC |
| `DOKIME_APPLICATION_ROOT` | The app's data folder |
| `DOKIME_PLUGIN_ROOT` | The folder of installed plugins |
| `DOKIME_USAGE_SERVER` | The server for [usage statistics](usage-statistics.md), if you share them |
| `RUST_LOG` | How much is logged, such as `info` or `debug` |

## Folders

| | Windows | Linux |
| --- | --- | --- |
| Data | `%LOCALAPPDATA%\com.stokker.dokime` | `~/.local/share/com.stokker.dokime` |
| Logs | `%LOCALAPPDATA%\com.stokker.dokime\logs` | `~/.local/state/com.stokker.dokime/logs` |

A host stores in the `data` folder inside the app's, or in the one `dokime server --storage` names. It holds:

| | |
| --- | --- |
| `evidence/` | Runs, records and samples |
| `plugins/` | Installed plugins |
| `settings.toml` | The settings made in the app |
| `backend-id` | The host's identity, which access files refer to |

Secrets are kept in the credential store of the operating system, never in this folder.
[Back Up and Upgrade](../guides/hosts/backup-and-upgrade.md) says what to copy.

## Host Configuration

`dokime server --config host.toml` reads the file below. Options on the command line win. Each key is optional, and an unknown
one is refused.

```toml title="host.toml"
endpoint = "127.0.0.1:7000"
storage = "/var/lib/dokime"
```

| Key | Default | |
| --- | --- | --- |
| `endpoint` | | Address to listen on |
| `storage` | | Folder to store in |
| `credential_namespace` | | Where secrets are kept |
| `plugin_load_s` | 300 | Time a plugin may take to start |
| `connect_timeout_s` | 30 | Time to connect to a plugin |
| `read_timeout_s`, `mutation_timeout_s` | 30 | Time one request may take |
| `watch_timeout_s` | 3600 | Longest a client follows without renewing |
| `reconnect_delay_ms` | 25 | Pause before connecting to a plugin again |
| `max_cases` | 1000 | Cases one selection may create |
| `page_items` | 1000 | Rows per page of a reply |

These tune how samples and captured files are held and written. The defaults suit most benches:

| Key | Default | |
| --- | --- | --- |
| `telemetry_rows` | 65536 | Rows per stored block of samples |
| `telemetry_interval_ms` | 5000 | Longest a block stays open |
| `telemetry_pending_bytes` | 64 MiB | Samples waiting to be written |
| `telemetry_query_bytes` | 64 MiB | Samples one read may load |
| `storage_flush_interval_ms` | 500 | Longest before a write reaches the disk |
| `storage_flush_bytes` | 1 MiB | Amount that is written earlier |
| `interval_window_ms` | 100 | Samples asked of an observer at once |
| `interval_lag_windows` | 10 | How far sampling may fall behind before it leaves a gap |
| `message_bytes` | 4 MiB | Largest message |
| `retained_bytes` | 64 MiB | Largest input file and reply of a command |
| `stream_buffer` | 8 | Messages waiting per client |
| `capture_files` | 64 | Files one capture may follow |
| `capture_read_bytes` | 4 MiB | Read from one file at a time |
| `captures` | 256 | Captures at the same time |

Sizes are written as a number of bytes.

## Organization Policies

An administrator can fix some settings for every user. See
[Deploy in an Organization](../guides/hosts/organizations.md#set-policies).

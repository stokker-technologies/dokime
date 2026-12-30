# Back Up and Upgrade

Dokime is young, and a new version can change how it stores data. It then doesn't open the data of the old version. Save what you
want to keep before you upgrade.

## Before an Upgrade

1. Read the [release notes](https://github.com/stokker-technologies/dokime/releases). They say when the storage format
   changes.
2. [Export](../app/reports-and-evidence.md) the evidence of cycles you want to keep. Reports open for good, in any browser.

## Upgrade

- **App**: turn on **Update Automatically** under **Settings > Updates**, or click **Check Now**. On Windows the app then installs
  the new version when you restart or quit it; on Linux it opens the download page. You can also install a newer version over
  the old one. v0.1.28 and older can't install an update by themselves.
- **Command**: `mise upgrade`, or replace the file.
- **SDKs**: raise the version in your project, then run `dokime plugin check .`.

Keep the app, the command and the SDKs on the same version.

## When the Format Changed

The app says that it cannot open the old data and offers **Back Up and Reset**. It saves the old folder as a ZIP next to it and
starts empty. The same button is under **Settings > Storage**.

## Back Up by Hand

Close Dokime, then copy the `data` folder:

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\com.stokker.dokime\data` |
| Linux | `~/.local/share/com.stokker.dokime/data` |

A host started with `dokime server --storage` keeps everything in the folder you named. To check one, stop its host and run:

```sh
dokime doctor storage --storage ./data
```

Secrets are not in the folder. They stay in the system's credential store.

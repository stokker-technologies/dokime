# Plugin Manifest

`dokime.toml` in the root of a plugin project says what the plugin is called and how to start it.

```toml title="dokime.toml"
#:schema https://github.com/stokker-technologies/dokime/releases/latest/download/dokime.schema.json
[plugin]
label = "Thermal Bench"
dynamic = ["version", "description"]
tags = ["thermal"]

[compatibility]
dokime = ">=0.1.28"

[scripts]
build = ["uv", "sync"]
launch = ["uv", "run", "python", "-m", "thermal.plugin"]
```

The first line gives completion and checks in editors that read TOML schemas. `dokime plugin schema` prints the same schema,
and `dokime plugin check` checks a project against it.

## `[plugin]`

| Key | |
| --- | --- |
| `label` | Name shown to operators |
| `version` | Version such as `1.2.0` |
| `description` | One line shown in the app |
| `authors` | A list of `{ name, email }`; the email is optional |
| `publisher` | Who publishes it |
| `license` | [SPDX](https://spdx.org/licenses/) expression, such as `Apache-2.0` |
| `repository` | Address of the source |
| `tags` | A list of words |
| `icon` | An SVG or PNG file |
| `readme` | A Markdown file |
| `dynamic` | Keys to read from the project file instead: `pyproject.toml`, `Cargo.toml`, `.csproj` or `CMakeLists.txt` |

Paths are relative to the project.

## `[compatibility]`

| Key | |
| --- | --- |
| `dokime` | The Dokime versions this plugin works with, such as `>=0.1.28` |

## `[scripts]`

| Key | |
| --- | --- |
| `build` | Command that runs before the plugin starts or is bundled |
| `launch` | Command that starts the plugin, as a list |
| `executable` | The built program, instead of `launch` |

Set exactly one of `launch` and `executable`.

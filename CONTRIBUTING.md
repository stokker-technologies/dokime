# Contributing

Bugs and ideas go to [issues](https://github.com/stokker-technologies/dokime/issues).
Report vulnerabilities [privately](.github/SECURITY.md).

## Set Up

[mise](https://mise.jdx.dev) installs every tool at its pinned version.

```sh
git clone https://github.com/stokker-technologies/dokime.git && cd dokime
mise trust && mise install
mise run prepare
```

## Work

| Command | |
| --- | --- |
| `mise run build` | Build the desktop app, host and command |
| `mise run test` | Run the tests |
| `mise run check` | Lint and check every language and the repository |
| `mise run format` | Format every language |
| `mise run generate` | Rebuild the SDK bindings after a change in `proto/` |

`mise tasks` lists the rest.

## Send a Change

1. Branch from `dev`, named after the change: `feat/storage-engine`, `fix/plot-axis`.
2. Keep to one topic and cover it with a test that fails without the change.
3. Use made-up names in examples and tests (`example`, `lab`), never a real company, customer or person.
4. Run `mise run format`, then the tests of what you touched. CI runs everything on Linux and Windows.
5. Open a pull request into `dev`, titled as a [Conventional Commit](https://www.conventionalcommits.org).
   Pull requests are squashed, so the title lands in the release notes.

Dokime is pre-1.0. A breaking change is welcome when it leaves less code or a clearer API.
[AGENTS.md](AGENTS.md) holds the API style.

Contributions are licensed under [Apache-2.0](LICENSE).

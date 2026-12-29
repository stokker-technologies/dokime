# Contributing

Bugs and ideas go to [issues](https://github.com/stokker-technologies/dokime/issues). Report a vulnerability
[privately](../../.github/SECURITY.md).

[CONTRIBUTING.md](../../CONTRIBUTING.md) explains how to set up the project, run its tasks and send a change. Read
[Architecture](../explanation/architecture.md) before you change how the parts work together.

## Change These Pages

Pages are Markdown files in `docs/`, and `sites/docs/astro.config.ts` orders them. To see them while you write:

```sh
mise run prepare -- --docs-only
mise run docs:serve
```

`mise run docs:build` builds the site and refuses links that lead nowhere.

- Decide first what the page is for. A **tutorial** teaches by doing. A **guide** solves one task. The **reference** lists facts. An
  **explanation** answers why. If a page does two of these, split it.
- Say what the reader can do, show it, and stop.
- Show code in every language it applies to. Put the blocks directly after each other, in the order Rust, Python, C#, C++, and the site
  turns them into tabs.
- Run every example before you add it.
- Link other pages by file, as in `../guides/tests/plots.md`. The build turns that into the right address.
- Fence a diagram with `d2`. An image named `name-light.png` changes to `name-dark.png` in the dark theme.

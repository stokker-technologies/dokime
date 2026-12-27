# Quickstart

Create a plugin, run its test and open the report. It takes a few minutes and needs no hardware.

## Before You Start

- The [desktop app](installation.md), which includes the `dokime` command.
- [mise](https://mise.jdx.dev), which installs the tools the project uses.

## 1. Create a Project

```sh
dokime plugin new my-project --lang python
cd my-project
mise trust
mise install
```

The project holds a small test that samples a temperature and asks the operator one question. `--lang` also takes `rust`,
`csharp` and `cpp`.

## 2. Start It

```sh
dokime plugin dev .
```

This builds the plugin, starts a temporary host and opens the desktop app on it. The host lives in its own folder and is
deleted when you stop it, so nothing you try here touches your real data.

## 3. Run the Test

1. Open **Library** and pick **Confirmation**.
2. In **Add to Cycle**, click **New Cycle**, then **Create and Add**.
3. Open the new execution under **Cycles** and click **Start**.
4. Answer **Continue?** with **Yes**.

The step finishes, the criterion passes and the execution is sealed: from now on nobody can change it.

## 4. Get the Report

Open the cycle, click **Seal Cycle**, then **Download Report**. The report is one HTML file that opens in any browser, on
any PC.

## Next

- [How Dokime Works](how-dokime-works.md) explains the words used above.
- [Write Your First Test](../tutorials/first-test.md) builds a real one.

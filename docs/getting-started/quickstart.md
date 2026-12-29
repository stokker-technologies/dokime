# Quickstart

Run a small test and open its report. It takes a few minutes and needs no hardware.

You need the [desktop app](installation.md), which brings the `dokime` command, and [mise](https://mise.jdx.dev), which installs
the tools the project uses.

## 1. Create a Project

```sh
dokime plugin new my-project --lang python
cd my-project
mise trust
mise install
```

You now have a project with one small test in it. The test samples a temperature and asks the operator a question. If you prefer
another language, use `rust`, `csharp` or `cpp` instead of `python`.

## 2. Open It

```sh
dokime plugin dev .
```

This builds the project and opens it in the desktop app. It keeps its data in a temporary folder that is deleted when you stop it, so
you can try anything.

## 3. Run the Test

1. Open **Library** and pick **Confirmation**.
2. In **Add to Cycle**, click **New Cycle**, then **Create and Add**. A cycle is a folder for runs that belong together.
3. Open the new run under **Cycles** and click **Start**.
4. The test asks **Continue?**. Answer **Yes**.

The test passes. From this moment the run is locked, and nobody can change its result.

## 4. Open the Report

1. Go back to the cycle and click **Seal Cycle**. This closes it, so its report is final.
2. Click **Download Report**.

You get one HTML file. It opens in any browser, also on a PC without Dokime, and its plots stay interactive.

## Next

- [Write Your First Test](../tutorials/first-test.md): build a real test step by step.
- [How Dokime Works](../explanation/how-dokime-works.md): the ideas behind what you just did.

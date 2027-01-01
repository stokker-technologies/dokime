// Dokime — SPDX-License-Identifier: Apache-2.0
// The Guides and References of One Version, Served Under the Product's Public Path.

import { fileURLToPath } from "node:url";
import { unified } from "@astrojs/markdown-remark";
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import { remarkDiagrams } from "./src/diagrams";
import { remarkGuides } from "./src/guides";
import { remarkTabs, tabsScript } from "./src/tabs";

// The Docs Task Selects the Path, Entry and Source Revision; Direct Runs Preview the Development Entry.
const root = fileURLToPath(new URL("../..", import.meta.url));
const entry = process.env.DOCS_ENTRY ?? "dev";
const base = process.env.DOCS_BASE ?? "/products/dokime/docs/";
const source = process.env.DOCS_SOURCE ?? "https://github.com/stokker-technologies/dokime/blob/dev/";

export default defineConfig({
  // The Sitemap and Canonical Links Need the Public Address.
  site: "https://stokkertechnologies.ch",
  base,
  // Product Pages Link to the First; the Others Are Pages That Moved.
  redirects: {
    "/getting-started": `${base}getting-started/installation/`,
    "/getting-started/how-dokime-works": `${base}explanation/how-dokime-works/`,
    "/project/architecture": `${base}explanation/architecture/`,
    "/project/contributing": `${base}guides/contributing/`,
  },
  outDir: `../../target/docs/${entry}`,
  markdown: {
    processor: unified({ remarkPlugins: [remarkGuides({ root, base, source }), remarkDiagrams(), remarkTabs()] }),
  },
  integrations: [
    starlight({
      title: "Dokime",
      logo: {
        light: "../../branding/simplified-free-light-plain.svg",
        dark: "../../branding/simplified-free-dark-plain.svg",
        replacesTitle: false,
      },
      customCss: ["./src/theme.css", "./src/dokime.css", "./src/tabs.css"],
      // Dokime's Prose and Tutorials Use Python, So a First Visit Starts There.
      head: [{ tag: "script", content: tabsScript("python") }],
      // Code Takes Its Colours From the Theme File.
      expressiveCode: {
        customizeTheme(theme) {
          theme.fg = "var(--foreground)";
          theme.colors["editor.foreground"] = "var(--foreground)";
          theme.settings = [
            { scope: ["comment", "punctuation.definition.comment"], settings: { foreground: "var(--muted-foreground)" } },
            { scope: ["keyword", "storage", "constant.language"], settings: { foreground: "var(--link)" } },
            { scope: ["string", "entity.name", "support", "constant.numeric"], settings: { foreground: "var(--foreground)" } },
          ];
          return theme;
        },
        styleOverrides: {
          borderRadius: "var(--brand-radius)",
          borderColor: "var(--border)",
          codeBackground: "var(--muted)",
          codeForeground: "var(--foreground)",
          codeSelectionBackground: "var(--input)",
          frames: {
            editorBackground: "var(--muted)",
            terminalBackground: "var(--muted)",
            editorActiveTabBackground: "var(--muted)",
            editorActiveTabForeground: "var(--foreground)",
            editorTabBarBackground: "var(--background)",
            terminalTitlebarBackground: "var(--background)",
            terminalTitlebarForeground: "var(--foreground)",
            inlineButtonForeground: "var(--foreground)",
            inlineButtonBorder: "var(--input)",
            frameBoxShadowCssValue: "none",
          },
        },
      },
      social: [{ icon: "github", label: "Source", href: "https://github.com/stokker-technologies/dokime" }],
      // Dokime and Harmos Share These Top Groups, Their Order and the Names of the Guides' Groups.
      // Tutorials Teach, Guides Solve One Task, Reference Lists Facts and Explanation Answers Why.
      sidebar: [
        { label: "Overview", items: ["index"] },
        { label: "Getting Started", items: ["getting-started/installation", "getting-started/quickstart"] },
        {
          label: "Tutorials",
          items: ["tutorials/first-test", "tutorials/instrument", "tutorials/automate", "tutorials/analyze-evidence"],
        },
        {
          label: "Guides",
          items: [
            {
              label: "Run Tests",
              collapsed: true,
              items: ["guides/app/run-tests", "guides/app/compare-runs", "guides/app/reports-and-evidence", "guides/app/assistants"],
            },
            {
              label: "Write Tests",
              collapsed: true,
              items: [
                "guides/tests/parameters",
                "guides/tests/measurements",
                "guides/tests/criteria",
                "guides/tests/prompts",
                "guides/tests/plots",
                "guides/tests/documents",
                "guides/tests/files-and-logs",
                "guides/tests/testing",
              ],
            },
            {
              label: "Build Plugins",
              collapsed: true,
              items: [
                "guides/plugins/project",
                "guides/plugins/connect-devices",
                "guides/plugins/settings-and-secrets",
                "guides/plugins/operations",
                "guides/plugins/package",
              ],
            },
            {
              label: "Automate",
              collapsed: true,
              items: ["guides/automation/scripts", "guides/automation/terminal", "guides/automation/ci"],
            },
            {
              label: "Run a Host",
              collapsed: true,
              items: ["guides/hosts/remote-access", "guides/hosts/fabric", "guides/hosts/organizations", "guides/hosts/backup-and-upgrade"],
            },
            {
              label: "SDKs",
              collapsed: true,
              items: ["guides/sdks/rust", "guides/sdks/python", "guides/sdks/csharp", "guides/sdks/cpp"],
            },
            "guides/troubleshooting",
            "guides/contributing",
          ],
        },
        {
          label: "Reference",
          collapsed: true,
          items: [
            "reference/cli",
            "reference/test-behavior",
            "reference/plots",
            {
              label: "SDKs",
              items: [
                "reference/rust",
                { label: "Rust on docs.rs", link: "https://docs.rs/dokime", attrs: { target: "_blank" } },
                "reference/python-authoring",
                "reference/python-client",
                "reference/csharp",
                "reference/cpp",
              ],
            },
            "reference/manifest",
            "reference/configuration",
            "reference/usage-statistics",
            "reference/evidence-archive",
            "reference/assistant-tools",
            "reference/shortcuts",
            "reference/glossary",
            { label: "Benchmarks", link: "/benchmarks/" },
          ],
        },
        {
          label: "Explanation",
          collapsed: true,
          items: [
            "explanation/how-dokime-works",
            "explanation/life-of-a-test",
            "explanation/results",
            "explanation/evidence",
            "explanation/names",
            "explanation/architecture",
          ],
        },
        { label: "Roadmap", items: ["roadmap"] },
        { label: "Changelog", items: [{ label: "Releases", link: "https://github.com/stokker-technologies/dokime/releases" }] },
      ],
    }),
  ],
});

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
  // Product Pages Link Here.
  redirects: { "/getting-started": `${base}getting-started/installation/` },
  outDir: `../../target/docs/${entry}`,
  markdown: {
    processor: unified({ remarkPlugins: [remarkGuides({ root, base, source }), remarkDiagrams(), remarkTabs()] }),
  },
  integrations: [
    starlight({
      title: "Dokime",
      logo: {
        light: "../../assets/organization/logos/transparent-on-light.svg",
        dark: "../../assets/organization/logos/transparent-on-dark.svg",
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
      // Every Product Site Uses These Top Groups in This Order: Overview, Getting Started, Tutorials, Guides, Reference, Roadmap, Changelog.
      // A Group Without Content Is Left Out.
      sidebar: [
        { label: "Overview", items: ["index"] },
        {
          label: "Getting Started",
          items: ["getting-started/installation", "getting-started/quickstart", "getting-started/how-dokime-works"],
        },
        { label: "Tutorials", items: ["tutorials/first-test", "tutorials/automate", "tutorials/analyze-evidence"] },
        {
          label: "Guides",
          items: [
            {
              label: "Use the App",
              items: ["guides/app/run-tests", "guides/app/compare-runs", "guides/app/reports-and-evidence", "guides/app/assistants"],
            },
            {
              label: "Write Tests",
              items: [
                "guides/tests/parameters",
                "guides/tests/measurements",
                "guides/tests/criteria",
                "guides/tests/prompts",
                "guides/tests/plots",
                "guides/tests/documents",
                "guides/tests/files-and-logs",
              ],
            },
            {
              label: "Build Plugins",
              items: ["guides/plugins/project", "guides/plugins/operations", "guides/plugins/connect-devices", "guides/plugins/package"],
            },
            {
              label: "Run a Host",
              items: ["guides/hosts/remote-access", "guides/hosts/fabric", "guides/hosts/organizations", "guides/hosts/backup-and-upgrade"],
            },
            { label: "SDKs", items: ["guides/sdks/python", "guides/sdks/rust", "guides/sdks/csharp", "guides/sdks/cpp"] },
            "guides/troubleshooting",
          ],
        },
        {
          label: "Reference",
          collapsed: true,
          items: [
            "reference/cli",
            "reference/python-authoring",
            "reference/python-client",
            "reference/plots",
            "reference/manifest",
            "reference/configuration",
            "reference/evidence-archive",
            "reference/assistant-tools",
            "reference/shortcuts",
            "reference/glossary",
            { label: "Rust API", link: "https://docs.rs/dokime", attrs: { target: "_blank" } },
            { label: "Project", items: ["project/architecture", "project/contributing", { label: "Benchmarks", link: "/benchmarks/" }] },
          ],
        },
        { label: "Roadmap", items: ["roadmap"] },
        { label: "Changelog", items: [{ label: "Releases", link: "https://github.com/stokker-technologies/dokime/releases" }] },
      ],
    }),
  ],
});

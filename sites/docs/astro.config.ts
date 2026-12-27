// Dokime — SPDX-License-Identifier: Apache-2.0
// The Guides and References of One Version, Served Under the Product's Public Path.

import { fileURLToPath } from "node:url";
import { unified } from "@astrojs/markdown-remark";
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import { remarkDiagrams } from "./src/diagrams";
import { remarkGuides } from "./src/guides";

// The Docs Task Selects the Path, Entry and Source Revision; Direct Runs Preview the Development Entry.
const root = fileURLToPath(new URL("../..", import.meta.url));
const entry = process.env.DOCS_ENTRY ?? "dev";
const base = process.env.DOCS_BASE ?? "/products/dokime/docs/";
const source = process.env.DOCS_SOURCE ?? "https://github.com/stokker-technologies/dokime/blob/dev/";

export default defineConfig({
  base,
  outDir: `../../target/docs/${entry}`,
  markdown: {
    processor: unified({ remarkPlugins: [remarkGuides({ root, base, source }), remarkDiagrams()] }),
  },
  integrations: [
    starlight({
      title: "Dokime",
      logo: {
        light: "../../assets/organization/logos/transparent-on-light.svg",
        dark: "../../assets/organization/logos/transparent-on-dark.svg",
        replacesTitle: false,
      },
      customCss: ["./src/theme.css"],
      components: {
        ThemeProvider: "./src/components/ThemeProvider.astro",
      },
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
          label: "Reference",
          items: [
            { label: "Rust API", link: "https://docs.rs/dokime", attrs: { target: "_blank" } },
            { label: "Benchmarks", link: "/benchmarks/" },
          ],
        },
        { label: "Changelog", items: [{ label: "Releases", link: "https://github.com/stokker-technologies/dokime/releases" }] },
      ],
    }),
  ],
});

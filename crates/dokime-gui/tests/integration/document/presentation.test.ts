// @vitest-environment happy-dom
/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { render } from "@testing-library/svelte";
import { tick } from "svelte";
import { test } from "vitest";

// Local Imports
import type { DocumentViewCard, DocumentViewPayload } from "@/lib/types";
import DocumentLayoutFixture from "./DocumentLayoutFixture.svelte";
import { openDocumentSections } from "./open-sections";
import ExecutionSectionCard from "../../../src/features/cycle/ExecutionSectionCard.svelte";

/* === Re-Exports === */

/* === Constants === */

const layout = { col_span: { base: 12 }, row_span: 1, order: 0, density: "normal", rail: "main" } as const;
const cards: DocumentViewCard[] = ["Signal", "Position"].map((title) => ({
  card_id: title.toLowerCase(),
  kind: "plots",
  title,
  layout,
  region: "main",
  groups: [],
  plots: [],
  rows: [],
  show_report_outcome: false,
  config: {},
}));
const documentView: DocumentViewPayload = {
  document_id: "default",
  metadata: { identifier: "default", label: "Document" },
  title: "Document",
  desktop_sidebar_min_px: 0,
  desktop_sidebar_max_px: 0,
  cards,
  layout: {
    nodes: cards.map((card, index) => ({
      type: "section",
      node_id: `section-${index}`,
      metadata: { identifier: `section-${index}`, label: index ? "Motion" : "Host" },
      children: [{ type: "card", card_id: card.card_id, layout }],
    })),
  },
};

/* === Types === */

/* === Classes === */

/* === Public Functions === */

/* === Private Functions === */

/* === Entry Point === */

test("Document Sections Share One Heading Scale Across Every Chrome", async () => {
  const { container: host, rerender } = render(DocumentLayoutFixture, { document: documentView, headingsOnly: true });
  for (const sectionChrome of ["plain", "grouped"] as const) {
    await rerender({ document: documentView, headingsOnly: true, sectionChrome });
    // Plot Sections Start Closed; Open Each to Draw Its Plots.
    await openDocumentSections(host);
    const headings = host.querySelectorAll("[data-section-id] > header .document-section-title");
    assert.equal(headings.length, 2);
    assert.equal(headings[0].tagName, "H4");
    assert.equal(host.querySelectorAll(".plot-card strong").length, 2);
    assert.equal(host.querySelectorAll(".plot-card .document-section-title").length, 0);
  }
});

test("Execution Sections Use the Document Heading Scale", () => {
  const { container: host } = render(ExecutionSectionCard, { title: "Report" });
  assert.ok(host.querySelector("section[aria-labelledby] > header > h2.document-section-title"));
});

test("Plot Sections Start Closed and Open Without Drawing Closed Content", async () => {
  const text = { ...cards[0], card_id: "notes", kind: "table", title: "Notes" } as DocumentViewCard;
  const nodes = [
    {
      type: "section",
      node_id: "plots",
      metadata: { identifier: "plots", label: "Plots" },
      children: [{ type: "card", card_id: "signal", layout }],
    },
    {
      type: "section",
      node_id: "text",
      metadata: { identifier: "text", label: "Text" },
      children: [{ type: "card", card_id: "notes", layout }],
    },
    {
      type: "section",
      node_id: "closed",
      metadata: { identifier: "closed", label: "Closed" },
      collapsed: true,
      children: [{ type: "card", card_id: "position", layout }],
    },
  ] as const;
  const view = {
    ...documentView,
    cards: [...cards, text],
    layout: { nodes: nodes.map((node) => ({ ...node, children: [...node.children] })) },
  };
  const { container: host } = render(DocumentLayoutFixture, { document: view });
  const toggles = [...host.querySelectorAll<HTMLButtonElement>("[data-section-id] > header button[aria-expanded]")];
  assert.deepEqual(
    toggles.map((toggle) => toggle.getAttribute("aria-expanded")),
    ["false", "true", "false"],
  );
  assert.equal(host.querySelectorAll(".document-grid").length, 1);
  toggles[0].click();
  await tick();
  assert.equal(toggles[0].getAttribute("aria-expanded"), "true");
  assert.ok(host.querySelector('[data-section-id="plots"] .document-grid'));
  toggles[1].click();
  await tick();
  assert.equal(toggles[1].getAttribute("aria-expanded"), "false");
  assert.equal(host.querySelector('[data-section-id="text"] .document-grid'), null);
});

test("Layout Grids Arrange Their Cards in Relative Columns Without Card Chrome", async () => {
  const notes = ["Notes", "Limits", "Wide"].map(
    (title) => ({ ...cards[0], card_id: title.toLowerCase(), kind: "table", title }) as DocumentViewCard,
  );
  const span = (base: number) => ({ ...layout, col_span: { base } });
  const view: DocumentViewPayload = {
    ...documentView,
    cards: notes,
    layout: {
      nodes: [
        {
          type: "section",
          node_id: "results",
          metadata: { identifier: "results", label: "Results" },
          children: [
            {
              type: "grid",
              node_id: "layout-1",
              widths: [2, 1],
              layout,
              children: [
                { type: "card", card_id: "notes", layout: span(1) },
                { type: "card", card_id: "limits", layout: span(1) },
                { type: "card", card_id: "wide", layout: span(12) },
              ],
            },
          ],
        },
      ],
    },
  };
  const { container: host } = render(DocumentLayoutFixture, { document: view });
  await tick();
  const grid = host.querySelector<HTMLElement>("[data-layout-id='layout-1']");
  assert.ok(grid?.classList.contains("document-layout"));
  assert.ok(!grid?.classList.contains("border"));
  assert.match(grid?.getAttribute("style") ?? "", /--document-layout-columns: ?minmax\(0,2fr\) minmax\(0,1fr\)/);
  const placed = [...(grid?.querySelectorAll<HTMLElement>(":scope > .document-card") ?? [])];
  assert.deepEqual(
    placed.map((card) => card.querySelector("h5")?.textContent?.trim()),
    ["Notes", "Limits", "Wide"],
  );
  // A Card Never Spans More Columns Than Its Layout Has.
  assert.deepEqual(
    placed.map((card) => /--document-layout-span: ?(\d+)/.exec(card.getAttribute("style") ?? "")?.[1]),
    ["1", "1", "2"],
  );
});

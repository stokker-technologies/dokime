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

test("Document Sections Open and Close, Mounting Only Open Content", async () => {
  const sections = documentView.layout.nodes.map((node, index) => ({ ...node, collapsed: index === 1 }));
  const { container: host } = render(DocumentLayoutFixture, { document: { ...documentView, layout: { nodes: sections } } });
  const toggles = [...host.querySelectorAll<HTMLButtonElement>("[data-section-id] > header button[aria-expanded]")];
  assert.deepEqual(
    toggles.map((toggle) => toggle.getAttribute("aria-expanded")),
    ["true", "false"],
  );
  assert.equal(host.querySelectorAll(".document-grid").length, 1);
  toggles[1].click();
  await tick();
  assert.equal(toggles[1].getAttribute("aria-expanded"), "true");
  assert.equal(host.querySelectorAll(".document-grid").length, 2);
  toggles[0].click();
  await tick();
  assert.equal(toggles[0].getAttribute("aria-expanded"), "false");
  assert.equal(host.querySelector('[data-section-id="section-0"] .document-grid'), null);
});

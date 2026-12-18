// Dokime — SPDX-License-Identifier: Apache-2.0
import { isDocumentSurfaceCard } from "../../components/document/document-surface-policy";
import type { DocumentViewSection } from "../../lib/types";
import { elapsedColumnUnit } from "../../plots/axis";
import type { PlotWindow } from "./plot-window-state";

/** The First Section With Windowed Plots Owns Their Window Control. */
export function documentSectionWindow(sections: DocumentViewSection[], window: PlotWindow) {
  const sectionId = sections.find((section) => documentHasWindowedCards([section]))?.metadata.identifier;
  return sectionId ? { sectionId, elapsedUnit: documentWindowElapsedUnit(sections), window } : undefined;
}

/** A Shared Elapsed Unit Is Available Only When Every Windowed Time Axis Agrees. */
export function documentWindowElapsedUnit(sections: DocumentViewSection[]): string | null {
  const units = new Set<string | null>();
  for (const section of sections) {
    for (const card of section.cards) {
      if (!isDocumentSurfaceCard(card) || card.kind !== "plots") {
        continue;
      }
      for (const plot of card.plots) {
        if (plot.plot_type === "time_series") {
          units.add(plot.x_format ? null : elapsedColumnUnit(plot.x));
        }
      }
    }
  }
  return units.size === 1 ? ([...units][0] ?? null) : null;
}

export function documentHasWindowedCards(sections: DocumentViewSection[]): boolean {
  return sections.some((section) => section.cards.some((card) => isDocumentSurfaceCard(card) && card.kind === "plots"));
}

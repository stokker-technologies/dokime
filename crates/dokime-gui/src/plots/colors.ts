/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

import { scaleSequential } from "d3-scale";
import { interpolateCividis, interpolateInferno, interpolateViridis, interpolateYlOrRd } from "d3-scale-chromatic";
import type { DocumentColorScale } from "../lib/types";

/* === Types === */

export type ResolvedPlotThemeColors = {
  background: string;
  border: string;
  foreground: string;
  mutedForeground: string;
  palette: string[];
  references: string[];
};

/* === Constants === */

const PLOT_PALETTE_SIZE = 8;
const CSS_COLOR_FALLBACK = "currentColor";
const CSS_VARIABLE_PATTERN = /^var\(\s*(--[a-zA-Z0-9_-]+)\s*\)$/;
const PLOT_PALETTE_VARIABLES = Array.from({ length: PLOT_PALETTE_SIZE }, (_, index) => `--chart-${index + 1}`);
const PLOT_PALETTE_REFERENCES = PLOT_PALETTE_VARIABLES.map((name) => `var(${name})`);
const REFERENCE_PALETTE_SIZE = 4;
const REFERENCE_PALETTE_VARIABLES = Array.from({ length: REFERENCE_PALETTE_SIZE }, (_, index) => `--plot-reference-${index + 1}`);
// The document definition's default reference color (`default_reference_color` in
// the plot protocol); a reference carrying it has no author color.
const DEFAULT_REFERENCE_COLOR = "#60706a";

/* === Public Functions === */

/** One Finite Colour Domain for Every Cell in a Plot. */
/** The interpolator of each colour scale a trace can colour by. */
const SCALES: Record<DocumentColorScale, (value: number) => string> = {
  thermal: interpolateYlOrRd,
  viridis: interpolateViridis,
  cividis: interpolateCividis,
  inferno: interpolateInferno,
};

export function sequentialColorScale(values: Iterable<number | null | undefined>, scale: DocumentColorScale = "thermal") {
  let min = Number.POSITIVE_INFINITY;
  let max = Number.NEGATIVE_INFINITY;
  for (const value of values) {
    if (value == null || !Number.isFinite(value)) continue;
    min = Math.min(min, value);
    max = Math.max(max, value);
  }
  const present = Number.isFinite(min);
  if (!present) {
    min = 0;
    max = 1;
  }
  const domain: [number, number] = min === max ? [min - 1, max + 1] : [min, max];
  return { min, max, present, color: scaleSequential(SCALES[scale]).domain(domain) };
}

/** The plot palette entry of series `index`: every plot starts at the first entry. */
export function plotColor(index: number, palette?: readonly string[] | null): string {
  const colors = normalizePlotPalette(palette) ?? PLOT_PALETTE_REFERENCES;
  return colors[index % colors.length] ?? CSS_COLOR_FALLBACK;
}

/**
 * The color of a plot's reference (bands first, then lines): an author color is
 * kept, the definition default takes the reference palette at `index`.
 */
export function referenceColor(color: string | null | undefined, index: number): string {
  const value = color?.trim();
  if (value && value.toLowerCase() !== DEFAULT_REFERENCE_COLOR) {
    return value;
  }
  return `var(${REFERENCE_PALETTE_VARIABLES[index % REFERENCE_PALETTE_SIZE]})`;
}

/** The reference palette entry for marker kind `index`, resolved for canvas drawing. */
export function markerColor(references: readonly string[], index: number): string {
  return references[index % references.length] ?? CSS_COLOR_FALLBACK;
}

export function normalizePlotPalette(palette: readonly string[] | null | undefined): string[] | null {
  const colors = (palette ?? []).map((color) => color.trim()).filter((color) => color.length > 0);

  return colors.length ? colors : null;
}

/** Resolves the CSS custom properties needed by canvas-backed plots. */
export function resolvePlotThemeColors(element?: Element | null): ResolvedPlotThemeColors {
  const styles = computedStyles(element);
  const foreground = resolvedVariable(styles, "--foreground") ?? CSS_COLOR_FALLBACK;

  return {
    background: resolvedVariable(styles, "--background") ?? foreground,
    border: resolvedVariable(styles, "--border") ?? foreground,
    foreground,
    mutedForeground: resolvedVariable(styles, "--muted-foreground") ?? foreground,
    palette: normalizePlotPalette(
      PLOT_PALETTE_VARIABLES.map((name) => resolvedVariable(styles, name)).filter((color): color is string => color !== null),
    ) ?? [foreground],
    references: normalizePlotPalette(
      REFERENCE_PALETTE_VARIABLES.map((name) => resolvedVariable(styles, name)).filter((color): color is string => color !== null),
    ) ?? [foreground],
  };
}

/** Resolves a semantic `var(--token)` before passing a color to canvas. */
export function resolvePlotCssColor(color: string | null | undefined, element?: Element | null, fallback = CSS_COLOR_FALLBACK): string {
  const value = color?.trim();
  if (!value) {
    return fallback;
  }
  const variable = value.match(CSS_VARIABLE_PATTERN)?.[1];
  if (!variable) {
    return value;
  }
  return resolvedVariable(computedStyles(element), variable) ?? fallback;
}

/* === Private Functions === */

function computedStyles(element?: Element | null): CSSStyleDeclaration | null {
  if (typeof window === "undefined" || typeof window.getComputedStyle !== "function") {
    return null;
  }
  const target = element ?? (typeof document === "undefined" ? null : document.documentElement);
  return target ? window.getComputedStyle(target) : null;
}

function resolvedVariable(styles: CSSStyleDeclaration | null, name: string): string | null {
  const value = styles?.getPropertyValue(name).trim() ?? "";
  return value || null;
}

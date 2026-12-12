// Dokime — SPDX-License-Identifier: Apache-2.0

// The subset of the 3D renderer's API the plots use.
declare module "plotly.js-gl3d-dist-min" {
  type Element = HTMLElement;
  export function react(
    element: Element,
    data: Record<string, unknown>[],
    layout: Record<string, unknown>,
    config?: Record<string, unknown>,
  ): Promise<Element>;
  export function relayout(element: Element, update: Record<string, unknown>): Promise<Element>;
  export function purge(element: Element): void;
  const Plotly: { react: typeof react; relayout: typeof relayout; purge: typeof purge };
  export default Plotly;
}

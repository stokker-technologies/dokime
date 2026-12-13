<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  /*
   * A 3D plot card: an orbiting WebGL scene with a view cube.
   *
   * New data redraws the scene in place. The camera and anything the viewer
   * changed survive every redraw; only the view cube or a drag moves the camera.
   */

  /* === External Imports === */

  import { onDestroy, type Snippet, untrack } from "svelte";

  /* === Local Imports === */

  import { formatUnitLabel } from "../lib/format";
  import { resolvePlotThemeColors } from "./colors";
  import { type Camera, easedEye, eyeOf, HOME_CAMERA, length, snappedEye, turned, type Vector } from "./scene3d";
  import ViewCube from "./ViewCube.svelte";

  type Renderer = typeof import("plotly.js-gl3d-dist-min");

  let {
    plotId,
    title,
    unit,
    badge,
    pointCount,
    data,
    axes,
    actions,
    controls,
    footer,
  }: {
    plotId: string;
    title: string;
    unit?: string | null;
    badge: string;
    pointCount: number;
    /** Renderer traces, rebuilt by the caller whenever its data changes. */
    data: Record<string, unknown>[];
    axes: { x: string; y: string; z: string; xLog?: boolean; yLog?: boolean };
    actions?: Snippet;
    controls?: Snippet;
    footer?: Snippet;
  } = $props();

  let root: HTMLDivElement | undefined = $state();
  let renderer: Renderer | null = $state.raw(null);
  let eye: Vector = $state.raw(eyeOf(HOME_CAMERA));
  let animation = 0;
  let disposed = false;

  const reducedMotion = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

  // The renderer is large and needs WebGL, so it loads only when a 3D plot first shows.
  import("plotly.js-gl3d-dist-min").then((module) => {
    if (!disposed) renderer = (module.default ?? module) as Renderer;
  });

  function currentCamera(): Camera | null {
    const camera = (root as unknown as { _fullLayout?: { scene?: { camera?: Camera } } } | undefined)?._fullLayout?.scene?.camera;
    return camera ? (JSON.parse(JSON.stringify(camera)) as Camera) : null;
  }

  function cameraEye(): Vector {
    const camera = currentCamera();
    return camera ? eyeOf(camera) : eye;
  }

  function layout() {
    const theme = resolvePlotThemeColors(root);
    const axis = (text: string, log?: boolean) => ({
      title: { text, font: { size: 12, color: theme.mutedForeground } },
      type: log ? "log" : "linear",
      gridcolor: theme.border,
      zerolinecolor: theme.border,
      linecolor: theme.border,
      tickfont: { size: 11, color: theme.foreground },
      backgroundcolor: "rgba(0,0,0,0)",
      showspikes: false,
    });
    return {
      // Redraws keep the viewer's other view changes; the camera is carried over explicitly,
      // because the renderer only remembers camera moves made by dragging.
      uirevision: plotId,
      autosize: true,
      height: 380,
      margin: { l: 0, r: 0, t: 0, b: 0 },
      paper_bgcolor: "rgba(0,0,0,0)",
      plot_bgcolor: "rgba(0,0,0,0)",
      showlegend: false,
      font: { family: "Roboto Variable, Roboto, sans-serif", color: theme.foreground },
      hoverlabel: { bgcolor: theme.background, bordercolor: theme.border, font: { color: theme.foreground } },
      scene: {
        xaxis: axis(axes.x, axes.xLog),
        yaxis: axis(axes.y, axes.yLog),
        zaxis: axis(axes.z),
        camera: currentCamera() ?? HOME_CAMERA,
        aspectmode: "manual",
        aspectratio: { x: 1.5, y: 1.15, z: 0.7 },
        dragmode: "orbit",
      },
    };
  }

  $effect(() => {
    const element = root;
    const plotly = renderer;
    const traces = data;
    void axes;
    if (!element || !plotly) return;
    untrack(() => {
      const first = !(element as unknown as { _fullLayout?: unknown })._fullLayout;
      void plotly.react(element, traces, layout(), { displaylogo: false, responsive: true, displayModeBar: false }).then(() => {
        if (!first) return;
        const follow = () => {
          if (!animation) eye = cameraEye();
        };
        (element as unknown as { on: (event: string, listener: () => void) => void }).on("plotly_relayout", follow);
        (element as unknown as { on: (event: string, listener: () => void) => void }).on("plotly_relayouting", follow);
      });
    });
  });

  function moveTo(target: Vector) {
    const plotly = renderer;
    const element = root;
    if (!plotly || !element) return;
    cancelAnimationFrame(animation);
    const from = cameraEye();
    const duration = reducedMotion() ? 0 : 450;
    const started = performance.now();
    const step = (now: number) => {
      const progress = duration ? Math.min(1, (now - started) / duration) : 1;
      const next = easedEye(from, target, progress);
      eye = next;
      void plotly.relayout(element, {
        "scene.camera.eye": { x: next[0], y: next[1], z: next[2] },
        "scene.camera.up": HOME_CAMERA.up,
        "scene.camera.center": HOME_CAMERA.center,
      });
      animation = progress < 1 ? requestAnimationFrame(step) : 0;
    };
    animation = requestAnimationFrame(step);
  }

  onDestroy(() => {
    disposed = true;
    cancelAnimationFrame(animation);
    if (root && renderer) renderer.purge(root);
  });
</script>

<article class="plot-card grid min-w-0 max-w-full overflow-hidden gap-2 rounded-lg border bg-card p-4 text-card-foreground">
  <div class="flex items-center justify-between gap-3">
    <strong class="min-w-0 truncate" title={formatUnitLabel(title, unit)}>{formatUnitLabel(title, unit)}</strong>
    <div class="flex items-center gap-2">
      {@render actions?.()}
      <span class="text-xs text-muted-foreground">{pointCount} Points - {badge}</span>
    </div>
  </div>
  <div class="relative min-w-0 max-w-full">
    <div bind:this={root} class="min-h-60 min-w-0 max-w-full overflow-hidden" data-scene-3d={plotId}></div>
    <ViewCube
      {eye}
      onSnap={(target) => moveTo(snappedEye(target, length(cameraEye())))}
      onHome={() => moveTo(eyeOf(HOME_CAMERA))}
      onTurn={(turns) => moveTo(turned(cameraEye(), turns))}
    />
  </div>
  {@render controls?.()}
  {@render footer?.()}
</article>

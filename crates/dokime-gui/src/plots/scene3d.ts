/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/*
 * Camera and view cube geometry for 3D plots.
 *
 * The camera orbits a fixed centre: only its eye moves. The view cube draws the
 * cube as the camera sees it; each face, edge and corner patch snaps the eye to
 * look along its direction. Nothing here touches the DOM or the renderer, so a
 * node test can load it directly.
 */

/* === Types === */

export type Vector = [number, number, number];

export type Camera = {
  eye: { x: number; y: number; z: number };
  up: { x: number; y: number; z: number };
  center: { x: number; y: number; z: number };
};

/** One clickable patch of the view cube: its outline in cube pixels and where it points the camera. */
export type CubePatch = {
  points: string;
  target: Vector;
  kind: "face" | "edge" | "corner";
  name: string;
  /** How directly the patch faces the camera, from 0 (edge-on) to 1. */
  facing: number;
};

export type CubeLabel = { x: number; y: number; name: string; opacity: number };

/* === Constants === */

/** The home view: from the front-right, slightly above. */
export const HOME_CAMERA: Camera = {
  eye: { x: 1.55, y: -1.55, z: 0.95 },
  up: { x: 0, y: 0, z: 1 },
  center: { x: 0, y: 0, z: 0 },
};

const FACES: readonly [Vector, string][] = [
  [[0, 0, 1], "Top"],
  [[0, 0, -1], "Bottom"],
  [[0, -1, 0], "Front"],
  [[0, 1, 0], "Back"],
  [[1, 0, 0], "Right"],
  [[-1, 0, 0], "Left"],
];
// Each face splits into a 3 × 3 grid: the middle cell is the face, the rest edges and corners.
const CUTS = [-1, -0.6, 0.6, 1];
/** The view cube's drawing box is `2 * CUBE_CENTRE` pixels square. */
export const CUBE_CENTRE = 52;
const CUBE_SCALE = 27;

/* === Public Functions === */

export const add = (a: Vector, b: Vector): Vector => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
export const scale = (a: Vector, s: number): Vector => [a[0] * s, a[1] * s, a[2] * s];
export const dot = (a: Vector, b: Vector): number => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
export const cross = (a: Vector, b: Vector): Vector => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
export const length = (a: Vector): number => Math.hypot(a[0], a[1], a[2]);
export const normalize = (a: Vector): Vector => {
  const size = length(a);
  return size === 0 ? [0, 0, 0] : scale(a, 1 / size);
};

export function eyeOf(camera: Camera): Vector {
  return [camera.eye.x, camera.eye.y, camera.eye.z];
}

/** The cube as seen from `eye`: visible face cells, plus a label on each face that faces the camera. */
export function viewCube(eye: Vector): { patches: CubePatch[]; labels: CubeLabel[] } {
  const towards = normalize(eye);
  const direction = scale(towards, -1);
  const sideways = cross(direction, [0, 0, 1]);
  const right = length(sideways) < 1e-4 ? ([1, 0, 0] as Vector) : normalize(sideways);
  const up = cross(right, direction);
  const project = (point: Vector) => [CUBE_CENTRE + CUBE_SCALE * dot(point, right), CUBE_CENTRE - CUBE_SCALE * dot(point, up)];
  const patches: CubePatch[] = [];
  const labels: CubeLabel[] = [];
  for (const [normal, name] of FACES) {
    const facing = dot(normal, towards);
    if (facing <= 0.02) continue;
    const [a, b] = tangents(normal);
    for (let i = 0; i < 3; i++) {
      for (let j = 0; j < 3; j++) {
        const corners: [number, number][] = [
          [CUTS[i], CUTS[j]],
          [CUTS[i + 1], CUTS[j]],
          [CUTS[i + 1], CUTS[j + 1]],
          [CUTS[i], CUTS[j + 1]],
        ];
        const points = corners
          .map(([s, t]) =>
            project(add(add(normal, scale(a, s)), scale(b, t)))
              .map((value) => value.toFixed(1))
              .join(","),
          )
          .join(" ");
        const sides = Number(i !== 1) + Number(j !== 1);
        const kind = sides === 0 ? "face" : sides === 1 ? "edge" : "corner";
        const target = normalize(add(add(normal, scale(a, i - 1)), scale(b, j - 1)));
        patches.push({ points, target, kind, name: kind === "face" ? name : kind === "edge" ? "Edge View" : "Corner View", facing });
      }
    }
    if (facing > 0.3) {
      const [x, y] = project(normal);
      labels.push({ x, y, name, opacity: Math.min(1, (facing - 0.3) * 2.5) });
    }
  }
  return { patches, labels };
}

/**
 * The eye `turns` quarter turns around the vertical axis from `eye`, at the same
 * height and distance. A camera looking straight down keeps a sliver of offset so
 * the turn has a direction.
 */
export function turned(eye: Vector, turns: number): Vector {
  const radius = Math.hypot(eye[0], eye[1]) || 0.002;
  const angle = Math.atan2(eye[1], eye[0]) + (turns * Math.PI) / 2;
  return [radius * Math.cos(angle), radius * Math.sin(angle), eye[2]];
}

/**
 * The eye looking along `target` from `distance`. Straight up or down views keep a
 * small offset towards the front so the up vector stays defined.
 */
export function snappedEye(target: Vector, distance: number): Vector {
  const eye = scale(normalize(target), distance);
  if (Math.abs(eye[0]) < 1e-3 && Math.abs(eye[1]) < 1e-3) {
    return [0, -distance * 0.002, eye[2]];
  }
  return eye;
}

/** The eye `progress` of the way from `from` to `to`, eased, keeping the distance changing smoothly. */
export function easedEye(from: Vector, to: Vector, progress: number): Vector {
  const eased = progress < 0.5 ? 2 * progress * progress : 1 - (-2 * progress + 2) ** 2 / 2;
  let direction = add(scale(normalize(from), 1 - eased), scale(normalize(to), eased));
  if (length(direction) < 1e-3) direction = add(direction, [0, -0.05, 0]);
  const distance = length(from) + (length(to) - length(from)) * eased;
  return scale(normalize(direction), distance);
}

/** A renderer colour scale sampled from a continuous colour function over [0, 1]. */
export function sampledColorScale(color: (fraction: number) => string, steps = 8): [number, string][] {
  return Array.from({ length: steps + 1 }, (_, index) => [index / steps, color(index / steps)]);
}

/* === Private Functions === */

function tangents(normal: Vector): [Vector, Vector] {
  const reference: Vector = Math.abs(normal[2]) > 0.5 ? [1, 0, 0] : [0, 0, 1];
  const first = normalize(cross(reference, normal));
  return [first, cross(normal, first)];
}

/* === Trajectories === */

export type DepthSeries = {
  key: string;
  label: string;
  points: readonly { x: unknown; y: number | null; z?: number | null; color?: number | null }[];
};

/**
 * Renderer traces for trajectories with depth: one path per series, coloured by its
 * colour column on `colorScales[key]` where it has one, with a marker on the newest point.
 */
export function trajectoryTraces({
  series,
  colors,
  colorScales,
  hidden,
  axes,
}: {
  series: readonly DepthSeries[];
  /** Each series' resolved line colour, by index. */
  colors: readonly string[];
  /** A continuous colour function and its label for each series coloured by a column. */
  colorScales: Readonly<Record<string, { label: string; color: (fraction: number) => string } | undefined>>;
  hidden: ReadonlySet<string>;
  axes: { x: string; y: string; z: string };
}): Record<string, unknown>[] {
  const traces: Record<string, unknown>[] = [];
  series.forEach((item, index) => {
    if (hidden.has(item.key)) return;
    const points = item.points.filter((point) => Number.isFinite(Number(point.x)) && point.y != null && point.z != null);
    if (points.length === 0) return;
    const x = points.map((point) => Number(point.x));
    const y = points.map((point) => point.y);
    const z = points.map((point) => point.z);
    const scale = colorScales[item.key];
    const line = scale
      ? {
          width: 4,
          color: points.map((point) => point.color ?? null),
          colorscale: sampledColorScale(scale.color),
          showscale: true,
          colorbar: { title: { text: scale.label, side: "right" }, thickness: 12, len: 0.75, outlinewidth: 0 },
        }
      : { width: 4, color: colors[index] };
    traces.push({
      type: "scatter3d",
      mode: "lines",
      name: item.label,
      x,
      y,
      z,
      line,
      hovertemplate: `${axes.x}: %{x:.4~g}<br>${axes.y}: %{y:.4~g}<br>${axes.z}: %{z:.4~g}<extra>${item.label}</extra>`,
    });
    traces.push({
      type: "scatter3d",
      mode: "markers",
      name: `${item.label} Now`,
      x: [x.at(-1)],
      y: [y.at(-1)],
      z: [z.at(-1)],
      marker: { size: 5, color: colors[index] },
      hovertemplate: `Newest<extra>${item.label}</extra>`,
    });
  });
  return traces;
}

/* === Surfaces === */

export type SurfaceGrid = {
  columns: number;
  rows: number;
  xEdges: readonly number[];
  yEdges: readonly number[];
  values: readonly number[];
  valid: readonly boolean[];
};

/**
 * Renderer traces for a binned grid in 3D: a surface, or a waterfall of one line per
 * row. Each bin sits at its centre; empty bins leave holes.
 */
export function gridTraces({
  grid,
  render,
  color,
  axes,
}: {
  grid: SurfaceGrid;
  render: "surface" | "waterfall";
  color: (fraction: number) => string;
  axes: { x: string; y: string; z: string };
}): Record<string, unknown>[] {
  const centre = (edges: readonly number[], index: number) => (edges[index] + edges[index + 1]) / 2;
  const x = Array.from({ length: grid.columns }, (_, column) => centre(grid.xEdges, column));
  const y = Array.from({ length: grid.rows }, (_, row) => centre(grid.yEdges, row));
  const z = y.map((_, row) =>
    x.map((_, column) => {
      const index = row * grid.columns + column;
      return grid.valid[index] ? grid.values[index] : null;
    }),
  );
  const range = { cmin: Number.POSITIVE_INFINITY, cmax: Number.NEGATIVE_INFINITY };
  grid.values.forEach((value, index) => {
    if (!grid.valid[index]) return;
    range.cmin = Math.min(range.cmin, value);
    range.cmax = Math.max(range.cmax, value);
  });
  const colorscale = sampledColorScale(color);
  const hovertemplate = `${axes.x}: %{x:.4~g}<br>${axes.y}: %{y:.4~g}<br>${axes.z}: %{z:.4~g}<extra></extra>`;
  const colorbar = { title: { text: axes.z, side: "right" }, thickness: 12, len: 0.75, outlinewidth: 0 };
  if (render === "surface") {
    return [
      {
        type: "surface",
        x,
        y,
        z,
        colorscale,
        ...range,
        colorbar,
        contours: { z: { show: true, usecolormap: true, project: { z: true }, width: 1 } },
        lighting: { ambient: 0.75, diffuse: 0.6, specular: 0.08, roughness: 0.9 },
        hovertemplate,
      },
    ];
  }
  // At most about 60 lines keep a dense grid readable; the newest row always shows.
  const stride = Math.max(1, Math.round(grid.rows / 60));
  return y.flatMap((rowY, row) =>
    (grid.rows - 1 - row) % stride === 0
      ? [
          {
            type: "scatter3d",
            mode: "lines",
            x,
            y: x.map(() => rowY),
            z: z[row],
            line: { width: 3, color: z[row], colorscale, ...range, showscale: row === grid.rows - 1, colorbar },
            connectgaps: false,
            hovertemplate,
          },
        ]
      : [],
  );
}

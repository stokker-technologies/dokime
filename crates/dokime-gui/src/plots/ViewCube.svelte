<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  /* === External Imports === */

  import { House, RotateCcw, RotateCw } from "@lucide/svelte";

  /* === Local Imports === */

  import { CUBE_CENTRE, type Vector, viewCube } from "./scene3d";

  let {
    eye,
    onSnap,
    onHome,
    onTurn,
  }: {
    eye: Vector;
    onSnap: (target: Vector) => void;
    onHome: () => void;
    onTurn: (turns: number) => void;
  } = $props();

  const cube = $derived(viewCube(eye));
</script>

<div class="absolute top-2 right-2 z-10 flex flex-col items-center gap-1" data-view-cube>
  <svg
    width={CUBE_CENTRE * 2}
    height={CUBE_CENTRE * 2}
    viewBox={`0 0 ${CUBE_CENTRE * 2} ${CUBE_CENTRE * 2}`}
    aria-hidden="true"
    class="cursor-pointer select-none"
  >
    {#each cube.patches as patch (patch.points)}
      <!-- The Home and turn buttons below are the keyboard route to the same views. -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <polygon
        points={patch.points}
        class="fill-muted-foreground stroke-card transition-opacity hover:fill-primary"
        stroke-width="1"
        fill-opacity={(patch.kind === "face" ? 0.35 : 0.2) * (0.55 + 0.45 * patch.facing)}
        onpointerdown={(event) => {
          event.preventDefault();
          onSnap(patch.target);
        }}
      >
        <title>{patch.name}</title>
      </polygon>
    {/each}
    {#each cube.labels as label (label.name)}
      <text
        x={label.x}
        y={label.y}
        text-anchor="middle"
        dominant-baseline="central"
        class="pointer-events-none fill-foreground text-[9px] font-medium"
        opacity={label.opacity}
      >
        {label.name}
      </text>
    {/each}
  </svg>
  <div class="flex items-center gap-1 text-muted-foreground">
    <button type="button" class="rounded p-0.5 hover:text-foreground" title="Turn Left" aria-label="Turn Left" onclick={() => onTurn(-1)}>
      <RotateCcw class="size-3.5" />
    </button>
    <button type="button" class="rounded p-0.5 hover:text-foreground" title="Home View" aria-label="Home View" onclick={onHome}>
      <House class="size-3.5" />
    </button>
    <button type="button" class="rounded p-0.5 hover:text-foreground" title="Turn Right" aria-label="Turn Right" onclick={() => onTurn(1)}>
      <RotateCw class="size-3.5" />
    </button>
  </div>
</div>

<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import Section from "./Section.svelte";
  import Table from "./Table.svelte";

  let {
    title,
    label = title,
    description,
    columnCount,
    columns,
    rowCount,
    loading,
    empty,
    actions,
    failure,
    collapsed,
    children,
  }: {
    title: string;
    label?: string;
    description?: string;
    columnCount: number;
    columns: Snippet;
    rowCount: number;
    loading?: boolean;
    empty: string;
    actions?: Snippet;
    failure?: Snippet;
    /** Renders the section as a disclosure whose heading toggles the table; `true` starts it closed. */
    collapsed?: boolean;
    children?: Snippet;
  } = $props();
</script>

<Section {title} {description} {actions} {collapsed}>
  <div data-slot="data-table" class="min-w-0 overflow-hidden rounded-lg border bg-card text-card-foreground">
    <Table aria-label={label} aria-busy={Boolean(loading)} class="table-fixed">
      <thead class="border-b bg-muted/50 text-left">
        <tr class="h-(--list-row-height)">
          {@render columns()}
        </tr>
      </thead>
      <tbody class="divide-y">
        {#if failure}
          <tr>
            <td colspan={columnCount} class="px-4 py-3">{@render failure()}</td>
          </tr>
        {/if}
        {@render children?.()}
        {#if !rowCount && !failure}
          <tr>
            <td colspan={columnCount} class="h-24 px-4 text-center text-muted-foreground">
              <span role={loading ? "status" : undefined}>{loading ? "Loading Rows…" : empty}</span>
            </td>
          </tr>
        {/if}
      </tbody>
    </Table>
  </div>
</Section>

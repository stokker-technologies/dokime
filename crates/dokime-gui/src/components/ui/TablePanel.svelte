<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { ChevronRight } from "lucide-svelte";
  import type { Snippet } from "svelte";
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
    /** Renders the panel as a disclosure whose header toggles the table; `true` starts it closed. */
    collapsed?: boolean;
    children?: Snippet;
  } = $props();
  const collapsible = $derived(collapsed !== undefined);
</script>

<svelte:element
  this={collapsible ? "details" : "section"}
  data-slot="data-table"
  class={[
    "group/panel min-w-0 overflow-hidden rounded-lg border bg-card text-card-foreground",
    collapsible ? "block" : "grid content-start",
  ]}
  open={collapsible ? !collapsed : undefined}
>
  <svelte:element
    this={collapsible ? "summary" : "header"}
    class={[
      "flex flex-wrap items-center gap-2 px-4 py-3",
      collapsible ? "cursor-pointer list-none group-open/panel:border-b [&::-webkit-details-marker]:hidden" : "border-b",
    ]}
  >
    {#if collapsible}
      <ChevronRight aria-hidden="true" class="size-4 shrink-0 text-muted-foreground transition-transform group-open/panel:rotate-90" />
    {/if}
    <div class="min-w-48 flex-1">
      <h2 class="text-sm font-semibold">{title}</h2>
      {#if description}
        <p class="mt-1 text-xs text-muted-foreground">{description}</p>
      {/if}
    </div>
    {@render actions?.()}
  </svelte:element>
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
</svelte:element>

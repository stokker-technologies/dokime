<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import type { SeriesLegendColumn, SeriesLegendRow, StatsSummaryRow } from "../lib/statistics";
  import type { DocumentColorScale, DocumentTrace } from "../lib/types";
  import type { TraceEditor } from "./traces";

  type SeriesLegend = {
    columns: SeriesLegendColumn[];
    rows: SeriesLegendRow[];
    pending: boolean;
    editor?: TraceEditor | null;
    onToggle?: (key: string) => void;
  };

  const AXES: { value: DocumentTrace["axis"]; label: string }[] = [
    { value: "left", label: "Left Axis" },
    { value: "right", label: "Right Axis" },
  ];

  /** Stands for an uncoloured trace; protobuf field names never contain a dash. */
  const UNCOLORED = "-";

  const SCALES: { value: DocumentColorScale; label: string }[] = [
    { value: "thermal", label: "Thermal" },
    { value: "viridis", label: "Viridis" },
    { value: "cividis", label: "Cividis" },
    { value: "inferno", label: "Inferno" },
  ];
</script>

<script lang="ts">
  import { ChevronRight, Plus, RotateCcw, Trash2 } from "lucide-svelte";
  import AbbreviatedValue from "../components/AbbreviatedValue.svelte";
  import Button from "../components/ui/Button.svelte";
  import SelectField from "../components/ui/SelectField.svelte";
  import Table from "../components/ui/Table.svelte";
  import { failureOf } from "../lib/notification-details";
  import { toast } from "../lib/notifications";
  import { seriesLegendColumns, seriesLegendRows } from "../lib/statistics";
  import { deepenedTrace, recoloredTrace, retargetedTrace, traceField } from "./traces";

  let { rows = [], legend }: { rows?: StatsSummaryRow[]; legend?: SeriesLegend } = $props();
  const columns = $derived([
    { id: "trace", header: "Metric" } satisfies SeriesLegendColumn,
    ...seriesLegendColumns(rows[0]?.unit).slice(3),
  ]);
  const displayed = $derived(
    seriesLegendRows({
      hidden: new Set(),
      summaries: rows.map((row, index) => ({ ...row.statistics, series_id: String(index), count: row.count })),
      traces: rows.map((row, index) => ({ key: String(index), label: row.label, color: "" })),
    }),
  );
  const visibleColumns = $derived(legend?.columns ?? columns);
  const visibleRows = $derived(legend?.rows ?? displayed);
  const head = "h-(--list-row-height) px-3 align-middle text-xs font-medium whitespace-nowrap text-muted-foreground";
  const rowStyle = "h-(--list-row-height) border-b transition-colors hover:bg-muted/50";
  const cell = "px-3 py-2 align-middle whitespace-nowrap";
  const editor = $derived(legend?.editor ?? null);
  const span = $derived(visibleColumns.length + (editor ? 1 : 0));
  let expanded = $state.raw<string | null>(null);
  let saving = $state(false);

  /** The host keys an unsplit series by its trace's label, else by the field it plots. */
  function traceIndex(key: string): number {
    return editor ? editor.traces.findIndex((trace) => (trace.y.label || traceField(trace.y)) === key) : -1;
  }

  async function save(traces: DocumentTrace[] | null) {
    if (!editor || saving) {
      return;
    }
    saving = true;
    try {
      await editor.onChange(traces);
    } catch (error: unknown) {
      toast.error(failureOf(error, "Save Traces Failed"));
    } finally {
      saving = false;
    }
  }

  function replace(index: number, trace: DocumentTrace | null) {
    if (!editor) {
      return;
    }
    const traces = editor.traces.flatMap((current, position) => (position !== index ? [current] : trace ? [trace] : []));
    const field = trace ? traceField(trace.y) : null;
    if (expanded !== null && field) {
      expanded = field;
    }
    void save(traces);
  }

  function add() {
    const trace = editor?.added();
    if (editor && trace) {
      expanded = traceField(trace.y);
      void save([...editor.traces, trace]);
    }
  }
</script>

{#snippet trace(
  row: SeriesLegendRow,
)}
  <span class={["flex min-w-0 items-center gap-2", row.hidden && "opacity-50"]} data-trace-hidden={row.hidden ? "true" : undefined}>
    <span
      aria-hidden="true"
      class="size-2.5 shrink-0 rounded-full border-2"
      style:background-color={row.hidden ? "transparent" : row.color}
      style:border-color={row.color}
    ></span>
    <span class="truncate" title={row.label}>{row.label}</span>
    {#if row.hidden}
      <span class="sr-only">(Hidden)</span>
    {/if}
  </span>
{/snippet}

<Table
  aria-label={legend ? "Trace Statistics" : "Histogram Statistics"}
  class={legend?.pending ? "transition-opacity opacity-50" : "transition-opacity"}
>
  <thead data-slot="table-header" class="[&_tr]:border-b">
    <tr data-slot="table-row" class={rowStyle}>
      {#if editor}
        <th scope="col" data-slot="table-head" class="w-0 p-0"><span class="sr-only">Edit Trace</span></th>
      {/if}
      {#each visibleColumns as { header, id } (id)}
        <th scope="col" data-slot="table-head" class={[head, id === "trace" ? "text-left" : "text-right"]} title={header}>{header}</th>
      {/each}
    </tr>
  </thead>
  <tbody data-slot="table-body" class="[&_tr:last-child]:border-0">
    {#each visibleRows as row (row.key)}
      <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions (The trace button provides keyboard activation.) -->
      <tr
        data-slot="table-row"
        class={[rowStyle, legend?.onToggle && "cursor-pointer"]}
        data-row-id={row.key}
        onclick={legend?.onToggle ? () => legend?.onToggle?.(row.key) : undefined}
      >
        {#if editor}
          {@const index = traceIndex(row.key)}
          <td data-slot="table-cell" class="w-0 py-0 pr-0 pl-1 align-middle">
            {#if index >= 0}
              <Button
                variant="ghost"
                size="icon-xs"
                aria-expanded={expanded === row.key}
                aria-label={`Edit ${row.label}`}
                onclick={(event: MouseEvent) => {
                  event.stopPropagation();
                  expanded = expanded === row.key ? null : row.key;
                }}
              >
                <ChevronRight class={expanded === row.key ? "rotate-90 transition-transform" : "transition-transform"} />
              </Button>
            {/if}
          </td>
        {/if}
        {#each visibleColumns as { id } (id)}
          <td data-slot="table-cell" class={[cell, id !== "trace" && "text-right tabular-nums"]}>
            {#if id === "trace"}
              {#if legend?.onToggle}
                <button type="button" aria-pressed={!row.hidden} class="block w-full text-left">{@render trace(row)}</button>
              {:else if legend}
                {@render trace(row)}
              {:else}
                {row.label}
              {/if}
            {:else}
              <AbbreviatedValue
                class={row.hidden ? "opacity-50" : undefined}
                exact={id === "xCursor" || id === "yCursor" ? row[id] : row.cells[id]}
              />
            {/if}
          </td>
        {/each}
      </tr>
      {#if editor && expanded === row.key && traceIndex(row.key) >= 0}
        {@const index = traceIndex(row.key)}
        {@const trace = editor.traces[index]}
        {@const shown = new Set(editor.traces.map((item) => traceField(item.y)))}
        <tr data-slot="table-row" class="border-b bg-muted/30" data-trace-editor={row.key}>
          <td data-slot="table-cell" colspan={span} class="px-3 py-2">
            <div class="flex flex-nowrap items-center gap-2 overflow-x-auto">
              <SelectField
                label="Value"
                size="sm"
                disabled={saving}
                value={row.key}
                options={editor.choices.map((choice) => ({ ...choice, disabled: choice.value !== row.key && shown.has(choice.value) }))}
                onChange={(field) => replace(index, retargetedTrace(trace, field))}
              />
              {#if editor.axes}
                <SelectField
                  label="Axis"
                  size="sm"
                  disabled={saving}
                  value={trace.axis}
                  options={AXES}
                  onChange={(axis) => replace(index, { ...trace, axis })}
                />
              {/if}
              {#if editor.depth}
                <SelectField
                  label="Depth"
                  size="sm"
                  disabled={saving}
                  value={(trace.z && traceField(trace.z)) || UNCOLORED}
                  options={[{ value: UNCOLORED, label: "None" }, ...editor.choices]}
                  onChange={(field) => replace(index, deepenedTrace(trace, field === UNCOLORED ? null : field))}
                />
              {/if}
              {#if editor.coloring}
                <SelectField
                  label="Colour By"
                  size="sm"
                  disabled={saving}
                  value={(trace.color && traceField(trace.color)) || UNCOLORED}
                  options={[{ value: UNCOLORED, label: "None" }, ...editor.choices]}
                  onChange={(field) => replace(index, recoloredTrace(trace, field === UNCOLORED ? null : field))}
                />
                {#if trace.color}
                  <SelectField
                    label="Colour Scale"
                    size="sm"
                    disabled={saving}
                    value={trace.color_scale ?? "thermal"}
                    options={SCALES}
                    onChange={(color_scale) => replace(index, { ...trace, color_scale })}
                  />
                {/if}
              {/if}
              <Button
                variant="ghost"
                size="sm"
                disabled={saving || editor.traces.length < 2}
                onclick={() => {
                  expanded = null;
                  replace(index, null);
                }}
              >
                <Trash2 />Remove
              </Button>
            </div>
          </td>
        </tr>
      {/if}
    {:else}
      <tr data-slot="table-row" class={rowStyle}>
        <td data-slot="table-cell" class={cell} colspan={span}>
          {legend ? "No Traces Recorded" : "No Statistics Recorded"}
        </td>
      </tr>
    {/each}
  </tbody>
</Table>
{#if editor}
  <div class="flex flex-nowrap items-center gap-2">
    <Button variant="ghost" size="sm" disabled={saving || !editor.added()} onclick={add}><Plus />Add Trace</Button>
    {#if editor.resettable}
      <Button
        variant="ghost"
        size="sm"
        disabled={saving}
        onclick={() => {
          expanded = null;
          void save(null);
        }}
      >
        <RotateCcw />Reset Traces
      </Button>
    {/if}
  </div>
{/if}

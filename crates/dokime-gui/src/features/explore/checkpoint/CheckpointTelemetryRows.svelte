<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import { checkpointKey } from "@/lib/api/native-checkpoints";
  import { timestampIso } from "@/lib/api/native-values";
  import { nativeValuesToJson } from "@/lib/host/values";
  import { fetchCheckpointTelemetry } from "../explore-data-source";
  import { type CheckpointProps, formatStructured } from "./checkpoint-view";
  import CheckpointPager from "./CheckpointPager.svelte";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import { titleCaseIdentifier } from "@/components/start-cycle-form-model";
  import Table from "@/components/ui/Table.svelte";
  import { failureOf } from "@/lib/notification-details";

  let { checkpoint, connection, table, labels }: CheckpointProps & { table: string; labels: Record<string, string> } = $props();
  let cursors = $state.raw<(string | null)[]>([null]);
  const after = $derived(cursors.at(-1) ?? null);
  const query = createQuery(
    () => {
      const { session } = connection;
      const at = checkpoint;
      const cursor = after;
      const stream = table;
      return {
        queryKey: ["checkpoint-telemetry", session.generation, checkpointKey(at), stream, cursor],
        queryFn: ({ signal }: { signal: AbortSignal }) => fetchCheckpointTelemetry(session, at, stream, cursor, signal),
        staleTime: Infinity,
        gcTime: 0,
        retry: false,
      };
    },
    () => connection.queryClient,
  );

  function samples(rows: Awaited<ReturnType<typeof fetchCheckpointTelemetry>>["samples"]) {
    return rows.map((row) => {
      if (row.kind.case !== "raw") {
        throw new Error("Open a checkpoint with raw telemetry evidence.");
      }
      const sample = row.kind.value;
      const iso = timestampIso(sample.timestamp);
      return {
        id: sample.sampleId,
        time: iso ? new Date(iso).toLocaleString() : "Unknown Time",
        values: { ...nativeValuesToJson(sample.values?.values), ...nativeValuesToJson(sample.summary?.values) },
      };
    });
  }

  function cell(value: unknown): string {
    if (value === undefined || value === null) return "—";
    return typeof value === "object" ? formatStructured(value) : String(value);
  }
</script>

{#if query.isPending}
  <p role="status" class="text-sm text-muted-foreground">Loading Samples…</p>
{:else if query.isError}
  <ErrorCard failure={failureOf(query.error, "Evidence Unavailable")} onRetry={() => void query.refetch()} />
{:else}
  {@const rows = samples(query.data.samples)}
  {@const columns = [...new Set(rows.flatMap((row) => Object.keys(row.values)))]}
  <section class="grid min-w-0 gap-3" aria-label="Captured Telemetry">
    {#if rows.length}
      <Table aria-label="Samples">
        <thead class="border-b text-left text-muted-foreground">
          <tr class="h-(--list-row-height)">
            <th scope="col" class="w-48 pr-4 font-medium">Time</th>
            {#each columns as column (column)}
              <th scope="col" class="px-2 text-right font-medium">{labels[column] ?? titleCaseIdentifier(column)}</th>
            {/each}
          </tr>
        </thead>
        <tbody class="divide-y">
          {#each rows as row (row.id)}
            <tr class="h-(--list-row-height)">
              <td class="pr-4 whitespace-nowrap text-muted-foreground">{row.time}</td>
              {#each columns as column (column)}
                <td class="px-2 text-right tabular-nums">{cell(row.values[column])}</td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </Table>
    {:else}
      <p class="text-muted-foreground">No samples were captured on this stream.</p>
    {/if}
    <CheckpointPager next={query.data.nextAfter ?? null} bind:cursors />
  </section>
{/if}

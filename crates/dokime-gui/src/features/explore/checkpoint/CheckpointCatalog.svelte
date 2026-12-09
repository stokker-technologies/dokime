<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { ArtifactState } from "@generated/host/model";
  import { createQuery } from "@tanstack/svelte-query";
  import Button from "@/components/ui/Button.svelte";
  import SelectField from "@/components/ui/SelectField.svelte";
  import { titleCaseIdentifier } from "@/components/start-cycle-form-model";
  import Table from "@/components/ui/Table.svelte";
  import { checkpointKey } from "@/lib/api/native-checkpoints";
  import { formatArtifactSize } from "@/lib/artifact-tree";
  import { fetchCheckpointEvidence } from "../explore-data-source";
  import type { CheckpointProps } from "./checkpoint-view";
  import CheckpointDownload from "./CheckpointDownload.svelte";
  import CheckpointFilePreview from "./CheckpointFilePreview.svelte";
  import CheckpointTelemetryRows from "./CheckpointTelemetryRows.svelte";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import { failureOf } from "@/lib/notification-details";

  let { checkpoint, connection, panel }: CheckpointProps & { panel: "Telemetry" | "Files" } = $props();
  const client = () => connection.queryClient;
  let selectedId = $state<string | null>(null);
  let selectedTable = $state<string | null>(null);
  const streamId = $props.id();

  const query = createQuery(() => {
    const { session } = connection;
    const at = checkpoint;
    return {
      queryKey: ["checkpoint-evidence", session.generation, checkpointKey(at)],
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchCheckpointEvidence(session, at, signal),
      staleTime: Infinity,
      gcTime: 0,
      retry: false,
    };
  }, client);

  const streams = $derived(
    query.data?.telemetryTables.map((item) => ({
      value: item.table,
      label: item.schema?.metadata?.label || titleCaseIdentifier(item.table),
      columns: Object.fromEntries(
        (item.schema?.columns ?? []).flatMap((column) =>
          column.metadata?.identifier && column.metadata.label ? [[column.metadata.identifier, column.metadata.label]] : [],
        ),
      ),
    })) ?? [],
  );
  const table = $derived(selectedTable ?? streams[0]?.value);
  const labels = $derived(streams.find((stream) => stream.value === table)?.columns ?? {});
  const selected = $derived(query.data?.artifacts.find((artifact) => artifact.artifactId === selectedId));
</script>

{#if query.isPending}
  <p role="status" class="text-sm text-muted-foreground">{panel === "Telemetry" ? "Loading Streams…" : "Loading Files…"}</p>
{:else if query.isError}
  <ErrorCard failure={failureOf(query.error, "Evidence Unavailable")} onRetry={() => void query.refetch()} />
{:else if panel === "Telemetry"}
  {#if table}
    <div class="grid min-w-0 gap-3">
      <SelectField
        value={table}
        options={streams}
        id={streamId}
        label="Stream"
        class="max-w-sm"
        onChange={(next) => (selectedTable = next)}
      />
      {#key table}
        <CheckpointTelemetryRows {checkpoint} {connection} {table} {labels} />
      {/key}
    </div>
  {:else}
    <p class="text-muted-foreground">No telemetry was captured with this execution.</p>
  {/if}
{:else if query.data.artifacts.length}
  <div class="grid min-w-0 gap-4">
    <Table aria-label="Files">
      <thead class="border-b text-left text-muted-foreground">
        <tr class="h-(--list-row-height)">
          <th scope="col" class="pr-2 font-medium">File</th>
          <th scope="col" class="w-28 px-2 text-right font-medium">Size</th>
          <th scope="col" class="w-28 px-2 font-medium">State</th>
          <th scope="col" class="w-48 pl-2 text-right font-medium">Actions</th>
        </tr>
      </thead>
      <tbody class="divide-y">
        {#each query.data.artifacts as artifact (artifact.artifactId)}
          {@const complete = artifact.state === ArtifactState.COMPLETE}
          <tr class="h-(--list-row-height)" data-row-id={artifact.artifactId}>
            <td class="truncate pr-2" title={artifact.filename}>{artifact.filename}</td>
            <td class="px-2 text-right tabular-nums text-muted-foreground">{formatArtifactSize(Number(artifact.sizeBytes))}</td>
            <td class="px-2 text-muted-foreground">{complete ? "Complete" : "Growing"}</td>
            <td class="pl-2">
              <div class="flex items-center justify-end gap-2">
                <Button
                  size="sm"
                  variant={selectedId === artifact.artifactId ? "secondary" : "outline"}
                  disabled={!complete}
                  aria-pressed={selectedId === artifact.artifactId}
                  onclick={() => (selectedId = artifact.artifactId)}
                  >Preview</Button
                >
                {#if complete}
                  <CheckpointDownload {checkpoint} {connection} id={artifact.artifactId} name={artifact.filename} />
                {/if}
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </Table>
    {#if selected}
      {#key selected.artifactId}
        <CheckpointFilePreview {checkpoint} {connection} artifact={selected} />
      {/key}
    {/if}
  </div>
{:else}
  <p class="text-muted-foreground">No files were captured with this execution.</p>
{/if}

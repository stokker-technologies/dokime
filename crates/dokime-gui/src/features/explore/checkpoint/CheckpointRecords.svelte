<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import RecordTimeline from "@/components/document/RecordTimeline.svelte";
  import { checkpointKey } from "@/lib/api/native-checkpoints";
  import { fetchCheckpointRecords } from "../explore-data-source";
  import CheckpointPager from "./CheckpointPager.svelte";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import { failureOf } from "@/lib/notification-details";

  import type { CheckpointProps } from "./checkpoint-view";
  let { checkpoint, connection }: CheckpointProps = $props();
  const client = () => connection.queryClient;

  let cursors = $state.raw<(string | null)[]>([null]);
  const after = $derived(cursors.at(-1) ?? null);
  const query = createQuery(() => {
    const { session } = connection;
    const at = checkpoint;
    const cursor = after;
    return {
      queryKey: ["checkpoint-records", session.generation, checkpointKey(at), cursor],
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchCheckpointRecords(session, at, cursor, signal),
      staleTime: Infinity,
      gcTime: 0,
      retry: false,
    };
  }, client);

  function decoded(records: Awaited<ReturnType<typeof fetchCheckpointRecords>>["records"]) {
    return records.map((row) => {
      if (!row.decoded) {
        throw new Error("Open a checkpoint with decodable records.");
      }
      return row.decoded;
    });
  }
</script>

{#if query.isPending}
  <p role="status" class="text-sm text-muted-foreground">Loading Records…</p>
{:else if query.isError}
  <ErrorCard failure={failureOf(query.error, "Evidence Unavailable")} onRetry={() => void query.refetch()} />
{:else}
  <section class="grid min-w-0 gap-3" aria-label="Captured Records">
    {#if query.data.records.length}
      <RecordTimeline live={false} records={decoded(query.data.records)} />
    {:else}
      <p class="text-muted-foreground">No records were captured with this execution.</p>
    {/if}
    <CheckpointPager next={query.data.nextAfter ?? null} bind:cursors />
  </section>
{/if}

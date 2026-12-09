<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import type { ConnectedSession } from "@/app/native-session/session";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import { titleCaseIdentifier } from "@/components/start-cycle-form-model";
  import Badge from "@/components/ui/Badge.svelte";
  import Section from "@/components/ui/Section.svelte";
  import { checkpointKey, checkpointStepStatus, executionStatusLabel } from "@/lib/api/native-checkpoints";
  import { timestampIso } from "@/lib/api/native-values";
  import { failureOf } from "@/lib/notification-details";
  import type { ExecutionBrowseEntry } from "@/lib/types/browse";
  import CheckpointEvidence from "./CheckpointEvidence.svelte";
  import { fetchCheckpoint } from "./explore-data-source";

  let { session, entry }: { session: ConnectedSession; entry: ExecutionBrowseEntry } = $props();
  const checkpoint = $derived(entry.checkpoint);
  const query = createQuery(
    () => {
      const at = checkpoint;
      const { identity } = session;
      return {
        queryKey: ["execution-checkpoint", at ? checkpointKey(at) : null],
        queryFn: ({ signal }: { signal: AbortSignal }) => {
          if (!at) {
            throw new Error("Choose an execution with a retained checkpoint.");
          }
          return fetchCheckpoint(identity, at, signal);
        },
        enabled: Boolean(at),
        staleTime: Number.POSITIVE_INFINITY,
      };
    },
    () => session.queryClient,
  );
  const resolvedCheckpoint = $derived(query.data?.checkpoint ?? checkpoint);
  const execution = $derived(query.data?.execution);

  function localTime(timestamp: Parameters<typeof timestampIso>[0]): string {
    const iso = timestampIso(timestamp);
    return iso ? new Date(iso).toLocaleString() : "Not Recorded";
  }
</script>

{#if query.isPending}
  <p role="status" class="text-sm text-muted-foreground">Opening checkpoint…</p>
{:else if query.isError}
  <ErrorCard failure={failureOf(query.error, "Data Unavailable")} />
{:else if !resolvedCheckpoint}
  <ErrorCard failure={failureOf("The checkpoint identity is missing.", "Checkpoint Unavailable", "missing-checkpoint-identity")} />
{:else if !execution}
  <ErrorCard failure={failureOf("The execution document is missing.", "Checkpoint Unavailable", "missing-checkpoint-document")} />
{:else}
  <Section title={query.data.cycle?.metadata?.label ?? entry.metadata.title} description="The execution as captured when it sealed.">
    <div class="grid gap-4 rounded-lg border bg-card p-4 text-card-foreground">
      <dl class="grid gap-3 text-sm sm:grid-cols-2 xl:grid-cols-4">
        <div>
          <dt class="text-muted-foreground">Recorded Status</dt>
          <dd>
            {titleCaseIdentifier(executionStatusLabel(execution.summary?.state, execution.outcome, execution.startedAt !== undefined))}
          </dd>
        </div>
        <div>
          <dt class="text-muted-foreground">Acquisition</dt>
          <dd>{query.data.acquisitionFinished ? "Sealed" : "Incomplete"}</dd>
        </div>
        <div>
          <dt class="text-muted-foreground">Started</dt>
          <dd>{localTime(execution.startedAt)}</dd>
        </div>
        <div>
          <dt class="text-muted-foreground">Sealed</dt>
          <dd>{localTime(execution.finishedAt)}</dd>
        </div>
      </dl>
      <div class="grid gap-1">
        <h3 class="text-sm font-semibold">Recorded Steps</h3>
        {#each query.data.steps as step (step.stepId)}
          <div class="flex items-center justify-between gap-3 border-t py-2 text-sm first-of-type:border-t-0">
            <span>{step.metadata?.label ?? step.stepId}</span>
            <Badge variant="outline">{titleCaseIdentifier(checkpointStepStatus(step.status))}</Badge>
          </div>
        {:else}
          <p class="text-sm text-muted-foreground">No steps recorded at this checkpoint.</p>
        {/each}
      </div>
    </div>
  </Section>
  <CheckpointEvidence checkpoint={resolvedCheckpoint} connected={session} />
{/if}

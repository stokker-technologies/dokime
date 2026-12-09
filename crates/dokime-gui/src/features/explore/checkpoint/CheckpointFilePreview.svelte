<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import type { ArtifactMetadata } from "@generated/host/model";
  import { createQuery } from "@tanstack/svelte-query";
  import Button from "@/components/ui/Button.svelte";
  import { checkpointKey } from "@/lib/api/native-checkpoints";
  import { mapContentKind } from "@/lib/api/native-content-projection";
  import { ARTIFACT_WINDOW_BYTES } from "@/lib/artifact-paging";
  import type { Wire } from "@/lib/rpc/canonical";
  import { readCheckpointArtifact } from "../explore-data-source";
  import type { CheckpointProps } from "./checkpoint-view";
  import CheckpointDownload from "./CheckpointDownload.svelte";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import { failureOf } from "@/lib/notification-details";

  let { checkpoint, connection, artifact }: CheckpointProps & { artifact: Wire<ArtifactMetadata> } = $props();
  let offset = $state(0);
  const kind = $derived(mapContentKind(artifact.contentType, artifact.filename));
  const query = createQuery(
    () => {
      const { session } = connection;
      const at = checkpoint;
      const id = artifact.artifactId;
      const start = offset;
      return {
        queryKey: ["checkpoint-artifact", session.generation, checkpointKey(at), id, start],
        queryFn: ({ signal }: { signal: AbortSignal }) => readCheckpointArtifact(session, at, id, start, signal),
        staleTime: Infinity,
        gcTime: 0,
        retry: false,
      };
    },
    () => connection.queryClient,
  );
</script>

{#if query.isPending}
  <p role="status" class="text-sm text-muted-foreground">Loading file bytes…</p>
{:else if query.isError}
  <ErrorCard failure={failureOf(query.error, "Evidence Unavailable")} onRetry={() => void query.refetch()} />
{:else}
  {@const file = query.data}
  {@const end = file.offset + file.data.byteLength}
  <section class="grid min-w-0 gap-2" aria-label="File Preview">
    <header class="flex min-w-0 flex-wrap items-baseline justify-between gap-2">
      <h3 class="min-w-0 truncate font-semibold">{artifact.filename}</h3>
      <span class="text-xs text-muted-foreground tabular-nums">
        Bytes {file.offset.toLocaleString()}–{end.toLocaleString()}
        of {file.observedSizeBytes.toLocaleString()}
      </span>
    </header>
    <pre class="max-h-80 overflow-auto whitespace-pre-wrap break-all rounded bg-muted p-2 text-xs">{kind === "text"
          ? new TextDecoder().decode(file.data)
          : Array.from(file.data, (byte) => byte.toString(16).padStart(2, "0")).join(" ")}</pre>
    <div class="flex flex-wrap gap-2">
      <Button
        size="sm"
        variant="outline"
        disabled={offset === 0}
        onclick={() => (offset = Math.max(0, file.offset - ARTIFACT_WINDOW_BYTES))}
      >
        Previous Bytes
      </Button>
      <Button size="sm" variant="outline" disabled={end >= file.observedSizeBytes || !file.data.byteLength} onclick={() => (offset = end)}>
        Next Bytes
      </Button>
      <CheckpointDownload {checkpoint} {connection} id={artifact.artifactId} name={artifact.filename} />
    </div>
  </section>
{/if}

<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { Severity } from "@generated/host/model";
  import { createQuery } from "@tanstack/svelte-query";
  import { checkpointKey } from "@/lib/api/native-checkpoints";
  import { nativeValuesToJson } from "@/lib/host/values";
  import { required } from "@/lib/rpc/canonical";
  import { fetchCheckpointContext } from "../explore-data-source";
  import { formatStructured } from "./checkpoint-view";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import { titleCaseIdentifier } from "@/components/start-cycle-form-model";
  import Badge from "@/components/ui/Badge.svelte";
  import { failureOf } from "@/lib/notification-details";

  import type { CheckpointProps } from "./checkpoint-view";
  let { checkpoint, connection }: CheckpointProps = $props();
  const client = () => connection.queryClient;

  const query = createQuery(() => {
    const { session } = connection;
    const at = checkpoint;
    return {
      queryKey: ["checkpoint-context", session.generation, checkpointKey(at)],
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchCheckpointContext(session, at, signal),
      staleTime: Infinity,
      gcTime: 0,
      retry: false,
    };
  }, client);

  function severityLabel(value: Severity | undefined): string {
    return value === undefined ? "Info" : titleCaseIdentifier(Severity[value]?.toLowerCase() ?? "info");
  }

  function severityVariant(value: Severity | undefined): "destructive" | "warning" | "outline" {
    return value === Severity.FAILURE ? "destructive" : value === Severity.WARNING ? "warning" : "outline";
  }
</script>

{#snippet heading(
  title: string,
)}
  <h3 class="text-sm font-semibold">{title}</h3>
{/snippet}

{#if query.isPending}
  <p role="status" class="text-sm text-muted-foreground">Loading Context…</p>
{:else if query.isError}
  <ErrorCard failure={failureOf(query.error, "Evidence Unavailable")} onRetry={() => void query.refetch()} />
{:else}
  {@const context = query.data}
  <div class="grid min-w-0 gap-6">
    <section class="grid min-w-0 gap-2">
      {@render heading("Notes")}
      {#each context.notes as note (note.noteId)}
        <div class="break-words">
          <p class="whitespace-pre-wrap">{note.message}</p>
          {#if note.author}
            <p class="text-xs text-muted-foreground">{note.author}</p>
          {/if}
        </div>
      {:else}
        <p class="text-muted-foreground">No notes were captured.</p>
      {/each}
    </section>
    <section class="grid min-w-0 gap-2">
      {@render heading("Health")}
      {#each context.health as item (item.healthItemId)}
        <div class="flex min-w-0 items-start gap-2">
          <Badge variant={severityVariant(item.severity)}>{severityLabel(item.severity)}</Badge>
          <p class="min-w-0 break-words">{item.message}</p>
        </div>
      {:else}
        <p class="text-muted-foreground">No health items were captured.</p>
      {/each}
    </section>
    <section class="grid min-w-0 gap-2">
      {@render heading("Prompts")}
      {#each context.prompts as view (view.prompt?.promptId)}
        {@const prompt = required(view.prompt, "Open a checkpoint with captured prompt values")}
        {@const answers = Object.entries(nativeValuesToJson(prompt.values?.values))}
        <div class="grid min-w-0 gap-1">
          <p class="font-medium">{prompt.definition?.metadata?.label || "Prompt"}</p>
          {#if answers.length}
            <dl class="grid grid-cols-[minmax(0,12rem)_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">
              {#each answers as [name, value] (name)}
                <dt class="truncate text-muted-foreground">{titleCaseIdentifier(name)}</dt>
                <dd class="break-words">{typeof value === "object" && value !== null ? formatStructured(value) : String(value)}</dd>
              {/each}
            </dl>
          {:else}
            <p class="text-muted-foreground">No answer was recorded.</p>
          {/if}
        </div>
      {:else}
        <p class="text-muted-foreground">No prompts were captured.</p>
      {/each}
    </section>
  </div>
{/if}

<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import type { PromptRequest } from "../../lib/types";
  import ExecutionSectionCard from "./ExecutionSectionCard.svelte";
  import PromptAnswers from "./PromptAnswers.svelte";
  import { answeredPrompts } from "./prompt-banner-model";

  let { prompts }: { prompts: readonly PromptRequest[] } = $props();
  const answered = $derived(answeredPrompts(prompts));
</script>

{#if answered.length}
  <ExecutionSectionCard title="Prompts">
    <PromptAnswers {answered} />
  </ExecutionSectionCard>
{/if}

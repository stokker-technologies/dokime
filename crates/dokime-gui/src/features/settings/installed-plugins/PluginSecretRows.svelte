<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import Button from "../../../components/ui/Button.svelte";
  import SettingsRow from "../SettingsRow.svelte";
  import type { InstalledPluginDetail, SettingsEntry } from "./installed-plugin-contracts";

  let {
    detail,
    secrets,
    onAdd,
  }: {
    detail: InstalledPluginDetail;
    secrets: Extract<SettingsEntry, { kind: "secret" }>[];
    onAdd: (identifier: string) => void;
  } = $props();
</script>

{#each secrets as secret (secret.id)}
  {@const available = detail.secrets.find((entry) => entry.identifier === secret.id)?.available ?? false}
  <SettingsRow label={secret.title} description={secret.description ?? undefined}>
    <code class="text-xs">{secret.id}</code>
    <span>{secret.required ? "Required" : "Optional"} · {available ? "Available" : "Missing"}</span>
    {#if !available}
      <Button variant="outline" onclick={() => onAdd(secret.id)}>Add in Secret Storage</Button>
    {/if}
  </SettingsRow>
{/each}

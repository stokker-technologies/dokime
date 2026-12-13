<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import type { PagesGetResponse } from "@generated/host/model";
  import Button from "../../../components/ui/Button.svelte";
  import SettingsCard from "../SettingsCard.svelte";
  import SettingsRow from "../SettingsRow.svelte";
  import InstalledPluginSettingsForm from "./InstalledPluginSettingsForm.svelte";
  import type { InstalledPluginDetail, SettingsEntry, SettingValues } from "./installed-plugin-contracts";
  import PluginSecretRows from "./PluginSecretRows.svelte";

  let {
    page,
    detail,
    acting,
    onAct,
    onAddSecret,
    onSaveSettings,
  }: {
    page: Pick<PagesGetResponse, "page" | "statuses">;
    detail: InstalledPluginDetail;
    acting: string | null;
    onAct: (action: string) => void;
    onAddSecret: (identifier: string) => void;
    onSaveSettings: (values: SettingValues) => Promise<void>;
  } = $props();
  const contributions = $derived(detail.settings.contributions ?? []);
  const secretsOf = (identifiers: string[]) =>
    identifiers.flatMap((identifier) =>
      contributions.filter(
        (entry): entry is Extract<SettingsEntry, { kind: "secret" }> => entry.kind === "secret" && entry.id === identifier,
      ),
    );
</script>

<!-- A Plugin's Own Page: Each Section Shows Its Status Line, the Settings and Secrets It Names, and Its Buttons. -->
{#each page.page?.sections ?? [] as section, index (section.metadata?.identifier ?? index)}
  {@const status = page.statuses[index]}
  {@const secrets = secretsOf(section.secrets)}
  <SettingsCard title={section.metadata?.label} description={section.metadata?.description || undefined}>
    {#if status?.summary}
      <SettingsRow label="Status">
        <span role="status" class={status.attention ? "text-sm text-destructive" : "text-sm text-muted-foreground"}>{status.summary}</span>
      </SettingsRow>
    {/if}
    {#if section.settings.length}
      <InstalledPluginSettingsForm schema={detail.settings} values={detail.values} only={section.settings} onSubmit={onSaveSettings} />
    {/if}
    <PluginSecretRows {detail} {secrets} onAdd={onAddSecret} />
    {#if section.actions.length}
      <div class="flex flex-nowrap items-center gap-2 overflow-x-auto px-4 py-3">
        {#each section.actions as action (action.metadata?.identifier)}
          <Button
            variant="outline"
            title={action.metadata?.description || undefined}
            disabled={acting !== null}
            onclick={() => onAct(action.metadata?.identifier ?? "")}
            >{action.metadata?.label}</Button
          >
        {/each}
      </div>
    {/if}
  </SettingsCard>
{/each}

<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import type { ConnectedSession } from "../../../app/native-session/session";
  import Badge from "../../../components/ui/Badge.svelte";
  import { openWebLink } from "../../../lib/desktop-open";
  import { failureOf } from "../../../lib/notification-details";
  import { toast } from "../../../lib/notifications";
  import SettingsCard from "../SettingsCard.svelte";
  import SettingsRow from "../SettingsRow.svelte";
  import AddSecretDialog from "../sections/AddSecretDialog.svelte";
  import InstalledPluginSettingsForm from "./InstalledPluginSettingsForm.svelte";
  import {
    type InstalledPluginDetail,
    type InstalledPluginRuntimeKind,
    RUNTIME_LABELS,
    type SettingsEntry,
    type SettingValues,
  } from "./installed-plugin-contracts";
  import { actOnPluginPage, pluginPageOptions, pluginQueryKeys } from "./installed-plugin-queries";
  import PluginPage from "./PluginPage.svelte";
  import PluginSecretRows from "./PluginSecretRows.svelte";

  let {
    detail,
    session,
    onSaveSettings,
  }: {
    detail: InstalledPluginDetail;
    session: ConnectedSession;
    onSaveSettings: (pluginId: string, values: SettingValues) => Promise<void>;
  } = $props();
  const badge = "h-5 rounded px-2 text-xs font-medium";
  const runtimeClass: Record<InstalledPluginRuntimeKind, string> = { code: "border-info/30 bg-info/10 text-info" };
  const statuses: Record<string, { style: string; label: string }> = {
    registered: { style: "border-success/30 bg-success/10 text-success", label: "Registered" },
    disabled: { style: "text-muted-foreground", label: "Disabled" },
    failed: { style: "text-destructive", label: "Failed" },
    not_running: { style: "text-muted-foreground", label: "Not Running" },
    restarting: { style: "border-info/30 bg-info/10 text-info", label: "Restarting…" },
    restart_pending: { style: "text-muted-foreground", label: "Restart Pending" },
  };
  // A Sign-In Finishes Outside the App, So the Page Is Reread Until a Status Line Changes or the Wait Runs Out.
  const WAIT_MS = 10 * 60 * 1000;
  let adding = $state<string | null>(null);
  let acting = $state<string | null>(null);
  let waiting = $state<{ until: number; statuses: string } | null>(null);
  const runtime = $derived(detail.runtime as InstalledPluginRuntimeKind);
  const status = $derived(statuses[detail.status] ?? { style: "text-muted-foreground", label: detail.status });
  const secrets = $derived(
    detail.settings.contributions?.filter((entry): entry is Extract<SettingsEntry, { kind: "secret" }> => entry.kind === "secret") ?? [],
  );
  const page = createQuery(
    () => ({
      ...pluginPageOptions(session, detail.plugin_id),
      refetchInterval: () => (waiting && Date.now() < waiting.until ? 2000 : false),
    }),
    () => session.queryClient,
  );

  $effect(() => {
    const current = page.data ? JSON.stringify(page.data.statuses) : null;
    if (waiting && current !== null && (current !== waiting.statuses || Date.now() > waiting.until)) {
      waiting = null;
      void session.queryClient.invalidateQueries({ queryKey: pluginQueryKeys.detail(detail.plugin_id, session.identity.generation) });
    }
  });

  async function act(action: string) {
    acting = action;
    waiting = null;
    try {
      const reply = await actOnPluginPage(session, detail.plugin_id, action);
      if (reply.message) {
        toast.info(reply.message, { source: detail.label });
      }
      const opened = reply.openUrl ? await openWebLink(reply.openUrl) : false;
      await session.queryClient.invalidateQueries({ queryKey: pluginQueryKeys.detail(detail.plugin_id, session.identity.generation) });
      if (opened) {
        waiting = { until: Date.now() + WAIT_MS, statuses: JSON.stringify(page.data?.statuses ?? []) };
      }
    } catch (error) {
      toast.error(failureOf(error, "Action Failed"));
    } finally {
      acting = null;
    }
  }
</script>

<SettingsCard title={`${detail.label} v${detail.version}`}>
  <SettingsRow label="Status" error={detail.error ?? undefined}>
    <Badge class={`${badge} ${runtimeClass[runtime]}`} variant="secondary">{RUNTIME_LABELS[runtime]}</Badge>
    <Badge class={`${badge} ${status.style}`} variant="outline">{status.label}</Badge>
  </SettingsRow>
</SettingsCard>
{#if page.data?.page}
  <PluginPage
    page={page.data}
    {detail}
    {acting}
    onAct={(action) => void act(action)}
    onAddSecret={(identifier) => (adding = identifier)}
    onSaveSettings={(values) => onSaveSettings(detail.plugin_id, values)}
  />
{:else if !page.isPending}
  <SettingsCard title="Settings" description="Settings specific to this program.">
    <div id={`plugin-settings-${detail.plugin_id}`} class="divide-y scroll-mt-4">
      <InstalledPluginSettingsForm
        onSubmit={(values) => onSaveSettings(detail.plugin_id, values)}
        schema={detail.settings}
        values={detail.values}
      />
    </div>
  </SettingsCard>
  {#if secrets.length}
    <SettingsCard title="Required Secrets" description="The plugin reads each of these from Secret Storage. Add any that are missing.">
      <PluginSecretRows {detail} {secrets} onAdd={(identifier) => (adding = identifier)} />
    </SettingsCard>
  {/if}
{/if}
{#if adding !== null}
  <AddSecretDialog identifier={adding} {session} queryClient={session.queryClient} onClose={() => (adding = null)} />
{/if}

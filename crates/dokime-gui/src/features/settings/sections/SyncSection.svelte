<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { createMutation, createQuery, type QueryClient } from "@tanstack/svelte-query";
  import { SyncState } from "@generated/host/model";
  import type { ConnectedSession } from "@/app/native-session/session";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import Input from "@/components/ui/Input.svelte";
  import SelectField from "@/components/ui/SelectField.svelte";
  import { timestampIso } from "@/lib/api/native-values";
  import { failureOf } from "@/lib/notification-details";
  import { toast } from "@/lib/notifications";
  import { storeState } from "@/stores/store-state";
  import { hubStore } from "@/stores/hub-store";
  import { preferencesMutation, preferencesQuery } from "../application-preferences";
  import SettingsCard from "../SettingsCard.svelte";
  import SettingsRow from "../SettingsRow.svelte";

  let {
    session,
    advanced,
    queryClient,
  }: {
    session: ConnectedSession;
    advanced: boolean;
    queryClient: QueryClient;
  } = $props();

  const query = createQuery(
    () => preferencesQuery("backend", session),
    () => queryClient,
  );
  const save = createMutation(
    () => preferencesMutation("backend", session, queryClient),
    () => queryClient,
  );
  const status = storeState(hubStore, (state) => state.sync);
  const id = $props.id();
  const storeId = `${id}-store`;
  const intervalId = `${id}-interval`;
  const operatorId = `${id}-operator`;
  const machineId = `${id}-machine`;

  const settings = $derived(query.data?.settings.sync);
  const workstation = $derived(query.data?.settings.workstation);
  // A Selected Store Whose Plugin Went Away Stays Listed, So the Choice Never Silently Changes.
  const options = $derived.by(() => {
    const stores = (status()?.stores ?? []).map((store) => ({ value: store.plugin, label: store.label || "Shared Store" }));
    if (settings?.plugin && !stores.some((store) => store.value === settings.plugin)) {
      stores.push({ value: settings.plugin, label: "Unavailable Store" });
    }
    return [{ value: "", label: "Off" }, ...stores];
  });
  const summary = $derived.by(() => {
    const current = status();
    if (!settings?.plugin || !current) {
      return "Sealed executions stay on this backend.";
    }
    const synced = timestampIso(current.syncedAt);
    const moved = `${current.pushed} shared, ${current.pulled} imported since this backend started`;
    switch (current.state) {
      case SyncState.SYNCING:
        return "Syncing…";
      case SyncState.IDLE:
        return synced ? `Synced at ${new Date(synced).toLocaleTimeString()} · ${moved}` : moved;
      case SyncState.FAILED:
        return "The last sync failed; it retries on its interval.";
      default:
        return "Waiting for the first sync.";
    }
  });

  async function change(update: { sync?: { plugin: string; interval_ms: number }; workstation?: { operator: string; machine: string } }) {
    const previous = query.data;
    if (!previous || save.isPending) {
      return;
    }
    try {
      await save.mutateAsync({ previous, settings: { ...previous.settings, ...update } });
      toast.success("Settings Saved", { source: "Settings" });
    } catch (error) {
      toast.error(failureOf(error, "Settings Save Failed"));
    }
  }
</script>

<SettingsCard
  title="Sync"
  description="Share sealed executions with every tester through one shared store, and bring theirs here. Each execution shows who ran it and on which machine."
>
  {#if query.isPending}
    <p role="status" class="px-4 py-3 text-sm text-muted-foreground">Loading Settings…</p>
  {:else if query.error}
    <div class="grid gap-3 p-4 text-sm">
      <ErrorCard failure={failureOf(query.error, "Preferences Unavailable")} onRetry={() => void query.refetch()} />
    </div>
  {:else if settings && workstation}
    <SettingsRow label="Operator" description="Your name on the executions you run. Empty uses your sign-in name." for={operatorId}>
      <Input
        id={operatorId}
        aria-label="Operator"
        maxlength={80}
        value={workstation.operator}
        disabled={save.isPending}
        onchange={(event) => void change({ workstation: { ...workstation, operator: event.currentTarget.value.trim() } })}
      />
    </SettingsRow>
    <SettingsRow
      label="Machine"
      description="This computer's name on the executions it runs. Empty uses the computer name."
      for={machineId}
    >
      <Input
        id={machineId}
        aria-label="Machine"
        maxlength={80}
        value={workstation.machine}
        disabled={save.isPending}
        onchange={(event) => void change({ workstation: { ...workstation, machine: event.currentTarget.value.trim() } })}
      />
    </SettingsRow>
    <SettingsRow label="Shared Store" description={summary} for={storeId}>
      <SelectField
        id={storeId}
        label="Shared Store"
        class="w-full"
        value={settings.plugin}
        {options}
        disabled={save.isPending}
        onChange={(plugin) => void change({ sync: { ...settings, plugin } })}
      />
    </SettingsRow>
    {#if status()?.state === SyncState.FAILED && status()?.failure}
      <div class="px-4 py-3">
        <ErrorCard failure={failureOf(status()?.failure, "Sync Failed", "sync-failed")} />
      </div>
    {/if}
    {#if advanced}
      <SettingsRow label="Sync Interval" description="Delay between syncs while the backend runs." for={intervalId}>
        <div class="flex w-full items-center gap-2">
          <Input
            id={intervalId}
            aria-label="Sync Interval"
            class="text-right tabular-nums"
            type="number"
            min={1000}
            step={1000}
            value={settings.interval_ms}
            disabled={save.isPending}
            onchange={(event) => {
              const interval = event.currentTarget.valueAsNumber;
              if (Number.isInteger(interval) && interval >= 1000) {
                void change({ sync: { ...settings, interval_ms: interval } });
              }
            }}
          />
          <span class="text-xs text-muted-foreground">ms</span>
        </div>
      </SettingsRow>
    {/if}
  {/if}
</SettingsCard>

<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { createQuery, type QueryClient } from "@tanstack/svelte-query";
  import type { ConnectedSession } from "@/app/native-session/session";
  import ErrorCard from "@/components/ErrorCard.svelte";
  import Button from "@/components/ui/Button.svelte";
  import Input from "@/components/ui/Input.svelte";
  import Switch from "@/components/ui/Switch.svelte";
  import { readNativeListener, regenerateNativeCertificate, updateNativeListener } from "@/lib/api/native-remote";
  import { commands } from "@/lib/desktop/commands";
  import { failureOf } from "@/lib/notification-details";
  import { toast } from "@/lib/notifications";
  import { isTauriDesktop } from "@/lib/surface-environment";
  import SettingsCard from "../SettingsCard.svelte";
  import SettingsRow from "../SettingsRow.svelte";
  import FirewallNotice from "./FirewallNotice.svelte";
  import { commitListener, listenerRunning, type ListenerChange, type ListenerStatus } from "./remote-listener";

  let {
    session,
    advanced,
    label,
    queryClient,
  }: {
    session: ConnectedSession | null;
    advanced: boolean;
    label: string;
    queryClient: QueryClient;
  } = $props();

  const canManage = $derived(
    isTauriDesktop() && session?.snapshot.connection.backend?.methods.includes("/dokime.host.v1.access.Listener/Get"),
  );
  const queryKey = $derived(["settings", "remote", session?.identity.generation ?? "offline"] as const);
  const query = createQuery(
    () => ({
      queryKey,
      queryFn: () => {
        if (!session) throw new Error("Connect to a host to read its remote access settings.");
        return readNativeListener(session.identity);
      },
      enabled: Boolean(canManage && session),
      retry: false,
    }),
    () => queryClient,
  );
  let busy = $state(false);
  let addressError = $state<string>();
  const disabled = $derived(busy);

  function publish(updated: ListenerStatus, owner: ConnectedSession, key: readonly unknown[]) {
    assertCurrent(owner);
    owner.queryClient.setQueryData<ListenerStatus>(key, updated);
    return updated;
  }

  function fail(title: string, description: string, error?: unknown) {
    toast.error(failureOf(error, title), { description });
    void queryClient.invalidateQueries({ queryKey });
  }

  function assertCurrent(owner: ConnectedSession) {
    if (!owner.identity.isCurrent()) {
      throw new Error("Backend connection changed. Reconnect to check the remote settings.");
    }
  }

  async function run(work: (owner: ConnectedSession, key: readonly unknown[]) => Promise<void>) {
    if (disabled || !session) {
      return;
    }
    const owner = session;
    const key = queryKey;
    busy = true;
    try {
      await work(owner, key);
    } finally {
      busy = false;
    }
  }

  async function apply(change: ListenerChange) {
    const status = query.data;
    if (!status?.settings) {
      return;
    }
    await run(async (owner, key) => {
      await commitListener({
        status,
        change,
        send: async (request) => publish(await updateNativeListener(owner.identity, status, request), owner, key),
        fail: (description, error) => fail("Remote Access Change Failed", description, error),
      });
    });
  }

  function applyAddress(value: string) {
    const address = value.trim();
    const port = Number(address.slice(address.lastIndexOf(":") + 1));
    if (!/^.+:\d+$/.test(address) || port < 1 || port > 65535) {
      addressError = "Enter a host and port from 1 to 65535.";
      return;
    }
    addressError = undefined;
    if (address !== query.data?.settings.address) {
      void apply({ address });
    }
  }

  function applyNames(value: string) {
    const certificateNames = value.split(/[\s,]+/).filter(Boolean);
    if (certificateNames.join(",") !== query.data?.settings.certificateNames.join(",")) {
      void apply({ certificateNames });
    }
  }

  async function regenerate() {
    await run(async (owner, key) => {
      try {
        publish(await regenerateNativeCertificate(owner.identity), owner, key);
      } catch (error: unknown) {
        fail("Certificate Generation Failed", failureOf(error, "Settings Operation Failed").message, error);
      }
    });
  }

  async function createPairing() {
    await run(async (owner, key) => {
      try {
        const path = await commands.desktopPairingCreate();
        assertCurrent(owner);
        if (path !== null) {
          toast.success("Remote Access File Saved", { description: path });
          void owner.queryClient.invalidateQueries({ queryKey: key });
        }
      } catch (error: unknown) {
        fail("Remote Access File Not Saved", failureOf(error, "Settings Operation Failed").message, error);
      }
    });
  }
</script>

{#if !canManage || !session}
  <SettingsCard title="Remote Access">
    <SettingsRow label="Host Settings">
      <p class="text-sm text-muted-foreground">Open Remote Access in the host's connected desktop session to configure its listener.</p>
    </SettingsRow>
  </SettingsCard>
{:else}
  {#if query.isPending}
    <SettingsCard title="Remote Access">
      <SettingsRow label="Remote Settings">
        <p role="status" class="text-sm text-muted-foreground">Loading remote settings…</p>
      </SettingsRow>
    </SettingsCard>
  {:else if query.error || !query.data?.settings}
    <SettingsCard title="Remote Access">
      <SettingsRow label="Remote Settings">
        <ErrorCard
          failure={failureOf(query.error ?? "Reload to read the host's applied listener settings.", "Remote Settings Unavailable")}
          onRetry={() => void query.refetch()}
        />
      </SettingsRow>
    </SettingsCard>
  {:else}
    {@const status = query.data}
    {#if session.snapshot.ownership === "owned_local"}
      <FirewallNotice
        generation={session.identity.generation}
        listenerAddress={status.listeningAddress}
        enabled={status.settings.enabled}
        {label}
        {queryClient}
      />
    {/if}
    <SettingsCard title="Listener">
      {#snippet footer()}
        <Button variant="outline" {disabled} onclick={() => apply({})}>Restart Listener</Button>
      {/snippet}
      <SettingsRow label="Listener Enabled" description="Allow paired remote clients over TLS." for="remote-enabled">
        <Switch
          id="remote-enabled"
          aria-label="Listener Enabled"
          {disabled}
          checked={status.settings.enabled}
          onCheckedChange={(enabled) => apply({ enabled })}
        />
      </SettingsRow>
      <SettingsRow
        label="Listener Address"
        description="Host and port to bind, for example 0.0.0.0:8765."
        for="remote-address"
        error={addressError}
      >
        <Input
          id="remote-address"
          aria-label="Listener Address"
          aria-invalid={Boolean(addressError)}
          {disabled}
          value={status.settings.address}
          onchange={(event) => applyAddress(event.currentTarget.value)}
        />
      </SettingsRow>
      {#if advanced}
        <SettingsRow
          label="Certificate Names"
          description="DNS names or IP addresses separated by commas. Regenerate the certificate to apply."
          for="remote-names"
        >
          <Input
            id="remote-names"
            aria-label="Certificate Names"
            {disabled}
            value={status.settings.certificateNames.join(", ")}
            onchange={(event) => applyNames(event.currentTarget.value)}
          />
        </SettingsRow>
      {/if}
      <SettingsRow label="Status" error={status.error}>
        <span role="status">{listenerRunning(status) ? status.listeningAddress : "Stopped"}</span>
      </SettingsRow>
    </SettingsCard>
    {#if advanced}
      <SettingsCard title="Certificate">
        <SettingsRow
          label="Certificate Identity"
          description="Replacing the self-signed certificate requires exporting and importing a new pairing file."
        >
          <Button variant="outline" {disabled} onclick={regenerate}>Regenerate Certificate</Button>
        </SettingsRow>
      </SettingsCard>
    {/if}
    <SettingsCard
      title="Remote Access Files"
      description="Anyone with the file has full control. Keep pairing files private; each export creates a separate client credential."
    >
      <div class="grid gap-3 p-4">
        <p class="text-sm text-muted-foreground">
          Endpoints are detected automatically. Loopback addresses (127.0.0.1, ::1) work on the same PC only.
        </p>
        <ul aria-label="Export Endpoints" class="grid gap-1 text-sm">
          {#each status.endpoints as endpoint (endpoint.address)}
            <li>
              <span class="font-mono">{endpoint.address}</span>
              {#if endpoint.adapterName}
                <span class="text-muted-foreground"> — {endpoint.adapterName}</span>
              {/if}
            </li>
          {/each}
        </ul>
        <Button {disabled} onclick={createPairing}>Export Remote Access</Button>
      </div>
    </SettingsCard>
  {/if}
{/if}

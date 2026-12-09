<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import RecordTimeline from "../../components/document/RecordTimeline.svelte";
  import ErrorCard from "../../components/ErrorCard.svelte";
  import type { NotificationFailure } from "../../lib/notification-details";
  import type { HubRecord } from "../../lib/types";
  import ExecutionSectionCard from "./ExecutionSectionCard.svelte";

  let {
    live,
    records,
    total,
    failure = null,
  }: { live: boolean; records: HubRecord[]; total?: number; failure?: NotificationFailure | null } = $props();
</script>

<ExecutionSectionCard empty={records.length || failure ? null : "No records yet."} title="Records">
  {#if failure}
    <ErrorCard {failure} />
  {/if}
  {#if records.length}
    <RecordTimeline {live} {records} {total} />
  {/if}
</ExecutionSectionCard>

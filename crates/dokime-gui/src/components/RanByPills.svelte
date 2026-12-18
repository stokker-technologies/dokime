<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { Monitor, User } from "@lucide/svelte";
  import Badge from "./ui/Badge.svelte";

  /** Who ran an execution and on which machine, as every tester's Dokime recorded them. */
  let { operator, machine }: { operator?: string | null; machine?: string | null } = $props();
</script>

{#if operator}
  <Badge variant="outline" title="Operator"><User />{operator}</Badge>
{/if}
{#if machine}
  <Badge variant="outline" title="Machine"><Monitor />{machine}</Badge>
{/if}

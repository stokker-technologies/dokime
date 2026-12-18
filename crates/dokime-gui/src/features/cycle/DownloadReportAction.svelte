<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { Download } from "@lucide/svelte";
  import Button from "../../components/ui/Button.svelte";
  import type { downloadNativeReport } from "../../lib/api/native-reports";
  import { failureOf } from "../../lib/notification-details";
  import { toast } from "../../lib/notifications";
  import { reportDownloadState } from "./cycle-workspace-model";

  let {
    mutation,
    executionId,
    label,
    sealed,
  }: {
    mutation: {
      isPending: boolean;
      mutateAsync: (subject: { executionId: string | null; label: string }) => ReturnType<typeof downloadNativeReport>;
    };
    executionId: string | null;
    label: string;
    sealed: boolean;
  } = $props();
  const delivery = $derived(reportDownloadState(mutation.isPending, sealed));

  async function save() {
    if (delivery.disabled) {
      return;
    }
    try {
      const saved = await mutation.mutateAsync({ executionId, label });
      if (saved) {
        toast.success("Report Saved");
        if (saved.openFailure) {
          toast.error(saved.openFailure);
        }
      }
    } catch (error: unknown) {
      toast.error(failureOf(error, "The Report Could Not Be Saved"));
    }
  }
</script>

<Button class="h-[var(--bar-control-height)] px-3" disabled={delivery.disabled} onclick={save} title={delivery.title} variant="outline">
  <Download data-icon="inline-start" />
  {mutation.isPending ? "Saving Report…" : delivery.label}
</Button>

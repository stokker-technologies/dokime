<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { createMutation } from "@tanstack/svelte-query";
  import { FileUp } from "@lucide/svelte";
  import type { ConnectedSession } from "../app/native-session/session";
  import { failureOf } from "../lib/notification-details";
  import { toast } from "../lib/notifications";
  import { operatorArtifactUploadOptions } from "./artifact-upload-mutation";
  import Button from "./ui/Button.svelte";

  // Attaches Operator Files to the Execution the Page Shows.
  let { session, cycleId, executionId }: { session: ConnectedSession; cycleId: string; executionId: string } = $props();
  const upload = createMutation(
    () => operatorArtifactUploadOptions(session),
    () => session.queryClient,
  );
  let input = $state<HTMLInputElement>();

  async function attach(files: FileList | null) {
    for (const file of files ?? []) {
      try {
        await upload.mutateAsync({
          file,
          filename: file.name,
          mediaType: file.type || "application/octet-stream",
          scope: { cycleId, executionId },
        });
      } catch (error) {
        toast.error(failureOf(error, "Upload Artifact Failed"));
      }
    }
    if (input) input.value = "";
  }
</script>

<input bind:this={input} class="hidden" multiple onchange={(event) => attach(event.currentTarget.files)} type="file">
<Button disabled={upload.isPending} onclick={() => input?.click()} size="sm" type="button" variant="outline">
  <FileUp data-icon="inline-start" />
  {upload.isPending ? "Uploading" : "Upload"}
</Button>

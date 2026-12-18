<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import CycleEvidenceView from "../features/cycle/CycleEvidenceView.svelte";
  import {
    buildCycleCases,
    buildCycleExecutionRows,
    isUnstartedExecution,
    sealedCaseCount,
    selectedCycleRow,
    type CycleSelection,
  } from "../features/cycle/cycle-workspace-model";
  import { evidencePaneState } from "../features/cycle/document-query-model";
  import { createDocumentSurface } from "../features/cycle/document-surface.svelte";
  import ExecutionSectionsView from "../features/cycle/ExecutionSectionsView.svelte";
  import NodeSummary from "../features/cycle/NodeSummary.svelte";
  import type { CycleSnapshotSource } from "../features/cycle/snapshot-source";
  import { reportOutcome } from "./native-report";

  let { selection, source }: { source: CycleSnapshotSource; selection: CycleSelection } = $props();
  const plan = $derived(source.plan);
  const cases = $derived(plan ? buildCycleCases(plan) : []);
  const row = $derived(selectedCycleRow(buildCycleExecutionRows(cases, source.executions), selection));
  const started = $derived(row?.execution && !isUnstartedExecution(row.execution.status) ? row.execution : null);
  const executionId = $derived(started?.test_execution_id ?? null);
  const document = $derived(row && !started ? null : source.document(executionId));
  const surface = createDocumentSurface(
    {
      get document() {
        return document;
      },
      get execution() {
        return started;
      },
      live: false,
      get snapshot() {
        return source.runtimeShell;
      },
      get scope() {
        const cycleId = plan?.test_cycle.test_cycle_id;
        return executionId ? { cycleId, executionId } : row ? { cycleId, caseId: row.case.caseId } : { cycleId };
      },
      get parameters() {
        return { case: row?.case.testCase?.parameters, execution: started?.parameters };
      },
      get noteElapsedStart() {
        return started?.started_at ?? plan?.test_cycle.started_at;
      },
      get traceabilityExportName() {
        return plan && row ? { cycleLabel: plan.test_cycle.title, executionOrdinal: row.ordinal } : null;
      },
    },
    {
      get artifacts() {
        return source.executionArtifacts(executionId);
      },
      get notes() {
        return source.notes;
      },
      get health() {
        return source.health;
      },
      get records() {
        return source.records;
      },
      get traceability() {
        return source.traceability(executionId);
      },
      get plotStates() {
        return source.plotStates(executionId);
      },
    },
  );
  const pane = $derived(evidencePaneState({ hasDocument: document !== null, error: null, failureReason: null, pending: false }));
</script>

{#if !plan}
  <div class="grid justify-items-center gap-3 px-4 py-16 text-center">
    <h1 class="font-heading text-lg font-semibold">Cycle Not Found</h1>
    <p class="max-w-prose text-sm text-muted-foreground">
      This cycle is no longer loaded. A sealed cycle leaves the runtime when the next one starts; History keeps it.
    </p>
  </div>
{:else if row}
  <ExecutionSectionsView
    {plan}
    {row}
    live={false}
    titlePrefix={`Execution ${row.ordinal} · `}
    label={row.case.label}
    onRename={null}
    {started}
    {surface}
    {pane}
  />
{:else}
  <CycleEvidenceView {surface} {pane}>
    {#snippet lead()}
      <NodeSummary
        live={false}
        onRename={null}
        progress={`${sealedCaseCount(cases)} of ${cases.length} cases sealed`}
        status={reportOutcome(source)}
        subject="Cycle"
        title={plan.test_cycle.title}
      />
    {/snippet}
  </CycleEvidenceView>
{/if}

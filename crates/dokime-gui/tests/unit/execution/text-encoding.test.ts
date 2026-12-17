// @vitest-environment happy-dom
// Dokime — SPDX-License-Identifier: Apache-2.0
import { describe, expect, it, onTestFinished, vi } from "vitest";

// "Größe" in Windows-1252: valid Western text, invalid UTF-8.
const WESTERN = Uint8Array.from([0x47, 0x72, 0xf6, 0xdf, 0x65]);

vi.mock("@/lib/api/native-content", () => ({
  followNativeArtifact: vi.fn(),
  openNativeArtifactWindows: vi.fn(async () => ({})),
}));
vi.mock("@/lib/artifact-paging", async (original) => ({
  ...(await original<typeof import("@/lib/artifact-paging")>()),
  pageArtifact: vi.fn(async () => ({
    data: WESTERN,
    startOffset: 0,
    nextOffset: WESTERN.length,
    observedSizeBytes: WESTERN.length,
    stop: "complete",
  })),
}));

describe("Text File Encoding", () => {
  it("opens every artifact row as text and keeps the default app one click away", async () => {
    const { render } = await import("@testing-library/svelte");
    const { default: ArtifactTreeView } = await import("@/components/ArtifactTreeView.svelte");
    const onPreview = vi.fn();
    const view = render(ArtifactTreeView, {
      props: {
        artifacts: [{ artifact_id: "fw", label: "Firmware", path: "firmware.bin", media_type: "application/octet-stream", size_bytes: 4 }],
        emptyMessage: "Empty",
        actions: { open: vi.fn(async () => true), download: vi.fn(async () => true) },
        onPreview,
      },
    });
    onTestFinished(() => view.unmount());
    view.getByRole("button", { name: /firmware\.bin/u }).click();
    expect(onPreview).toHaveBeenCalledOnce();
    expect(view.getByRole("button", { name: "Open Firmware in Default App" })).toBeTruthy();
  });

  it("decodes with the chosen encoding", async () => {
    Element.prototype.scrollIntoView = vi.fn();
    const { fireEvent, render, waitFor } = await import("@testing-library/svelte");
    const { default: TextArtifactViewer } = await import("@/components/TextArtifactViewer.svelte");
    const view = render(TextArtifactViewer, {
      props: {
        session: { identity: {} } as never,
        artifact: {
          artifact_id: "sizes",
          label: "Sizes",
          path: "sizes.dat",
          size_bytes: WESTERN.length,
          href: "",
          downloadHref: "",
        } as never,
        open: true,
        onOpenChange: () => undefined,
      },
    });
    onTestFinished(() => view.unmount());
    const pane = () => view.getByTestId("text-artifact-code-pane").textContent ?? "";
    await waitFor(() => expect(view.getByTestId("text-artifact-status").textContent).toContain("Finished"));
    expect(pane()).toContain("Gr\uFFFD\uFFFDe");

    await fireEvent.pointerDown(view.getByRole("combobox", { name: "Encoding" }), { button: 0, pointerType: "mouse" });
    await fireEvent.pointerUp(await view.findByRole("option", { name: "Western (Windows-1252)" }));
    await waitFor(() => expect(pane()).toContain("Größe"));
  });
});

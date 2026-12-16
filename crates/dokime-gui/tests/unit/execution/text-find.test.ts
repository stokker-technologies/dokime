// @vitest-environment happy-dom
// Dokime — SPDX-License-Identifier: Apache-2.0
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { findTextMatches, highlightTextLine, markTextTokens } from "@/lib/artifact-text";

const LOG = ["<COM2>01 4D 00", "no hit", "<com2>4d 4D"].join("\n");

vi.mock("@/lib/api/native-content", () => ({
  followNativeArtifact: vi.fn(),
  openNativeArtifactWindows: vi.fn(async () => ({})),
}));
vi.mock("@/lib/artifact-paging", async (original) => ({
  ...(await original<typeof import("@/lib/artifact-paging")>()),
  pageArtifact: vi.fn(async () => {
    const data = new TextEncoder().encode(LOG);
    return { data, startOffset: 0, nextOffset: data.length, observedSizeBytes: data.length, stop: "complete" };
  }),
}));

describe("Text File Find", () => {
  it("finds every occurrence in reading order", () => {
    const lines = LOG.split("\n");
    expect(findTextMatches(lines, "4D", true)).toEqual([
      { line: 0, start: 9, end: 11 },
      { line: 2, start: 9, end: 11 },
    ]);
    expect(findTextMatches(lines, "4D", false)).toHaveLength(3);
    expect(findTextMatches(lines, "", false)).toEqual([]);
  });

  it("treats the query as literal text", () => {
    expect(findTextMatches(["a.b axb (x) [y] $z"], ".", true)).toEqual([{ line: 0, start: 1, end: 2 }]);
    expect(findTextMatches(["a.b axb (x) [y] $z"], "(x) [y] $", true)).toEqual([{ line: 0, start: 8, end: 17 }]);
  });

  it("splits highlighted tokens at find ranges", () => {
    const line = "level=INFO done";
    const marked = markTextTokens(highlightTextLine(line, "log"), [
      { start: 4, end: 8, mark: "match" },
      { start: 11, end: 15, mark: "active" },
    ]);
    expect(marked.map((token) => token.text).join("")).toBe(line);
    expect(marked.filter((token) => token.mark === "match").map((token) => token.text)).toEqual(["l", "=", "IN"]);
    expect(marked.filter((token) => token.mark === "active").map((token) => token.text)).toEqual(["done"]);
    expect(markTextTokens([{ kind: "plain", text: "abc" }], [])).toEqual([{ kind: "plain", text: "abc", mark: "none" }]);
  });

  it("steps through matches in the viewer", async () => {
    Element.prototype.scrollIntoView = vi.fn();
    const { fireEvent, render, waitFor } = await import("@testing-library/svelte");
    const { default: TextArtifactViewer } = await import("@/components/TextArtifactViewer.svelte");
    const view = render(TextArtifactViewer, {
      props: {
        session: { identity: {} } as never,
        artifact: { artifact_id: "log", label: "Port Log", path: "port.log", size_bytes: LOG.length, href: "", downloadHref: "" } as never,
        open: true,
        onOpenChange: () => undefined,
      },
    });
    onTestFinished(() => view.unmount());
    await waitFor(() => expect(view.getByTestId("text-artifact-status").textContent).toContain("Finished"));
    const find = view.getByTestId("text-artifact-find") as HTMLInputElement;
    const count = () => view.getByTestId("text-artifact-find-count").textContent?.trim();
    const active = () => document.querySelector('[data-find-mark="active"]');

    await fireEvent.input(find, { target: { value: "com2" } });
    expect(count()).toBe("1 of 2");
    expect(document.querySelectorAll("[data-find-mark]")).toHaveLength(2);
    await fireEvent.keyDown(find, { key: "Enter" });
    expect(count()).toBe("2 of 2");
    expect(active()?.textContent).toBe("com2");
    await fireEvent.keyDown(find, { key: "Enter" });
    expect(count()).toBe("1 of 2");
    await fireEvent.keyDown(find, { key: "Enter", shiftKey: true });
    expect(count()).toBe("2 of 2");

    await fireEvent.click(view.getByRole("button", { name: "Match Case" }));
    expect(count()).toBe("1 of 1");
    expect(active()?.textContent).toBe("com2");
    await fireEvent.input(find, { target: { value: "COM3" } });
    expect(count()).toBe("No Matches");
    await fireEvent.input(find, { target: { value: "COM2" } });
    expect(count()).toBe("1 of 1");
    expect(active()?.textContent).toBe("COM2");
    expect(Element.prototype.scrollIntoView).toHaveBeenCalled();
  });
});

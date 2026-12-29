// `fireEvent` stays for drop, dragOver and dragLeave only: user-event 14 has no drag-drop API.
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import {
  IDLE_SCAN,
  IDLE_TRANSCRIPTION,
  OVERSCAN,
  ROW_HEIGHT,
  QueuePanel,
  confidencePercent,
  decisionLabel,
  durationLabel,
  emptyText,
  visibleRange,
  type QueuePanelProps,
} from "./Queue.tsx";
import type { ReviewRow } from "../lib/queue.ts";
import type { Prediction } from "../lib/schema.ts";

function prediction(overrides: Partial<Prediction> = {}): Prediction {
  return {
    cat_id: "DOORCreak",
    category: "DOORS",
    subcategory: "Creak",
    cat_short: "DOORCreak",
    category_full: "Doors",
    confidence: 0.5,
    decision: "confident",
    filename: "DOORCreak_Door Creak_NONE_NONE",
    ...overrides,
  };
}

function row(overrides: Partial<ReviewRow> = {}): ReviewRow {
  return {
    id: "/tmp/a.wav",
    fileName: "a.wav",
    transcript: "door creak",
    slate: null,
    prediction: prediction(),
    override: null,
    status: "ready",
    error: null,
    durationSeconds: null,
    ...overrides,
  };
}

/** Render the panel with every prop a test does not care about filled in. */
function renderQueue(overrides: Partial<QueuePanelProps> = {}): void {
  render(
    <QueuePanel
      rows={[]}
      filter="all"
      selectedId={null}
      onFilterChange={vi.fn()}
      onSelect={vi.fn()}
      onDropFiles={vi.fn()}
      scan={IDLE_SCAN}
      onScan={vi.fn()}
      onRecursiveChange={vi.fn()}
      transcription={IDLE_TRANSCRIPTION}
      onTranscribe={vi.fn()}
      onCancelTranscribe={vi.fn()}
      onRetryFailed={vi.fn()}
      isPredicting={false}
      onPredict={vi.fn()}
      {...overrides}
    />,
  );
}

describe("visibleRange", () => {
  it("renders the first window at the top", () => {
    expect(visibleRange(100, 0, 340)).toEqual({ start: 0, end: 16, offset: 0 });
  });

  it("moves the window with the scroll position", () => {
    const range = visibleRange(100, 340, 340);
    expect(range.start).toBe(10 - OVERSCAN);
    expect(range.offset).toBe(range.start * ROW_HEIGHT);
  });

  it("clamps the end to the row count", () => {
    expect(visibleRange(5, 0, 340).end).toBe(5);
  });

  it("returns an empty range for no rows", () => {
    expect(visibleRange(0, 0, 340)).toEqual({ start: 0, end: 0, offset: 0 });
  });

  it("clamps a scroll position past the end", () => {
    const range = visibleRange(10, 100000, 340);
    expect(range.start).toBe(10);
    expect(range.end).toBe(10);
  });

  it("never returns a negative start", () => {
    expect(visibleRange(10, -50, 340).start).toBe(0);
  });

  it("rejects a non-positive row height", () => {
    expect(() => visibleRange(10, 0, 340, 0)).toThrow(RangeError);
  });

  it("honours a custom overscan", () => {
    expect(visibleRange(100, 340, 340, ROW_HEIGHT, 0).start).toBe(10);
  });
});

describe("decisionLabel", () => {
  it("labels a confident row", () => {
    expect(decisionLabel(row())).toBe("confident");
  });

  it("labels a category fallback", () => {
    expect(decisionLabel(row({ prediction: prediction({ decision: "category_fallback" }) }))).toBe("category");
  });

  it("labels an unknown row", () => {
    expect(decisionLabel(row({ prediction: prediction({ decision: "unknown" }) }))).toBe("unknown");
  });

  it("labels an overridden row", () => {
    expect(decisionLabel(row({ override: "DOORSlid" }))).toBe("overridden");
  });

  it("falls back to the status before a prediction exists", () => {
    expect(decisionLabel(row({ prediction: null, status: "transcribing" }))).toBe("transcribing");
  });
});

describe("confidencePercent", () => {
  it("rounds to a whole percentage", () => {
    expect(confidencePercent(row({ prediction: prediction({ confidence: 0.965 }) }))).toBe("97%");
  });

  it("shows 100% for an override", () => {
    expect(confidencePercent(row({ override: "DOORSlid" }))).toBe("100%");
  });

  it("shows 0% without a prediction", () => {
    expect(confidencePercent(row({ prediction: null }))).toBe("0%");
  });
});

describe("durationLabel", () => {
  it("shows a probed length in seconds", () => {
    expect(durationLabel(1.54)).toBe("1.5s");
  });

  it("shows an em dash without a length", () => {
    expect(durationLabel(null)).toBe("—");
  });
});

describe("emptyText", () => {
  it("says an empty folder holds no audio", () => {
    expect(emptyText(0, true)).toBe("That folder has no audio files.");
  });

  it("names the skipped paths when a scan found no files but skipped some", () => {
    expect(emptyText(0, true, 1, 0)).toBe("No audio files in this folder. 1 skipped.");
  });

  it("names both the skipped and the unreadable paths", () => {
    expect(emptyText(0, true, 2, 3)).toBe(
      "No audio files in this folder. 2 skipped and 3 unreadable.",
    );
  });

  it("says nothing has been added yet", () => {
    expect(emptyText(0, false)).toBe("No recordings yet. Drop files or scan a folder.");
  });

  it("says the filter matches nothing", () => {
    expect(emptyText(2, false)).toBe("No rows match this filter.");
  });
});

describe("QueuePanel", () => {
  const rows = [
    row({ id: "1", fileName: "a.wav" }),
    row({ id: "2", fileName: "b.wav", prediction: prediction({ decision: "unknown" }) }),
  ];

  it("renders a row per file", () => {
    renderQueue({ rows });
    expect(screen.getByText("a.wav")).toBeInTheDocument();
    expect(screen.getByText("b.wav")).toBeInTheDocument();
  });

  it("shows the count on every chip", () => {
    renderQueue({ rows });
    expect(screen.getByRole("button", { name: /All/ })).toHaveTextContent("2");
    expect(screen.getByRole("button", { name: /Unknown/ })).toHaveTextContent("1");
  });

  it("marks the active chip", () => {
    renderQueue({ rows, filter: "unknown" });
    expect(screen.getByRole("button", { name: /Unknown/ })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: /All/ })).toHaveAttribute("aria-pressed", "false");
  });

  it("calls onFilterChange when a chip is clicked", async () => {
    const user = userEvent.setup();
    const onFilterChange = vi.fn();
    renderQueue({ rows, onFilterChange });
    await user.click(screen.getByRole("button", { name: /Unknown/ }));
    expect(onFilterChange).toHaveBeenCalledWith("unknown");
  });

  it("calls onSelect when a row is clicked", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    renderQueue({ rows, onSelect });
    await user.click(screen.getByText("b.wav"));
    expect(onSelect).toHaveBeenCalledWith("2");
  });

  it("marks the selected row", () => {
    renderQueue({ rows, selectedId: "2" });
    expect(screen.getByText("b.wav").closest("button")).toHaveAttribute("aria-current", "true");
  });

  it("shows a placeholder when the filter matches nothing", () => {
    renderQueue({ rows, filter: "failed" });
    expect(screen.getByText("No rows match this filter.")).toBeInTheDocument();
  });

  it("shows a duration only on the rows that have one", () => {
    renderQueue({
      rows: [row({ id: "1", durationSeconds: 2.25 }), row({ id: "2", fileName: "b.wav" })],
    });
    expect(screen.getByText("2.3s")).toBeInTheDocument();
    expect(screen.getByText("—")).toBeInTheDocument();
  });

  it("calls onDropFiles with the dropped names", () => {
    const onDropFiles = vi.fn();
    renderQueue({ rows, onDropFiles });
    const zone = screen.getByTestId("drop-zone");
    const file = new File(["x"], "dropped.wav", { type: "audio/wav" });
    fireEvent.drop(zone, { dataTransfer: { files: [file] } });
    expect(onDropFiles).toHaveBeenCalledWith(["dropped.wav"]);
  });

  it("does not call onDropFiles for an empty drop", () => {
    const onDropFiles = vi.fn();
    renderQueue({ rows, onDropFiles });
    fireEvent.drop(screen.getByTestId("drop-zone"), { dataTransfer: { files: [] } });
    expect(onDropFiles).not.toHaveBeenCalled();
  });

  it("marks the drop zone while dragging over it", () => {
    renderQueue({ rows });
    const zone = screen.getByTestId("drop-zone");
    fireEvent.dragOver(zone);
    expect(zone.className).toContain("queue__drop--active");
    fireEvent.dragLeave(zone);
    expect(zone.className).not.toContain("queue__drop--active");
  });

  it("renders only the visible window for a long queue", () => {
    const many = Array.from({ length: 200 }, (_, index) =>
      row({ id: String(index), fileName: `file-${index}.wav` }),
    );
    renderQueue({ rows: many });
    expect(screen.queryByText("file-199.wav")).not.toBeInTheDocument();
    expect(screen.getByText("file-0.wav")).toBeInTheDocument();
  });

  it("calls onScan when the scan button is pressed", async () => {
    const user = userEvent.setup();
    const onScan = vi.fn();
    renderQueue({ onScan });
    await user.click(screen.getByRole("button", { name: "Scan folder" }));
    expect(onScan).toHaveBeenCalledOnce();
  });

  it("shows the busy state and blocks a second scan while one runs", () => {
    renderQueue({ scan: { ...IDLE_SCAN, isScanning: true } });
    expect(screen.getByRole("button", { name: "Scanning..." })).toBeDisabled();
  });

  it("calls onRecursiveChange with the toggle's new value", async () => {
    const user = userEvent.setup();
    const onRecursiveChange = vi.fn();
    renderQueue({ onRecursiveChange });
    await user.click(screen.getByRole("checkbox", { name: "Include subfolders" }));
    expect(onRecursiveChange).toHaveBeenCalledWith(false);
  });

  it("shows the scan error in the queue area", () => {
    renderQueue({ scan: { ...IDLE_SCAN, error: "status: engine returned 500 for POST /scan" } });
    expect(screen.getByRole("alert")).toHaveTextContent(
      "status: engine returned 500 for POST /scan",
    );
  });

  it("shows the skipped and unreadable counts", () => {
    renderQueue({ scan: { ...IDLE_SCAN, skipped: 3, unreadable: 1 } });
    expect(screen.getByText("3 skipped · 1 unreadable")).toBeInTheDocument();
  });

  it("hides the counts when nothing was skipped or unreadable", () => {
    renderQueue({ rows });
    expect(screen.queryByText(/skipped/)).not.toBeInTheDocument();
  });

  it("says an empty folder holds no audio", () => {
    renderQueue({ scan: { ...IDLE_SCAN, isEmpty: true } });
    expect(screen.getByText("That folder has no audio files.")).toBeInTheDocument();
  });

  it("calls onTranscribe when the transcribe button is pressed", async () => {
    const user = userEvent.setup();
    const onTranscribe = vi.fn();
    renderQueue({ rows: [row({ status: "pending", prediction: null })], onTranscribe });
    await user.click(screen.getByRole("button", { name: "Transcribe" }));
    expect(onTranscribe).toHaveBeenCalledOnce();
  });

  it("disables transcribe when nothing is pending", () => {
    renderQueue({ rows });
    expect(screen.getByRole("button", { name: "Transcribe" })).toBeDisabled();
  });

  it("disables transcribe while a run is in flight", () => {
    renderQueue({
      rows: [row({ status: "pending", prediction: null })],
      transcription: { isRunning: true, done: 0, total: 1 },
    });
    expect(screen.getByRole("button", { name: "Transcribe" })).toBeDisabled();
  });

  it("disables cancel unless a run is in flight", () => {
    renderQueue({ rows });
    expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
  });

  it("enables cancel while a run is in flight", () => {
    renderQueue({ rows, transcription: { isRunning: true, done: 0, total: 2 } });
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
  });

  it("shows progress as done over total", () => {
    renderQueue({ rows, transcription: { isRunning: true, done: 1, total: 2 } });
    expect(screen.getByText("1 / 2 transcribed")).toBeInTheDocument();
  });

  it("disables retry when no row failed", () => {
    renderQueue({ rows });
    expect(screen.getByRole("button", { name: "Retry failed" })).toBeDisabled();
  });

  it("gives each decision its own badge class", () => {
    renderQueue({
      rows: [
        row({ id: "1" }),
        row({ id: "2", prediction: prediction({ decision: "category_fallback" }) }),
        row({ id: "3", prediction: prediction({ decision: "unknown" }) }),
        row({ id: "4", override: "DOORSlid" }),
      ],
    });
    expect(screen.getByText("confident")).toHaveClass("row__badge--confident");
    expect(screen.getByText("category")).toHaveClass("row__badge--category");
    expect(screen.getByText("unknown")).toHaveClass("row__badge--unknown");
    expect(screen.getByText("overridden")).toHaveClass("row__badge--overridden");
    // jsdom cannot read the stylesheet, so the distinctness is pinned here: one badge class
    // per row, and a different one for each of the four labels.
    const badges = ["confident", "category", "unknown", "overridden"].map(
      (label) => screen.getByText(label).className,
    );
    expect(new Set(badges).size).toBe(4);
    for (const className of badges) {
      expect(className.match(/row__badge--/g)).toHaveLength(1);
    }
  });

  it("calls onRetryFailed when a row failed", async () => {
    const user = userEvent.setup();
    const onRetryFailed = vi.fn();
    renderQueue({
      rows: [row({ id: "1" }), row({ id: "2", fileName: "b.wav", status: "failed", error: "x" })],
      onRetryFailed,
    });
    await user.click(screen.getByRole("button", { name: "Retry failed" }));
    expect(onRetryFailed).toHaveBeenCalledOnce();
  });
});

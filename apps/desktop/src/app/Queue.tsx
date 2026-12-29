/**
 * The queue: the scan control, a drop zone, the filter chips and the virtualised row table.
 *
 * The table renders only the rows inside the scroll window plus a small overscan, so a
 * 200-file drop stays responsive. {@link visibleRange} is a pure function so the windowing
 * arithmetic is tested without a layout engine.
 */
import { useMemo, useRef, useState } from "react";

import {
  QUEUE_FILTERS,
  effectiveCatId,
  effectiveConfidence,
  effectiveDecision,
  filterCounts,
  filterLabel,
  filterRows,
  isOverridden,
  type QueueFilter,
  type ReviewRow,
} from "../lib/queue.ts";

/** The height of one row in pixels; the table assumes a fixed height to window it. */
export const ROW_HEIGHT = 34;

/** How many extra rows to render above and below the window. */
export const OVERSCAN = 6;

/** The slice of rows to render for a scroll position. */
export interface VisibleRange {
  /** First rendered index, inclusive. */
  readonly start: number;
  /** Last rendered index, exclusive. */
  readonly end: number;
  /** The offset the rendered block is translated by. */
  readonly offset: number;
}

/**
 * Compute the rendered window.
 *
 * `start` and `end` are clamped to the row count, so a scroll position past the end (which
 * happens for one frame after a filter shrinks the list) renders nothing rather than
 * throwing.
 */
export function visibleRange(
  count: number,
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number = ROW_HEIGHT,
  overscan: number = OVERSCAN,
): VisibleRange {
  if (rowHeight <= 0) {
    throw new RangeError(`row height must be positive, got ${rowHeight}`);
  }
  if (count <= 0) {
    return { start: 0, end: 0, offset: 0 };
  }
  const first = Math.floor(Math.max(0, scrollTop) / rowHeight);
  const visible = Math.ceil(Math.max(0, viewportHeight) / rowHeight);
  const start = Math.max(0, Math.min(count, first - overscan));
  const end = Math.max(start, Math.min(count, first + visible + overscan));
  return { start, end, offset: start * rowHeight };
}

/** The decision badge text. */
export function decisionLabel(row: ReviewRow): string {
  if (isOverridden(row)) {
    return "overridden";
  }
  const decision = effectiveDecision(row);
  if (decision === null) {
    return row.status;
  }
  switch (decision) {
    case "confident":
      return "confident";
    case "category_fallback":
      return "category";
    case "unknown":
      return "unknown";
  }
}

/** The confidence as a whole percentage. */
export function confidencePercent(row: ReviewRow): string {
  return `${Math.round(effectiveConfidence(row) * 100)}%`;
}

/** The duration cell text, or an em dash when the probe did not report a length. */
export function durationLabel(seconds: number | null): string {
  return seconds === null ? "—" : `${seconds.toFixed(1)}s`;
}

/**
 * The placeholder for an empty table.
 *
 * A filter that matches nothing and a folder that holds no audio are different answers to
 * the same empty table, so the wording names which one happened. A scan that skipped or could
 * not read paths is named too: a non-recursive scan of a folder whose audio lives in subfolders
 * reports no files and one skipped path, and "no audio files" would then be wrong.
 */
export function emptyText(
  rowCount: number,
  isEmptyScan: boolean,
  skipped = 0,
  unreadable = 0,
): string {
  if (rowCount > 0) {
    return "No rows match this filter.";
  }
  if (!isEmptyScan) {
    return "No recordings yet. Drop files or scan a folder.";
  }
  if (skipped > 0 || unreadable > 0) {
    const parts: string[] = [];
    if (skipped > 0) parts.push(`${skipped} skipped`);
    if (unreadable > 0) parts.push(`${unreadable} unreadable`);
    return `No audio files in this folder. ${parts.join(" and ")}.`;
  }
  return "That folder has no audio files.";
}

/** What the scan control shows while a scan runs and after one finishes. */
export interface ScanState {
  /** Whether a pick or a scan is in flight. */
  readonly isScanning: boolean;
  /** Whether the next scan descends into subfolders. */
  readonly isRecursive: boolean;
  /** The engine failure the last scan hit, or `null`. */
  readonly error: string | null;
  /** How many paths the last scan skipped. */
  readonly skipped: number;
  /** How many directories the last scan could not list. */
  readonly unreadable: number;
  /** Whether the last scan found a folder with no audio in it. */
  readonly isEmpty: boolean;
}

/** The scan control before anything has been scanned. */
export const IDLE_SCAN: ScanState = {
  isScanning: false,
  isRecursive: true,
  error: null,
  skipped: 0,
  unreadable: 0,
  isEmpty: false,
};

/** What the transcription controls show while a run is in flight and after one finishes. */
export interface TranscriptionState {
  /** Whether a run is in flight. */
  readonly isRunning: boolean;
  /** Rows past `pending`, from {@link transcriptionProgress}. */
  readonly done: number;
  /** Every row in the queue, from {@link transcriptionProgress}. */
  readonly total: number;
}

/** The transcription controls before anything has run. */
export const IDLE_TRANSCRIPTION: TranscriptionState = { isRunning: false, done: 0, total: 0 };

/**
 * Progress for the predict phase: a row counts as done once it is no longer `predicting`,
 * and only rows with a transcript count, because a row that failed transcription never
 * reaches the classifier.
 */
export function predictProgress(rows: readonly ReviewRow[]): { done: number; total: number } {
  const candidates = rows.filter((row) => row.transcript !== null);
  return {
    done: candidates.filter((row) => row.status !== "predicting").length,
    total: candidates.length,
  };
}

/** Props for {@link QueuePanel}. */
export interface QueuePanelProps {
  /** Every row, in queue order. */
  readonly rows: readonly ReviewRow[];
  /** The active filter chip. */
  readonly filter: QueueFilter;
  /** The selected row id, if any. */
  readonly selectedId: string | null;
  /** Called when a chip is chosen. */
  readonly onFilterChange: (filter: QueueFilter) => void;
  /** Called when a row is selected. */
  readonly onSelect: (id: string) => void;
  /** Called with the file names dropped onto the zone. */
  readonly onDropFiles: (names: readonly string[]) => void;
  /** The scan control's state. */
  readonly scan: ScanState;
  /** Called when the scan button is pressed. */
  readonly onScan: () => void;
  /** Called when the recursive toggle changes. */
  readonly onRecursiveChange: (recursive: boolean) => void;
  /** The transcription controls' state. */
  readonly transcription: TranscriptionState;
  /** Called when the transcribe button is pressed. */
  readonly onTranscribe: () => void;
  /** Called when the cancel button is pressed. */
  readonly onCancelTranscribe: () => void;
  /** Called when the retry button is pressed. */
  readonly onRetryFailed: () => void;
  /** Whether a predict run is in flight. */
  readonly isPredicting: boolean;
  /** Called when the predict button is pressed. */
  readonly onPredict: () => void;
  /** The height of the scroll viewport in pixels. */
  readonly viewportHeight?: number;
}

/** The queue screen. */
export function QueuePanel({
  rows,
  filter,
  selectedId,
  onFilterChange,
  onSelect,
  onDropFiles,
  scan,
  onScan,
  onRecursiveChange,
  transcription,
  onTranscribe,
  onCancelTranscribe,
  onRetryFailed,
  isPredicting,
  onPredict,
  viewportHeight = 480,
}: QueuePanelProps): React.ReactElement {
  const [scrollTop, setScrollTop] = useState(0);
  const [dragging, setDragging] = useState(false);
  const bodyRef = useRef<HTMLDivElement | null>(null);

  const counts = useMemo(() => filterCounts(rows), [rows]);
  const pendingCount = useMemo(
    () => rows.filter((row) => row.status === "pending").length,
    [rows],
  );
  const predictingCount = useMemo(
    () => rows.filter((row) => row.status === "predicting").length,
    [rows],
  );
  const predict = useMemo(() => predictProgress(rows), [rows]);
  const visible = useMemo(() => filterRows(rows, filter), [rows, filter]);
  const range = visibleRange(visible.length, scrollTop, viewportHeight);
  const windowed = visible.slice(range.start, range.end);

  return (
    <section className="queue" aria-label="Queue">
      <div className="queue__scan" role="group" aria-label="Scan" aria-busy={scan.isScanning}>
        <button type="button" onClick={onScan} disabled={scan.isScanning}>
          {scan.isScanning ? "Scanning..." : "Scan folder"}
        </button>
        <label>
          <input
            type="checkbox"
            checked={scan.isRecursive}
            onChange={(event) => onRecursiveChange(event.target.checked)}
          />
          Include subfolders
        </label>
        {scan.skipped > 0 || scan.unreadable > 0 ? (
          <p className="queue__scan-counts">
            {scan.skipped} skipped · {scan.unreadable} unreadable
          </p>
        ) : null}
      </div>
      <div
        className="queue__transcribe"
        role="group"
        aria-label="Pipeline"
        aria-busy={transcription.isRunning || isPredicting}
        style={{ display: "flex", gap: "var(--space-2)", alignItems: "center" }}
      >
        <button
          type="button"
          onClick={onTranscribe}
          disabled={transcription.isRunning || pendingCount === 0}
        >
          Transcribe
        </button>
        <button type="button" onClick={onCancelTranscribe} disabled={!transcription.isRunning}>
          Cancel
        </button>
        <button
          type="button"
          onClick={onRetryFailed}
          disabled={transcription.isRunning || counts.failed === 0}
        >
          Retry failed
        </button>
        {transcription.total > 0 ? (
          <p className="queue__progress">
            {`${transcription.done} / ${transcription.total} transcribed`}
          </p>
        ) : null}
        <button
          type="button"
          onClick={onPredict}
          disabled={isPredicting || predictingCount === 0}
        >
          Predict
        </button>
        {predict.total > 0 ? (
          <p className="queue__progress">
            {`${predict.done} / ${predict.total} predicted`}
          </p>
        ) : null}
      </div>
      {scan.error !== null ? (
        <p className="queue__scan-error" role="alert">
          {scan.error}
        </p>
      ) : null}
      <div
        className={`queue__drop${dragging ? " queue__drop--active" : ""}`}
        data-testid="drop-zone"
        onDragOver={(event) => {
          event.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={(event) => {
          event.preventDefault();
          setDragging(false);
          const names = Array.from(event.dataTransfer.files, (file) => file.name);
          if (names.length > 0) {
            onDropFiles(names);
          }
        }}
      >
        Drop recordings here, or use the file dialog.
      </div>

      <div className="queue__filters" role="toolbar" aria-label="Filters">
        {QUEUE_FILTERS.map((candidate) => (
          <button
            key={candidate}
            type="button"
            className={`chip${candidate === filter ? " chip--active" : ""}`}
            aria-pressed={candidate === filter}
            onClick={() => onFilterChange(candidate)}
          >
            {filterLabel(candidate)}
            <span className="chip__count">{counts[candidate]}</span>
          </button>
        ))}
      </div>

      <div
        className="queue__body"
        ref={bodyRef}
        onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
        style={{ height: viewportHeight }}
        data-testid="queue-body"
      >
        <div style={{ height: visible.length * ROW_HEIGHT, position: "relative" }}>
          <div style={{ transform: `translateY(${range.offset}px)` }}>
            {windowed.map((row) => (
              <button
                key={row.id}
                type="button"
                className={`row${row.id === selectedId ? " row--selected" : ""}`}
                style={{ height: ROW_HEIGHT }}
                aria-current={row.id === selectedId ? "true" : undefined}
                onClick={() => onSelect(row.id)}
              >
                <span className="row__name">{row.fileName}</span>
                <span className="row__cat">{effectiveCatId(row) ?? "—"}</span>
                <span className="row__duration">{durationLabel(row.durationSeconds)}</span>
                <span className={`row__badge row__badge--${decisionLabel(row)}`}>{decisionLabel(row)}</span>
                <span className="row__confidence">{confidencePercent(row)}</span>
              </button>
            ))}
          </div>
        </div>
        {visible.length === 0 ? (
          <p className="placeholder">
            {emptyText(rows.length, scan.isEmpty, scan.skipped, scan.unreadable)}
          </p>
        ) : null}
      </div>
    </section>
  );
}

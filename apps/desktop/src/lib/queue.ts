/**
 * The review queue: the rows the user works through after a batch predict.
 *
 * Everything here is a pure function over plain data, so the ordering, filtering and
 * override rules are testable without rendering a component. The components in
 * `app/Queue.tsx` and `app/Inspector.tsx` only call into this module.
 */
import type {
  Decision,
  Prediction,
  ProbeReply,
  ScanReply,
  SlateFields,
  TaxonomyEntry,
  Transcript,
} from "./schema.ts";

/** How far through the pipeline one file is. */
export type RowStatus = "pending" | "transcribing" | "predicting" | "ready" | "failed";

/** One file in the queue, with its transcript and the classifier's guess. */
export interface ReviewRow {
  /** Stable identity: the absolute path, which is unique per drop. */
  readonly id: string;
  /** The file name shown in the table. */
  readonly fileName: string;
  /** The transcript, once transcription has run. */
  readonly transcript: string | null;
  /** The slate fields `/parse` extracted, once parsing has run. */
  readonly slate: SlateFields | null;
  /** The classifier's answer, once prediction has run. */
  readonly prediction: Prediction | null;
  /** The CatID the user picked, or `null` while the guess stands. */
  readonly override: string | null;
  /** Where the row is in the pipeline. */
  readonly status: RowStatus;
  /** Why the row failed, when `status` is `failed`. */
  readonly error: string | null;
  /** The probed length in seconds, or `null` when the probe did not report one. */
  readonly durationSeconds: number | null;
}

/**
 * Build one pending row per file a folder scan found.
 *
 * `skipped` and `unreadable` paths produce no rows: they are reported beside the queue.
 */
export function rowsFromScan(reply: ScanReply): ReviewRow[] {
  return reply.files.map((file) => ({
    id: file.path,
    fileName: file.name,
    transcript: null,
    slate: null,
    prediction: null,
    override: null,
    status: "pending",
    error: null,
    durationSeconds: null,
  }));
}

/**
 * Attach a probe's duration to the row it belongs to.
 *
 * A probe for another path is ignored, so a mis-paired reply cannot put one file's length
 * beside another file's name.
 */
export function withProbeDuration(row: ReviewRow, probe: ProbeReply): ReviewRow {
  if (probe.path !== row.id) {
    return row;
  }
  return { ...row, durationSeconds: probe.source.duration_seconds };
}

/** The filter chips above the table. */
export type QueueFilter = "all" | "confident" | "fallback" | "unknown" | "overridden" | "failed";

/** Every filter, in the order the chips are rendered. */
export const QUEUE_FILTERS: readonly QueueFilter[] = [
  "all",
  "confident",
  "fallback",
  "unknown",
  "overridden",
  "failed",
];

/** The label a chip shows. */
export function filterLabel(filter: QueueFilter): string {
  switch (filter) {
    case "all":
      return "All";
    case "confident":
      return "Confident";
    case "fallback":
      return "Category only";
    case "unknown":
      return "Unknown";
    case "overridden":
      return "Overridden";
    case "failed":
      return "Failed";
  }
}

/** The decision a row currently stands on, honouring an override. */
export function effectiveDecision(row: ReviewRow): Decision | null {
  if (row.override !== null) {
    return "confident";
  }
  return row.prediction?.decision ?? null;
}

/** The CatID a row currently stands on, honouring an override. */
export function effectiveCatId(row: ReviewRow): string | null {
  return row.override ?? row.prediction?.cat_id ?? null;
}

/** The confidence a row currently stands on; an override is certain by definition. */
export function effectiveConfidence(row: ReviewRow): number {
  if (row.override !== null) {
    return 1;
  }
  return row.prediction?.confidence ?? 0;
}

/** Whether the user has replaced the classifier's guess. */
export function isOverridden(row: ReviewRow): boolean {
  return row.override !== null && row.override !== row.prediction?.cat_id;
}

/**
 * Sort by confidence ascending, so the least certain rows are reviewed first.
 *
 * Ties break on file name and then on id, so the order is total and a re-render never
 * reshuffles equal rows. Rows without a prediction sort before every predicted row,
 * because "no answer yet" is the least certain state there is.
 */
export function sortByConfidenceAscending(rows: readonly ReviewRow[]): ReviewRow[] {
  return [...rows].sort((left, right) => {
    const leftReady = left.prediction !== null || left.override !== null;
    const rightReady = right.prediction !== null || right.override !== null;
    if (leftReady !== rightReady) {
      return leftReady ? 1 : -1;
    }
    const byConfidence = effectiveConfidence(left) - effectiveConfidence(right);
    if (byConfidence !== 0) {
      return byConfidence;
    }
    const byName = left.fileName.localeCompare(right.fileName);
    if (byName !== 0) {
      return byName;
    }
    return left.id.localeCompare(right.id);
  });
}

/** Whether a row passes a filter chip. */
export function matchesFilter(row: ReviewRow, filter: QueueFilter): boolean {
  switch (filter) {
    case "all":
      return true;
    case "confident":
      return effectiveDecision(row) === "confident";
    case "fallback":
      return effectiveDecision(row) === "category_fallback";
    case "unknown":
      return effectiveDecision(row) === "unknown";
    case "overridden":
      return isOverridden(row);
    case "failed":
      return row.status === "failed";
  }
}

/** Apply a filter chip, preserving the incoming order. */
export function filterRows(rows: readonly ReviewRow[], filter: QueueFilter): ReviewRow[] {
  return rows.filter((row) => matchesFilter(row, filter));
}

/** How many rows each chip would show, for the count beside each label. */
export function filterCounts(rows: readonly ReviewRow[]): Record<QueueFilter, number> {
  const counts: Record<QueueFilter, number> = {
    all: rows.length,
    confident: 0,
    fallback: 0,
    unknown: 0,
    overridden: 0,
    failed: 0,
  };
  for (const row of rows) {
    for (const filter of QUEUE_FILTERS) {
      if (filter !== "all" && matchesFilter(row, filter)) {
        counts[filter] += 1;
      }
    }
  }
  return counts;
}

/**
 * Replace a row's CatID with the user's choice.
 *
 * The original guess stays on `prediction`, so the export can carry both and the UI can
 * show what the classifier said. Overriding with the guess itself clears the override
 * rather than recording a no-op.
 */
export function applyOverride(row: ReviewRow, entry: TaxonomyEntry): ReviewRow {
  const override = entry.cat_id === row.prediction?.cat_id ? null : entry.cat_id;
  return { ...row, override };
}

/** Clear an override, returning the row to the classifier's guess. */
export function clearOverride(row: ReviewRow): ReviewRow {
  return row.override === null ? row : { ...row, override: null };
}

/** Split items into fixed-size batches; the engine caps a request at 512 texts. */
export function chunk<T>(items: readonly T[], size: number): T[][] {
  if (!Number.isInteger(size) || size < 1) {
    throw new RangeError(`batch size must be a positive integer, got ${size}`);
  }
  const batches: T[][] = [];
  for (let index = 0; index < items.length; index += size) {
    batches.push(items.slice(index, index + size));
  }
  return batches;
}

/** The batch size the plan fixes for predict calls. */
export const PREDICT_BATCH_SIZE = 32;

/** A row paired with the text the engine is sent for it. */
interface RowText {
  readonly row: ReviewRow;
  readonly text: string;
}

/** The rows that carry a transcript, in queue order. */
function transcribed(rows: readonly ReviewRow[]): RowText[] {
  const pairs: RowText[] = [];
  for (const row of rows) {
    if (row.transcript !== null) pairs.push({ row, text: row.transcript });
  }
  return pairs;
}

/**
 * The rows awaiting prediction, in queue order.
 *
 * A row awaits prediction while it is `predicting`, which is the state `applyTranscript`
 * leaves it in, and carries no answer yet. A row that already has one is skipped, so a second
 * run cannot overwrite an answer the user may already have reviewed.
 */
function pendingPredictions(rows: readonly ReviewRow[]): RowText[] {
  return transcribed(rows).filter(
    (pair) => pair.row.status === "predicting" && pair.row.prediction === null,
  );
}

/** Texts to predict, in queue order, skipping rows that already have an answer. */
export function pendingTexts(rows: readonly ReviewRow[]): string[] {
  return pendingPredictions(rows).map((pair) => pair.text);
}

/** Counts for the status bar. */
export interface QueueSummary {
  /** Every row. */
  readonly total: number;
  /** Rows with a prediction or an override. */
  readonly reviewed: number;
  /** Rows the user overrode. */
  readonly overridden: number;
  /** Rows that failed. */
  readonly failed: number;
  /** Rows still waiting on the pipeline. */
  readonly pending: number;
}

/** Summarise the queue for the status bar. */
export function summarise(rows: readonly ReviewRow[]): QueueSummary {
  let reviewed = 0;
  let overridden = 0;
  let failed = 0;
  let pending = 0;
  for (const row of rows) {
    if (row.status === "failed") {
      failed += 1;
    }
    if (row.status !== "ready") {
      pending += 1;
    }
    if (row.prediction !== null || row.override !== null) {
      reviewed += 1;
    }
    if (isOverridden(row)) {
      overridden += 1;
    }
  }
  return { total: rows.length, reviewed, overridden, failed, pending };
}

/** Apply a transcript to a row: the joined segment text, ready for prediction. */
export function applyTranscript(row: ReviewRow, transcript: Transcript): ReviewRow {
  return {
    ...row,
    transcript: transcript.segments.map((segment) => segment.text).join(" "),
    status: "predicting",
    error: null,
  };
}

/** Mark a row failed with the message the UI shows. */
export function failRow(row: ReviewRow, error: string): ReviewRow {
  return { ...row, status: "failed", error };
}

/** Apply a prediction to the row it came from, leaving the row ready for review. */
export function applyPrediction(row: ReviewRow, prediction: Prediction): ReviewRow {
  return { ...row, prediction, status: "ready", error: null };
}

/** Attach the slate fields `/parse` extracted to the row they came from. */
export function applySlate(row: ReviewRow, slate: SlateFields): ReviewRow {
  return { ...row, slate };
}

/** Progress for the status bar: a row counts as done once it is past `pending`. */
export function transcriptionProgress(rows: readonly ReviewRow[]): {
  done: number;
  total: number;
} {
  return { done: rows.filter((row) => row.status !== "pending").length, total: rows.length };
}

/** The message a failed engine call carries, for the row's error text. */
export function failureText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The failure text for a reply that covered fewer texts than it was sent. */
function shortReply(received: number, sent: number, noun: string): string {
  return `engine returned ${received} ${noun} for ${sent} texts`;
}

/**
 * A callback that mirrors one row into the run's working copy and out to the caller.
 *
 * A row whose id the copy no longer holds is still reported: the caller may have dropped it
 * mid-run, and the run must not resurrect it.
 */
function rowEmitter(
  rows: ReviewRow[],
  onRow: (row: ReviewRow) => void,
): (row: ReviewRow) => void {
  return (row) => {
    const index = rows.findIndex((candidate) => candidate.id === row.id);
    if (index >= 0) rows[index] = row;
    onRow(row);
  };
}

/**
 * Ask the engine to stop a run, ignoring a rejection.
 *
 * Cancellation is best-effort: the row state is what the caller acts on, so a cancel the
 * engine refuses or cannot answer must not reject the run and leave the panel busy.
 */
async function cancelQuietly(
  cancelTranscribe: (path: string) => Promise<boolean>,
  path: string,
): Promise<void> {
  try {
    await cancelTranscribe(path);
  } catch {
    // The run is already gone or the engine is unreachable; nothing left to stop.
  }
}

/**
 * Transcribe every pending row, one at a time, in queue order.
 *
 * `deps` supplies the engine calls, the cancel flag and the row callback, so a test drives
 * the run with stubs and no timers. A cancel stops the run after the row in flight, which
 * goes back to `pending`; a failed row is marked and the run continues. A cancel that
 * arrives after a row finished stops the run without touching that row, and reports
 * `cancelled` only when a pending row was left behind. The promise always resolves.
 */
export async function transcribeQueue(
  rows: readonly ReviewRow[],
  deps: {
    transcribe: (path: string) => Promise<Transcript>;
    cancelTranscribe: (path: string) => Promise<boolean>;
    isCancelled: () => boolean;
    onRow: (row: ReviewRow) => void;
  },
): Promise<{ rows: ReviewRow[]; cancelled: boolean }> {
  const current = [...rows];
  const emit = rowEmitter(current, deps.onRow);
  for (const [index, row] of rows.entries()) {
    if (row.status !== "pending") continue;
    if (deps.isCancelled()) return { rows: current, cancelled: true };
    const transcribing: ReviewRow = { ...row, status: "transcribing", error: null };
    emit(transcribing);
    try {
      emit(applyTranscript(transcribing, await deps.transcribe(row.id)));
    } catch (error) {
      if ((error as { kind?: unknown } | null)?.kind !== "cancelled") {
        emit(failRow(transcribing, failureText(error)));
        continue;
      }
      emit({ ...row, status: "pending", error: null });
      await cancelQuietly(deps.cancelTranscribe, row.id);
      return { rows: current, cancelled: true };
    }
    if (deps.isCancelled()) {
      // The transcript is applied and nothing is in flight, so this row is not cancelled;
      // only a row still waiting is, and only then does the run report a cancel.
      const waiting = rows.slice(index + 1).some((candidate) => candidate.status === "pending");
      return { rows: current, cancelled: waiting };
    }
  }
  return { rows: current, cancelled: false };
}

/**
 * Predict every row awaiting an answer, in batches of {@link PREDICT_BATCH_SIZE}.
 *
 * `deps` supplies the engine call and the row callback, so a test drives the run with stubs
 * and no timers. A batch is applied back to the rows it was built from by position, so a
 * reply cannot put one file's CatID beside another file's name. A batch that rejects fails the
 * rows it covered and the run continues with the next batch. A reply shorter than the batch it
 * answered fails the rows it did not cover, rather than shifting the predictions that did
 * arrive onto the wrong rows. The promise always resolves.
 */
export async function predictQueue(
  rows: readonly ReviewRow[],
  deps: {
    predict: (texts: readonly string[]) => Promise<Prediction[]>;
    onRow: (row: ReviewRow) => void;
  },
): Promise<{ rows: ReviewRow[] }> {
  const current = [...rows];
  const emit = rowEmitter(current, deps.onRow);
  for (const batch of chunk(pendingPredictions(rows), PREDICT_BATCH_SIZE)) {
    let predictions: Prediction[];
    try {
      predictions = await deps.predict(batch.map((pair) => pair.text));
    } catch (error) {
      for (const pair of batch) emit(failRow(pair.row, failureText(error)));
      continue;
    }
    for (const [offset, pair] of batch.entries()) {
      const prediction = predictions[offset];
      if (prediction === undefined) {
        emit(failRow(pair.row, shortReply(predictions.length, batch.length, "predictions")));
        continue;
      }
      emit(applyPrediction(pair.row, prediction));
    }
  }
  return { rows: current };
}

/**
 * Parse the slate fields of every row awaiting prediction, in one call.
 *
 * A row awaits prediction while it is `predicting`, the state `applyTranscript` leaves it in —
 * the same selection {@link pendingPredictions} makes, so the two phases after a transcription
 * run see the same rows. A row the queue already shows as ready is not re-parsed, and a parse
 * failure cannot mark a reviewed row failed. `/parse` takes the whole list at once, so the
 * fields come back in the order the texts were sent and are applied by position. A reply
 * shorter than the list fails the rows it did not cover, for the same reason
 * {@link predictQueue} does. The promise always resolves.
 */
export async function parseQueue(
  rows: readonly ReviewRow[],
  deps: {
    parse: (texts: readonly string[]) => Promise<SlateFields[]>;
    onRow: (row: ReviewRow) => void;
  },
): Promise<{ rows: ReviewRow[] }> {
  const current = [...rows];
  const emit = rowEmitter(current, deps.onRow);
  const targets = transcribed(rows).filter((pair) => pair.row.status === "predicting");
  if (targets.length === 0) return { rows: current };
  let slates: SlateFields[];
  try {
    slates = await deps.parse(targets.map((pair) => pair.text));
  } catch (error) {
    for (const pair of targets) emit(failRow(pair.row, failureText(error)));
    return { rows: current };
  }
  for (const [offset, pair] of targets.entries()) {
    const slate = slates[offset];
    if (slate === undefined) {
      emit(failRow(pair.row, shortReply(slates.length, targets.length, "slates")));
      continue;
    }
    emit(applySlate(pair.row, slate));
  }
  return { rows: current };
}

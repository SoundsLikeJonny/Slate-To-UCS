import { describe, expect, it } from "vitest";

import { EngineError } from "./engine.ts";
import {
  PREDICT_BATCH_SIZE,
  QUEUE_FILTERS,
  applyOverride,
  applyPrediction,
  applySlate,
  applyTranscript,
  chunk,
  clearOverride,
  effectiveCatId,
  effectiveConfidence,
  effectiveDecision,
  failRow,
  failureText,
  filterCounts,
  filterLabel,
  filterRows,
  isOverridden,
  matchesFilter,
  parseQueue,
  pendingTexts,
  predictQueue,
  rowsFromScan,
  sortByConfidenceAscending,
  summarise,
  transcribeQueue,
  transcriptionProgress,
  withProbeDuration,
  type ReviewRow,
} from "./queue.ts";
import type {
  Decision,
  Prediction,
  ProbeReply,
  ScanReply,
  SlateFields,
  TaxonomyEntry,
  Transcript,
} from "./schema.ts";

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

function entry(catId: string): TaxonomyEntry {
  return {
    cat_id: catId,
    category: "DOORS",
    subcategory: "Creak",
    cat_short: catId,
  };
}

function scanReply(overrides: Partial<ScanReply> = {}): ScanReply {
  return {
    root: "/slates",
    files: [
      { path: "/slates/a.wav", name: "a.wav" },
      { path: "/slates/b.wav", name: "b.wav" },
    ],
    skipped: [],
    unreadable: [],
    ...overrides,
  };
}

function probeReply(overrides: Partial<ProbeReply> = {}): ProbeReply {
  return {
    path: "/slates/a.wav",
    source: {
      format: "WAV",
      sample_rate: 48000,
      channels: 2,
      layout: "stereo",
      bits_per_sample: 24,
      duration_seconds: 12.5,
    },
    ...overrides,
  };
}

describe("effectiveDecision", () => {
  it("returns the classifier decision when there is no override", () => {
    expect(effectiveDecision(row())).toBe("confident");
  });

  it("returns null before a prediction exists", () => {
    expect(effectiveDecision(row({ prediction: null }))).toBeNull();
  });

  it("treats an override as confident", () => {
    expect(effectiveDecision(row({ override: "DOORSlid" }))).toBe("confident");
  });

  it("lets the override win over an unknown decision", () => {
    const unknown = row({ prediction: prediction({ decision: "unknown" }), override: "DOORSlid" });
    expect(effectiveDecision(unknown)).toBe("confident");
  });
});

describe("effectiveCatId", () => {
  it("prefers the override", () => {
    expect(effectiveCatId(row({ override: "DOORSlid" }))).toBe("DOORSlid");
  });

  it("falls back to the prediction", () => {
    expect(effectiveCatId(row())).toBe("DOORCreak");
  });

  it("is null with neither", () => {
    expect(effectiveCatId(row({ prediction: null }))).toBeNull();
  });
});

describe("effectiveConfidence", () => {
  it("returns the prediction confidence", () => {
    expect(effectiveConfidence(row({ prediction: prediction({ confidence: 0.42 }) }))).toBeCloseTo(0.42);
  });

  it("returns 1 for an override", () => {
    expect(effectiveConfidence(row({ override: "DOORSlid" }))).toBe(1);
  });

  it("returns 0 without a prediction", () => {
    expect(effectiveConfidence(row({ prediction: null }))).toBe(0);
  });
});

describe("isOverridden", () => {
  it("is false without an override", () => {
    expect(isOverridden(row())).toBe(false);
  });

  it("is true when the override differs from the guess", () => {
    expect(isOverridden(row({ override: "DOORSlid" }))).toBe(true);
  });

  it("is false when the override equals the guess", () => {
    expect(isOverridden(row({ override: "DOORCreak" }))).toBe(false);
  });
});

describe("sortByConfidenceAscending", () => {
  it("puts the least certain row first", () => {
    const rows = [
      row({ id: "c", fileName: "c.wav", prediction: prediction({ confidence: 0.9 }) }),
      row({ id: "a", fileName: "a.wav", prediction: prediction({ confidence: 0.2 }) }),
      row({ id: "b", fileName: "b.wav", prediction: prediction({ confidence: 0.5 }) }),
    ];

    expect(sortByConfidenceAscending(rows).map((item) => item.id)).toEqual(["a", "b", "c"]);
  });

  it("puts rows without a prediction before every predicted row", () => {
    const rows = [
      row({ id: "predicted", prediction: prediction({ confidence: 0.01 }) }),
      row({ id: "waiting", prediction: null, status: "transcribing" }),
    ];

    expect(sortByConfidenceAscending(rows).map((item) => item.id)).toEqual(["waiting", "predicted"]);
  });

  it("breaks ties on file name then id, so the order is total", () => {
    const rows = [
      row({ id: "z", fileName: "same.wav" }),
      row({ id: "a", fileName: "same.wav" }),
      row({ id: "m", fileName: "alpha.wav" }),
    ];

    expect(sortByConfidenceAscending(rows).map((item) => item.id)).toEqual(["m", "a", "z"]);
  });

  it("does not mutate its input", () => {
    const rows = [
      row({ id: "b", prediction: prediction({ confidence: 0.9 }) }),
      row({ id: "a", prediction: prediction({ confidence: 0.1 }) }),
    ];
    const before = rows.map((item) => item.id);

    sortByConfidenceAscending(rows);

    expect(rows.map((item) => item.id)).toEqual(before);
  });

  it("sorts an override as certain", () => {
    const rows = [
      row({ id: "overridden", override: "DOORSlid", prediction: prediction({ confidence: 0.1 }) }),
      row({ id: "guessed", prediction: prediction({ confidence: 0.5 }) }),
    ];

    expect(sortByConfidenceAscending(rows).map((item) => item.id)).toEqual(["guessed", "overridden"]);
  });

  it("returns an empty array for an empty queue", () => {
    expect(sortByConfidenceAscending([])).toEqual([]);
  });
});

describe("matchesFilter", () => {
  const cases: Array<[Decision, string]> = [
    ["confident", "confident"],
    ["category_fallback", "fallback"],
    ["unknown", "unknown"],
  ];

  it.each(cases)("matches %s rows under the %s chip", (decision, filter) => {
    expect(matchesFilter(row({ prediction: prediction({ decision }) }), filter as never)).toBe(true);
  });

  it("matches every row under all", () => {
    expect(matchesFilter(row(), "all")).toBe(true);
  });

  it("matches only overridden rows under overridden", () => {
    expect(matchesFilter(row(), "overridden")).toBe(false);
    expect(matchesFilter(row({ override: "DOORSlid" }), "overridden")).toBe(true);
  });

  it("matches only failed rows under failed", () => {
    expect(matchesFilter(row(), "failed")).toBe(false);
    expect(matchesFilter(row({ status: "failed" }), "failed")).toBe(true);
  });

  it("does not match a confident row under fallback or unknown", () => {
    expect(matchesFilter(row(), "fallback")).toBe(false);
    expect(matchesFilter(row(), "unknown")).toBe(false);
  });
});

describe("filterRows", () => {
  it("preserves the incoming order", () => {
    const rows = [
      row({ id: "1", prediction: prediction({ decision: "unknown" }) }),
      row({ id: "2" }),
      row({ id: "3", prediction: prediction({ decision: "unknown" }) }),
    ];

    expect(filterRows(rows, "unknown").map((item) => item.id)).toEqual(["1", "3"]);
  });

  it("returns everything under all", () => {
    const rows = [row({ id: "1" }), row({ id: "2", status: "failed" })];
    expect(filterRows(rows, "all")).toHaveLength(2);
  });
});

describe("filterCounts", () => {
  it("counts every chip", () => {
    const rows = [
      row({ id: "1" }),
      row({ id: "2", prediction: prediction({ decision: "unknown" }) }),
      row({ id: "3", override: "DOORSlid" }),
      row({ id: "4", status: "failed", prediction: null, transcript: null }),
    ];

    expect(filterCounts(rows)).toEqual({
      all: 4,
      confident: 2,
      fallback: 0,
      unknown: 1,
      overridden: 1,
      failed: 1,
    });
  });

  it("counts an overridden row as confident, not as its original decision", () => {
    const rows = [row({ prediction: prediction({ decision: "unknown" }), override: "DOORSlid" })];

    const counts = filterCounts(rows);

    expect(counts.unknown).toBe(0);
    expect(counts.overridden).toBe(1);
    expect(counts.confident).toBe(1);
  });

  it("returns zeroes for an empty queue", () => {
    expect(filterCounts([])).toEqual({
      all: 0,
      confident: 0,
      fallback: 0,
      unknown: 0,
      overridden: 0,
      failed: 0,
    });
  });
});

describe("filterLabel", () => {
  it("labels every filter", () => {
    const labels = QUEUE_FILTERS.map(filterLabel);
    expect(labels).toEqual(["All", "Confident", "Category only", "Unknown", "Overridden", "Failed"]);
  });

  it("has no duplicate labels", () => {
    expect(new Set(QUEUE_FILTERS.map(filterLabel)).size).toBe(QUEUE_FILTERS.length);
  });
});

describe("applyOverride", () => {
  it("records the chosen CatID", () => {
    expect(applyOverride(row(), entry("DOORSlid")).override).toBe("DOORSlid");
  });

  it("keeps the original guess on the prediction", () => {
    expect(applyOverride(row(), entry("DOORSlid")).prediction?.cat_id).toBe("DOORCreak");
  });

  it("clears the override when the choice equals the guess", () => {
    expect(applyOverride(row({ override: "DOORSlid" }), entry("DOORCreak")).override).toBeNull();
  });

  it("does not mutate the row", () => {
    const original = row();
    applyOverride(original, entry("DOORSlid"));
    expect(original.override).toBeNull();
  });
});

describe("clearOverride", () => {
  it("removes an override", () => {
    expect(clearOverride(row({ override: "DOORSlid" })).override).toBeNull();
  });

  it("returns the same object when there is nothing to clear", () => {
    const original = row();
    expect(clearOverride(original)).toBe(original);
  });
});

describe("chunk", () => {
  it("splits into fixed-size batches", () => {
    expect(chunk([1, 2, 3, 4, 5], 2)).toEqual([[1, 2], [3, 4], [5]]);
  });

  it("returns one batch when the size exceeds the length", () => {
    expect(chunk([1, 2], 10)).toEqual([[1, 2]]);
  });

  it("returns no batches for an empty list", () => {
    expect(chunk([], 32)).toEqual([]);
  });

  it("rejects a zero size", () => {
    expect(() => chunk([1], 0)).toThrow(RangeError);
  });

  it("rejects a negative size", () => {
    expect(() => chunk([1], -1)).toThrow(RangeError);
  });

  it("rejects a fractional size", () => {
    expect(() => chunk([1], 1.5)).toThrow(RangeError);
  });

  it("keeps every item exactly once", () => {
    const items = Array.from({ length: 100 }, (_, index) => index);
    expect(chunk(items, PREDICT_BATCH_SIZE).flat()).toEqual(items);
  });

  it("uses 32 as the predict batch size", () => {
    expect(PREDICT_BATCH_SIZE).toBe(32);
  });
});

describe("pendingTexts", () => {
  it("selects a row straight out of applyTranscript", () => {
    const applied = applyTranscript(
      row({ status: "transcribing", prediction: null }),
      transcript("door creak"),
    );

    expect(pendingTexts([applied])).toEqual(["door creak"]);
  });

  it("skips a row that already has an answer", () => {
    const rows = [
      row({ id: "1", prediction: null, transcript: "one", status: "predicting" }),
      row({ id: "2", transcript: "two" }),
    ];

    expect(pendingTexts(rows)).toEqual(["one"]);
  });

  it("skips rows that are not predicting", () => {
    const rows = [row({ prediction: null, transcript: "one", status: "transcribing" })];
    expect(pendingTexts(rows)).toEqual([]);
  });

  it("skips rows without a transcript", () => {
    const rows = [row({ prediction: null, transcript: null, status: "predicting" })];
    expect(pendingTexts(rows)).toEqual([]);
  });

  it("preserves queue order", () => {
    const rows = [
      row({ id: "1", prediction: null, transcript: "first", status: "predicting" }),
      row({ id: "2", prediction: null, transcript: "second", status: "predicting" }),
    ];

    expect(pendingTexts(rows)).toEqual(["first", "second"]);
  });
});

describe("summarise", () => {
  it("counts a mixed queue", () => {
    const rows = [
      row({ id: "1" }),
      row({ id: "2", override: "DOORSlid" }),
      row({ id: "3", status: "failed", prediction: null, transcript: null, error: "boom" }),
      row({ id: "4", status: "transcribing", prediction: null }),
    ];

    expect(summarise(rows)).toEqual({ total: 4, reviewed: 2, overridden: 1, failed: 1, pending: 2 });
  });

  it("counts an empty queue as zeroes", () => {
    expect(summarise([])).toEqual({ total: 0, reviewed: 0, overridden: 0, failed: 0, pending: 0 });
  });

  it("does not count a no-op override as overridden", () => {
    const rows = [row({ override: "DOORCreak" })];
    expect(summarise(rows).overridden).toBe(0);
  });
});

describe("rowsFromScan", () => {
  it("builds a pending row per file with every pipeline field empty", () => {
    const rows = rowsFromScan(scanReply());

    expect(rows[0]).toEqual({
      id: "/slates/a.wav",
      fileName: "a.wav",
      transcript: null,
      slate: null,
      prediction: null,
      override: null,
      status: "pending",
      error: null,
      durationSeconds: null,
    });
    expect(rows[1]?.id).toBe("/slates/b.wav");
  });

  it("returns no rows for an empty scan", () => {
    expect(rowsFromScan(scanReply({ files: [] }))).toEqual([]);
  });

  it("ignores skipped and unreadable paths", () => {
    const rows = rowsFromScan(
      scanReply({
        skipped: [{ path: "/slates/notes.txt", reason: "not_audio" }],
        unreadable: [{ path: "/slates/locked", message: "permission denied" }],
      }),
    );

    expect(rows.map((built) => built.id)).toEqual(["/slates/a.wav", "/slates/b.wav"]);
  });
});

describe("withProbeDuration", () => {
  it("attaches the probed duration and leaves the rest of the row alone", () => {
    const ready = row({ id: "/slates/a.wav", durationSeconds: null });

    const probed = withProbeDuration(ready, probeReply());

    expect(probed).toEqual({ ...ready, durationSeconds: 12.5 });
  });

  it("keeps a null duration as null", () => {
    const unknown = probeReply();
    const probe = { ...unknown, source: { ...unknown.source, duration_seconds: null } };

    expect(withProbeDuration(row({ id: "/slates/a.wav" }), probe).durationSeconds).toBeNull();
  });

  it("ignores a probe for another path", () => {
    const ready = row({ id: "/slates/a.wav" });

    const probed = withProbeDuration(ready, probeReply({ path: "/slates/b.wav" }));

    expect(probed).toBe(ready);
  });
});

function transcript(...texts: string[]): Transcript {
  return {
    segments: texts.map((text, index) => ({ start_ms: index, end_ms: index + 1, text })),
  };
}

function pending(id: string): ReviewRow {
  return row({ id, transcript: null, prediction: null, status: "pending" });
}

/** A driver harness that records its calls and can cancel during one transcription. */
function driver(options: { cancelAfter?: number; fail?: readonly string[] } = {}) {
  let cancelRequested = false;
  const transcribe = vi.fn((path: string) => {
    if (options.fail?.includes(path) === true) return Promise.reject(new Error("no speech"));
    if (options.cancelAfter === transcribe.mock.calls.length) cancelRequested = true;
    return Promise.resolve(transcript(`slate ${path}`));
  });
  const cancelTranscribe = vi.fn(() => Promise.resolve(true));
  return {
    transcribe,
    cancelTranscribe,
    deps: {
      transcribe,
      cancelTranscribe,
      isCancelled: () => cancelRequested,
      onRow: () => undefined,
    },
  };
}

describe("row updates", () => {
  it("joins the segment text and moves the row to predicting", () => {
    const applied = applyTranscript(row({ status: "transcribing" }), transcript("door", "creak"));

    expect(applied).toMatchObject({ transcript: "door creak", status: "predicting", error: null });
  });

  it("marks the row failed with its message", () => {
    expect(failRow(row({ status: "transcribing" }), "no speech")).toMatchObject({
      status: "failed",
      error: "no speech",
    });
  });
});

describe("transcriptionProgress", () => {
  it("counts only rows past pending", () => {
    const rows = [pending("1"), row({ id: "2", status: "transcribing" }), row({ id: "3" })];

    expect(transcriptionProgress(rows)).toEqual({ done: 2, total: 3 });
  });

  it("reports an empty queue as zero of zero", () => {
    expect(transcriptionProgress([])).toEqual({ done: 0, total: 0 });
  });
});

describe("transcribeQueue", () => {
  it("transcribes every pending row in order and reports progress", async () => {
    const rows = [pending("1"), row({ id: "2" }), pending("3")];
    const { deps, transcribe } = driver();

    const run = await transcribeQueue(rows, deps);

    expect(transcribe.mock.calls).toEqual([["1"], ["3"]]);
    expect(run.cancelled).toBe(false);
    expect(run.rows.map((changed) => changed.status)).toEqual([
      "predicting",
      "ready",
      "predicting",
    ]);
    expect(transcriptionProgress(run.rows)).toEqual({ done: 3, total: 3 });
  });

  it("stops before the next row when a cancel arrives after a row completes", async () => {
    const rows = [pending("1"), pending("2")];
    const { deps, transcribe, cancelTranscribe } = driver({ cancelAfter: 1 });

    const run = await transcribeQueue(rows, deps);

    expect(transcribe.mock.calls).toEqual([["1"]]);
    expect(cancelTranscribe).not.toHaveBeenCalled();
    expect(run.cancelled).toBe(true);
    expect(run.rows.map((changed) => changed.status)).toEqual(["predicting", "pending"]);
  });

  it("keeps the last row predicting when a cancel arrives after it completes", async () => {
    const { deps, transcribe, cancelTranscribe } = driver({ cancelAfter: 1 });

    const run = await transcribeQueue([pending("1")], deps);

    expect(transcribe.mock.calls).toEqual([["1"]]);
    expect(cancelTranscribe).not.toHaveBeenCalled();
    expect(run.cancelled).toBe(false);
    expect(run.rows[0]?.status).toBe("predicting");
  });

  it("resolves when the engine refuses the cancel of a cancelled run", async () => {
    const cancelTranscribe = vi.fn(() => Promise.reject(new Error("engine gone")));

    const run = await transcribeQueue([pending("1"), pending("2")], {
      transcribe: () => Promise.reject(new EngineError("cancelled", "the run was cancelled")),
      cancelTranscribe,
      isCancelled: () => false,
      onRow: () => undefined,
    });

    expect(cancelTranscribe.mock.calls).toEqual([["1"]]);
    expect(run.cancelled).toBe(true);
    expect(run.rows.map((changed) => changed.status)).toEqual(["pending", "pending"]);
  });

  it("marks a failed transcription and continues to the next row", async () => {
    const rows = [pending("1"), pending("2")];
    const { deps, transcribe } = driver({ fail: ["1"] });

    const run = await transcribeQueue(rows, deps);

    expect(transcribe.mock.calls).toEqual([["1"], ["2"]]);
    expect(run.rows[0]).toMatchObject({ status: "failed", error: "no speech" });
    expect(run.rows[1]?.status).toBe("predicting");
  });

  it("returns the row in flight to pending when the engine reports a cancel", async () => {
    const cancelTranscribe = vi.fn(() => Promise.resolve(true));
    const run = await transcribeQueue([pending("1"), pending("2")], {
      transcribe: () => Promise.reject(new EngineError("cancelled", "the run was cancelled")),
      cancelTranscribe,
      isCancelled: () => false,
      onRow: () => undefined,
    });

    expect(run.rows.map((changed) => changed.status)).toEqual(["pending", "pending"]);
    expect(cancelTranscribe.mock.calls).toEqual([["1"]]);
  });

  it("stops before the first row when a cancel is already requested", async () => {
    const { deps, transcribe } = driver();

    const run = await transcribeQueue([pending("1")], { ...deps, isCancelled: () => true });

    expect(run).toEqual({ rows: [pending("1")], cancelled: true });
    expect(transcribe).not.toHaveBeenCalled();
  });

  it("does nothing for an empty queue", async () => {
    const { deps, transcribe } = driver();

    const run = await transcribeQueue([], deps);

    expect(run).toEqual({ rows: [], cancelled: false });
    expect(transcribe).not.toHaveBeenCalled();
  });

  it("ignores an emitted row whose id the queue no longer holds", async () => {
    const rows = [pending("1"), pending("2")];
    const { deps } = driver();
    let rewrites = 1;

    const run = await transcribeQueue(rows, {
      ...deps,
      onRow: (changed) => {
        // A store that rewrites the id it was handed leaves the next emit for that row
        // matching nothing, which is the branch under test.
        if (rewrites > 0) {
          rewrites -= 1;
          (changed as { id: string }).id = "/slates/unknown.wav";
        }
      },
    });

    expect(run.cancelled).toBe(false);
    expect(run.rows[1]).toMatchObject({ id: "2", status: "predicting" });
    expect(Object.keys(run.rows)).toEqual(["0", "1"]);
  });
});

function slateFields(overrides: Partial<SlateFields> = {}): SlateFields {
  return { raw_text: "door creak", description: "door creak", ...overrides };
}

/** A row as `applyTranscript` leaves it: transcribed, and waiting on a prediction. */
function awaiting(id: string): ReviewRow {
  return row({
    id,
    fileName: `${id}.wav`,
    transcript: `slate ${id}`,
    prediction: null,
    status: "predicting",
  });
}

describe("failureText", () => {
  it("uses the message of an Error", () => {
    expect(failureText(new Error("transport closed"))).toBe("transport closed");
  });

  it("stringifies a value that is not an Error", () => {
    expect(failureText("boom")).toBe("boom");
  });
});

describe("applyPrediction", () => {
  it("records the answer and marks the row ready", () => {
    const applied = applyPrediction(row({ status: "predicting", prediction: null }), prediction());

    expect(applied).toMatchObject({ status: "ready", error: null });
    expect(applied.prediction?.cat_id).toBe("DOORCreak");
  });

  it("clears a previous error", () => {
    expect(
      applyPrediction(row({ status: "failed", error: "boom" }), prediction()).error,
    ).toBeNull();
  });

  it("does not mutate the row", () => {
    const original = row({ status: "predicting", prediction: null });

    applyPrediction(original, prediction());

    expect(original.prediction).toBeNull();
  });
});

describe("applySlate", () => {
  it("attaches the parsed fields and leaves the rest of the row alone", () => {
    const original = row();

    expect(applySlate(original, slateFields({ take: "3" }))).toEqual({
      ...original,
      slate: slateFields({ take: "3" }),
    });
  });

  it("does not mutate the row", () => {
    const original = row();

    applySlate(original, slateFields());

    expect(original.slate).toBeNull();
  });
});

describe("predictQueue", () => {
  it("splits 33 awaiting rows into batches of 32 and 1", async () => {
    const rows = Array.from({ length: 33 }, (_, index) => awaiting(`row-${index}`));
    const predict = vi.fn((texts: readonly string[]) =>
      Promise.resolve(texts.map((text) => prediction({ text }))),
    );

    const run = await predictQueue(rows, { predict, onRow: () => undefined });

    expect(predict.mock.calls.map(([texts]) => texts.length)).toEqual([32, 1]);
    expect(run.rows.every((changed) => changed.status === "ready")).toBe(true);
  });

  it("lands each prediction on the row it came from", async () => {
    const rows = [awaiting("a"), awaiting("b")];
    const predict = vi.fn((texts: readonly string[]) =>
      Promise.resolve(texts.map((text) => prediction({ cat_id: `CAT_${text}` }))),
    );

    const run = await predictQueue(rows, { predict, onRow: () => undefined });

    expect(run.rows.map((changed) => changed.prediction?.cat_id)).toEqual([
      "CAT_slate a",
      "CAT_slate b",
    ]);
  });

  it("fails only the rows a short reply did not cover", async () => {
    const rows = [awaiting("a"), awaiting("b"), awaiting("c")];
    const predict = vi.fn(() => Promise.resolve([prediction({ cat_id: "FIRST" })]));

    const run = await predictQueue(rows, { predict, onRow: () => undefined });

    expect(run.rows[0]?.prediction?.cat_id).toBe("FIRST");
    expect(run.rows[1]).toMatchObject({
      status: "failed",
      error: "engine returned 1 predictions for 3 texts",
    });
    expect(run.rows[1]?.prediction).toBeNull();
    expect(run.rows[2]?.status).toBe("failed");
  });

  it("fails a batch that rejects and continues with the next one", async () => {
    const rows = Array.from({ length: 33 }, (_, index) => awaiting(`row-${index}`));
    const predict = vi.fn((texts: readonly string[]) =>
      texts.length === 32
        ? Promise.reject(new Error("engine gone"))
        : Promise.resolve(texts.map(() => prediction())),
    );

    const run = await predictQueue(rows, { predict, onRow: () => undefined });

    expect(run.rows[0]).toMatchObject({ status: "failed", error: "engine gone" });
    expect(run.rows[32]?.status).toBe("ready");
  });

  it("reports every row it changes through the callback", async () => {
    const seen: ReviewRow[] = [];

    await predictQueue([awaiting("a")], {
      predict: () => Promise.resolve([prediction()]),
      onRow: (changed) => seen.push(changed),
    });

    expect(seen.map((changed) => changed.status)).toEqual(["ready"]);
  });

  it("does nothing for an empty queue", async () => {
    const predict = vi.fn(() => Promise.resolve([]));

    const run = await predictQueue([], { predict, onRow: () => undefined });

    expect(run).toEqual({ rows: [] });
    expect(predict).not.toHaveBeenCalled();
  });

  it("leaves a row that already has an answer alone", async () => {
    const predict = vi.fn(() => Promise.resolve([]));

    const run = await predictQueue([row()], { predict, onRow: () => undefined });

    expect(predict).not.toHaveBeenCalled();
    expect(run.rows[0]?.prediction?.cat_id).toBe("DOORCreak");
  });
});

describe("parseQueue", () => {
  it("parses every transcript in one call and applies the fields by position", async () => {
    const rows = [awaiting("a"), awaiting("b")];
    const parse = vi.fn((texts: readonly string[]) =>
      Promise.resolve(texts.map((text) => slateFields({ description: text }))),
    );

    const run = await parseQueue(rows, { parse, onRow: () => undefined });

    expect(parse).toHaveBeenCalledTimes(1);
    expect(parse.mock.calls[0]?.[0]).toEqual(["slate a", "slate b"]);
    expect(run.rows.map((changed) => changed.slate?.description)).toEqual(["slate a", "slate b"]);
  });

  it("fails only the rows a short reply did not cover", async () => {
    const rows = [awaiting("a"), awaiting("b")];
    const parse = vi.fn(() => Promise.resolve([slateFields()]));

    const run = await parseQueue(rows, { parse, onRow: () => undefined });

    expect(run.rows[0]?.slate).not.toBeNull();
    expect(run.rows[1]).toMatchObject({
      status: "failed",
      error: "engine returned 1 slates for 2 texts",
    });
  });

  it("fails every row when the call rejects", async () => {
    const run = await parseQueue([awaiting("a")], {
      parse: () => Promise.reject(new Error("engine gone")),
      onRow: () => undefined,
    });

    expect(run.rows[0]).toMatchObject({ status: "failed", error: "engine gone" });
  });

  it("does nothing when no row has a transcript", async () => {
    const parse = vi.fn(() => Promise.resolve([]));

    const run = await parseQueue([pending("1")], { parse, onRow: () => undefined });

    expect(run).toEqual({ rows: [pending("1")] });
    expect(parse).not.toHaveBeenCalled();
  });

  it("sends only a predicting row to the engine, not one that is already ready", async () => {
    const rows = [row({ id: "done", transcript: "slate done" }), awaiting("wait")];
    const parse = vi.fn((texts: readonly string[]) =>
      Promise.resolve(texts.map((text) => slateFields({ description: text }))),
    );

    const run = await parseQueue(rows, { parse, onRow: () => undefined });

    expect(parse.mock.calls[0]?.[0]).toEqual(["slate wait"]);
    expect(run.rows[0]?.slate).toBeNull();
    expect(run.rows[1]?.slate?.description).toBe("slate wait");
  });
});

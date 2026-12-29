import { describe, expect, it } from "vitest";

import {
  ExportReplySchema,
  HealthSchema,
  ParseResponseSchema,
  PickReplySchema,
  PredictionSchema,
  PredictResponseSchema,
  ProbeReplySchema,
  RenameApplyReplySchema,
  RenamePlanEntrySchema,
  RenamePlanReplySchema,
  RenameUndoReplySchema,
  SCHEMA_VERSION,
  ScanReplySchema,
  SlateFieldsSchema,
  TaxonomyEntrySchema,
  TranscriptSchema,
  isSupportedSchemaVersion,
} from "./schema.ts";

const health = {
  schema_version: 1,
  status: "ok",
  warm: true,
  ttucs_version: "0.3.0",
  ucs_version: "8.2.1",
  model: { name: "bow", version: "0.2.0", manifest_verified: true },
  offline: true,
  unknown_threshold: 0.4,
  category_threshold: 0.55,
};

const prediction = {
  cat_id: "DOORCreak",
  category: "DOOR",
  subcategory: "Creak",
  cat_short: "DOORCreak",
  category_full: "Doors",
  confidence: 0.91,
  decision: "confident",
  filename: "DOORCreak_Door Creak_NONE_NONE",
};

const slateFields = {
  raw_text: "door creak slow interior take two",
  description: "door creak slow",
  project: "harbour",
  location: "stage 4",
  microphones: ["MKH416"],
  mic_types: ["shotgun"],
  mic_setup: ["interior"],
  recorder: "Sound Devices 833",
  sample_rate: 48_000,
  bit_depth: "24",
  take: "2",
  scene: "12",
  slate: "12A",
  perspective: ["close"],
  date: "2026-12-25",
  creator: "NONE",
  notes: "wind off",
  unparsed: ["um"],
};

describe("isSupportedSchemaVersion", () => {
  it("accepts the version this client implements", () => {
    expect(isSupportedSchemaVersion(SCHEMA_VERSION)).toBe(true);
  });

  it("rejects a newer version", () => {
    expect(isSupportedSchemaVersion(SCHEMA_VERSION + 1)).toBe(false);
  });

  it("rejects a version below one", () => {
    expect(isSupportedSchemaVersion(0)).toBe(false);
  });
});

describe("HealthSchema", () => {
  it("parses a complete payload", () => {
    const parsed = HealthSchema.parse(health);

    expect(parsed.model.name).toBe("bow");
    expect(parsed.offline).toBe(true);
  });

  it("rejects a status other than ok", () => {
    const result = HealthSchema.safeParse({ ...health, status: "degraded" });

    expect(result.success).toBe(false);
  });

  it("rejects a missing required field", () => {
    const { warm: _warm, ...withoutWarm } = health;

    expect(HealthSchema.safeParse(withoutWarm).success).toBe(false);
  });

  it("accepts an absent optional limits block", () => {
    const parsed = HealthSchema.parse(health);

    expect(parsed.limits).toBeUndefined();
  });

  it("accepts a null manifest error", () => {
    const parsed = HealthSchema.parse({
      ...health,
      model: { ...health.model, manifest_error: null },
    });

    expect(parsed.model.manifest_error).toBeNull();
  });
});

describe("PredictionSchema", () => {
  it("parses a minimal prediction", () => {
    const parsed = PredictionSchema.parse(prediction);

    expect(parsed.cat_id).toBe("DOORCreak");
    expect(parsed.alternatives).toBeUndefined();
  });

  it("rejects an unknown decision", () => {
    const result = PredictionSchema.safeParse({ ...prediction, decision: "maybe" });

    expect(result.success).toBe(false);
  });

  it("rejects a confidence that is not a number", () => {
    const result = PredictionSchema.safeParse({ ...prediction, confidence: "high" });

    expect(result.success).toBe(false);
  });

  it("parses alternatives and categories when present", () => {
    const parsed = PredictionSchema.parse({
      ...prediction,
      alternatives: [
        {
          cat_id: "DOORSlid",
          category: "DOOR",
          subcategory: "Slide",
          cat_short: "DOORSlid",
          confidence: 0.05,
        },
      ],
      categories: [{ category: "DOOR", confidence: 0.96 }],
    });

    expect(parsed.alternatives).toHaveLength(1);
    expect(parsed.categories?.[0]?.category).toBe("DOOR");
  });

  it("parses a prediction carrying a slate", () => {
    const parsed = PredictionSchema.parse({ ...prediction, slate: slateFields });

    expect(parsed.slate?.raw_text).toBe("door creak slow interior take two");
    expect(parsed.slate?.sample_rate).toBe(48_000);
  });
});

describe("PredictResponseSchema", () => {
  it("parses an envelope with one prediction", () => {
    const parsed = PredictResponseSchema.parse({
      schema_version: 1,
      predictions: [prediction],
    });

    expect(parsed.predictions).toHaveLength(1);
  });

  it("rejects a bare list, which is the shape the server must not send", () => {
    expect(PredictResponseSchema.safeParse([prediction]).success).toBe(false);
  });

  it("rejects a non-integer schema version", () => {
    const result = PredictResponseSchema.safeParse({
      schema_version: 1.5,
      predictions: [],
    });

    expect(result.success).toBe(false);
  });
});

describe("SlateFieldsSchema", () => {
  it("parses every contract field", () => {
    const parsed = SlateFieldsSchema.parse(slateFields);

    expect(parsed.description).toBe("door creak slow");
    expect(parsed.microphones).toEqual(["MKH416"]);
    expect(parsed.unparsed).toEqual(["um"]);
  });

  it("accepts a slate with only the required fields", () => {
    const parsed = SlateFieldsSchema.parse({ raw_text: "a door", description: "a door" });

    expect(parsed.project).toBeUndefined();
    expect(parsed.microphones).toBeUndefined();
  });

  it("accepts a null optional field", () => {
    const parsed = SlateFieldsSchema.parse({
      raw_text: "a door",
      description: "a door",
      take: null,
      notes: null,
    });

    expect(parsed.take).toBeNull();
  });

  it("rejects a slate without a raw_text", () => {
    const { raw_text: _rawText, ...withoutRawText } = slateFields;

    expect(SlateFieldsSchema.safeParse(withoutRawText).success).toBe(false);
  });

  it("rejects a non-integer sample rate", () => {
    const result = SlateFieldsSchema.safeParse({ ...slateFields, sample_rate: 48_000.5 });

    expect(result.success).toBe(false);
  });

  it("rejects a negative sample rate", () => {
    const result = SlateFieldsSchema.safeParse({ ...slateFields, sample_rate: -1 });

    expect(result.success).toBe(false);
  });

  it("rejects a null microphones list", () => {
    const result = SlateFieldsSchema.safeParse({ ...slateFields, microphones: null });

    expect(result.success).toBe(false);
  });
});

describe("ParseResponseSchema", () => {
  it("parses a real parse reply", () => {
    const parsed = ParseResponseSchema.parse({ schema_version: 1, slates: [slateFields] });

    expect(parsed.slates).toHaveLength(1);
    expect(parsed.slates[0]?.raw_text).toBe("door creak slow interior take two");
    expect(parsed.slates[0]?.recorder).toBe("Sound Devices 833");
  });

  it("parses an empty reply", () => {
    const parsed = ParseResponseSchema.parse({ schema_version: 1, slates: [] });

    expect(parsed.slates).toHaveLength(0);
  });

  it("rejects a slate missing the description", () => {
    const { description: _description, ...withoutDescription } = slateFields;

    expect(
      ParseResponseSchema.safeParse({ schema_version: 1, slates: [withoutDescription] }).success,
    ).toBe(false);
  });
});

describe("ScanReplySchema", () => {
  it("parses a complete reply", () => {
    const parsed = ScanReplySchema.parse({
      root: "/slates",
      files: [{ path: "/slates/take.wav", name: "take.wav" }],
      skipped: [{ path: "/slates/notes.txt", reason: "extension" }],
      unreadable: [{ path: "/slates/locked", message: "permission denied" }],
    });

    expect(parsed.files[0]?.name).toBe("take.wav");
    expect(parsed.skipped[0]?.reason).toBe("extension");
    expect(parsed.unreadable[0]?.message).toBe("permission denied");
  });

  it("parses an empty reply", () => {
    const parsed = ScanReplySchema.parse({
      root: "/slates",
      files: [],
      skipped: [],
      unreadable: [],
    });

    expect(parsed.files).toHaveLength(0);
  });

  it("rejects a file without a name", () => {
    const result = ScanReplySchema.safeParse({
      root: "/slates",
      files: [{ path: "/slates/take.wav" }],
      skipped: [],
      unreadable: [],
    });

    expect(result.success).toBe(false);
  });
});

describe("ProbeReplySchema", () => {
  it("parses a reply with a bit depth", () => {
    const parsed = ProbeReplySchema.parse({
      path: "/slates/take.wav",
      source: {
        format: "WAVE",
        sample_rate: 48_000,
        channels: 2,
        layout: "stereo",
        bits_per_sample: 24,
        duration_seconds: 1.5,
      },
    });

    expect(parsed.source.bits_per_sample).toBe(24);
    expect(parsed.source.duration_seconds).toBe(1.5);
  });

  it("accepts a null bit depth", () => {
    const parsed = ProbeReplySchema.parse({
      path: "/slates/take.wav",
      source: {
        format: "WAVE",
        sample_rate: 48_000,
        channels: 1,
        layout: "mono",
        bits_per_sample: null,
        duration_seconds: 0,
      },
    });

    expect(parsed.source.bits_per_sample).toBeNull();
  });

  it("accepts a null duration", () => {
    const parsed = ProbeReplySchema.parse({
      path: "/slates/take.wav",
      source: {
        format: "WAVE",
        sample_rate: 48_000,
        channels: 1,
        layout: "mono",
        bits_per_sample: 16,
        duration_seconds: null,
      },
    });

    expect(parsed.source.duration_seconds).toBeNull();
  });

  it("rejects a non-integer sample rate", () => {
    const result = ProbeReplySchema.safeParse({
      path: "/slates/take.wav",
      source: {
        format: "WAVE",
        sample_rate: 48_000.5,
        channels: 2,
        layout: "stereo",
        bits_per_sample: 24,
        duration_seconds: 1.5,
      },
    });

    expect(result.success).toBe(false);
  });
});

describe("TaxonomyEntrySchema", () => {
  it("parses an entry without an explanation", () => {
    const parsed = TaxonomyEntrySchema.parse({
      cat_id: "WNDWSlam",
      category: "WNDW",
      subcategory: "Slam",
      cat_short: "WNDWSlam",
    });

    expect(parsed.explanation).toBeUndefined();
  });

  it("parses an entry with an explanation", () => {
    const parsed = TaxonomyEntrySchema.parse({
      cat_id: "WNDWSlam",
      category: "WNDW",
      subcategory: "Slam",
      cat_short: "WNDWSlam",
      explanation: "A window slam",
    });

    expect(parsed.explanation).toBe("A window slam");
  });

  it("rejects an entry without a cat_id", () => {
    expect(
      TaxonomyEntrySchema.safeParse({
        category: "WNDW",
        subcategory: "Slam",
        cat_short: "WNDWSlam",
      }).success,
    ).toBe(false);
  });

  it("rejects an entry without a cat_short", () => {
    expect(
      TaxonomyEntrySchema.safeParse({
        cat_id: "WNDWSlam",
        category: "WNDW",
        subcategory: "Slam",
      }).success,
    ).toBe(false);
  });
});

describe("PickReplySchema", () => {
  it("parses a cancelled picker as a null path", () => {
    const parsed = PickReplySchema.parse({ path: null });

    expect(parsed.path).toBeNull();
  });

  it("parses a chosen path", () => {
    const parsed = PickReplySchema.parse({ path: "/slates" });

    expect(parsed.path).toBe("/slates");
  });

  it("rejects a reply without a path", () => {
    expect(PickReplySchema.safeParse({}).success).toBe(false);
  });
});

describe("TranscriptSchema", () => {
  it("parses the segments whisper produced", () => {
    const parsed = TranscriptSchema.parse({
      segments: [{ start_ms: 0, end_ms: 900, text: "door creak" }],
    });

    expect(parsed.segments[0]?.end_ms).toBe(900);
    expect(parsed.segments[0]?.text).toBe("door creak");
  });

  it("rejects a negative offset", () => {
    const result = TranscriptSchema.safeParse({
      segments: [{ start_ms: -1, end_ms: 0, text: "door" }],
    });

    expect(result.success).toBe(false);
  });

  it("rejects a non-integer offset", () => {
    const result = TranscriptSchema.safeParse({
      segments: [{ start_ms: 0.5, end_ms: 0, text: "door" }],
    });

    expect(result.success).toBe(false);
  });
});

describe("RenamePlanEntrySchema", () => {
  it("parses an actionable row whose skip and reason are null", () => {
    const parsed = RenamePlanEntrySchema.parse({
      from: "/slates/a.wav",
      to: "/slates/x.wav",
      skip: null,
      reason: null,
    });

    expect(parsed.skip).toBeNull();
    expect(parsed.reason).toBeNull();
  });

  it("parses a blocked row with its skip identifier", () => {
    const parsed = RenamePlanEntrySchema.parse({
      from: "/slates/a.wav",
      to: "/slates/b.wav",
      skip: "collision_with_existing",
      reason: "b.wav already exists",
    });

    expect(parsed.skip).toBe("collision_with_existing");
  });

  it("accepts a row that omits skip and reason", () => {
    const parsed = RenamePlanEntrySchema.parse({ from: "/slates/a.wav", to: "/slates/x.wav" });

    expect(parsed.skip).toBeUndefined();
  });

  it("rejects a row without a from", () => {
    expect(RenamePlanEntrySchema.safeParse({ to: "/slates/x.wav" }).success).toBe(false);
  });

  it("rejects an empty skip identifier", () => {
    const result = RenamePlanEntrySchema.safeParse({
      from: "/slates/a.wav",
      to: "/slates/b.wav",
      skip: "",
      reason: null,
    });

    expect(result.success).toBe(false);
  });
});

describe("RenamePlanReplySchema", () => {
  it("parses a plan with one blocked row", () => {
    const parsed = RenamePlanReplySchema.parse({
      directory: "/slates",
      entries: [
        {
          from: "/slates/a.wav",
          to: "/slates/b.wav",
          skip: "collision_with_existing",
          reason: "b.wav already exists",
        },
      ],
      actionable: 0,
      blocked: 1,
    });

    expect(parsed.blocked).toBe(1);
    expect(parsed.entries[0]?.skip).toBe("collision_with_existing");
  });

  it("rejects a negative actionable count", () => {
    const result = RenamePlanReplySchema.safeParse({
      directory: "/slates",
      entries: [],
      actionable: -1,
      blocked: 0,
    });

    expect(result.success).toBe(false);
  });
});

describe("RenameApplyReplySchema", () => {
  it("parses an apply that renamed nothing and wrote no journal", () => {
    const parsed = RenameApplyReplySchema.parse({ renamed: 0, blocked: 1, journal: "" });

    expect(parsed.journal).toBe("");
  });

  it("rejects a reply without a journal", () => {
    expect(RenameApplyReplySchema.safeParse({ renamed: 0, blocked: 0 }).success).toBe(false);
  });
});

describe("RenameUndoReplySchema", () => {
  it("parses an undo that restored every name", () => {
    const parsed = RenameUndoReplySchema.parse({ restored: 2, already_restored: 0 });

    expect(parsed.restored).toBe(2);
  });

  it("rejects a non-integer count", () => {
    const result = RenameUndoReplySchema.safeParse({ restored: 1.5, already_restored: 0 });

    expect(result.success).toBe(false);
  });
});

describe("ExportReplySchema", () => {
  it("parses the byte count the shell wrote", () => {
    expect(ExportReplySchema.parse(5)).toBe(5);
  });

  it("rejects a negative byte count", () => {
    expect(ExportReplySchema.safeParse(-1).success).toBe(false);
  });

  it("rejects a byte count that is not a number", () => {
    expect(ExportReplySchema.safeParse("5").success).toBe(false);
  });
});

import { describe, expect, it } from "vitest";

import {
  applyEdits,
  blockedGroups,
  commonDirectory,
  nameDiff,
  parentDirectory,
  planRequest,
  renameRequests,
  renameRows,
  skipLabel,
  summarisePlan,
  unpredictedCount,
  withEdit,
  type RenameEdit,
  type RenameRow,
} from "./rename.ts";
import { NONE, type FilenameDefaults } from "./filename.ts";
import type { ReviewRow } from "./queue.ts";
import type { Prediction, RenamePlanEntry, RenamePlanReply } from "./schema.ts";

function prediction(overrides: Partial<Prediction> = {}): Prediction {
  return {
    cat_id: "DOORCreak",
    category: "DOORS",
    subcategory: "Creak",
    cat_short: "DOORCreak",
    category_full: "Doors",
    confidence: 0.5,
    decision: "confident",
    fx_name: "Wooden Door Creak Slow",
    filename: "DOORCreak_Wooden Door Creak Slow_NONE_NONE",
    ...overrides,
  };
}

function row(overrides: Partial<ReviewRow> = {}): ReviewRow {
  return {
    id: "/slates/take-01.wav",
    fileName: "take-01.wav",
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

function defaults(overrides: Partial<FilenameDefaults> = {}): FilenameDefaults {
  return {
    creator: "ThickAsThieves",
    source: "MKH416",
    template: "{catId}_{fxName}_{creator}_{source}",
    ...overrides,
  };
}

function entry(overrides: Partial<RenamePlanEntry> = {}): RenamePlanEntry {
  return {
    from: "/slates/take-01.wav",
    to: "/slates/DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
    skip: null,
    reason: null,
    ...overrides,
  };
}

function reply(entries: readonly RenamePlanEntry[]): RenamePlanReply {
  const blocked = entries.filter((candidate) => candidate.skip !== null).length;
  return {
    directory: "/slates",
    entries: [...entries],
    actionable: entries.length - blocked,
    blocked,
  };
}

function edits(entries: readonly [string, RenameEdit][]): ReadonlyMap<string, RenameEdit> {
  return new Map(entries);
}

function named(rows: readonly RenameRow[], id: string): RenameRow {
  const found = rows.find((candidate) => candidate.id === id);
  if (found === undefined) throw new Error(`no row ${id}`);
  return found;
}

describe("renameRows", () => {
  it("builds the name from the prediction and the settings defaults", () => {
    const rows = renameRows([row()], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
    );
  });

  it("uses NONE when the settings hold no creator or source", () => {
    const rows = renameRows([row()], defaults({ creator: "", source: "" }));

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      `DOORCreak_Wooden Door Creak Slow_${NONE}_${NONE}`,
    );
  });

  it("falls back to the short category when the prediction has no fx_name", () => {
    const rows = renameRows([row({ prediction: prediction({ fx_name: undefined }) })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toContain("_DOORCreak_");
  });

  it("includes every predicted row by default", () => {
    const rows = renameRows([row()], defaults());

    expect(named(rows, "/slates/take-01.wav").included).toBe(true);
  });

  it("leaves out a row with no prediction", () => {
    const rows = renameRows(
      [row(), row({ id: "/slates/take-02.wav", prediction: null })],
      defaults(),
    );

    expect(rows.map((candidate) => candidate.id)).toEqual(["/slates/take-01.wav"]);
  });

  it("reports a built name as valid", () => {
    const rows = renameRows([row()], defaults());

    expect(named(rows, "/slates/take-01.wav").verdict).toEqual({ ok: true });
  });
});

describe("unpredictedCount", () => {
  it("counts the rows with no prediction", () => {
    const rows = [row(), row({ id: "/slates/b.wav", prediction: null })];

    expect(unpredictedCount(rows)).toBe(1);
  });

  it("counts nothing when every row has a prediction", () => {
    expect(unpredictedCount([row()])).toBe(0);
  });
});

describe("applyEdits", () => {
  it("drops an excluded row from the requests", () => {
    const base = renameRows([row()], defaults());

    const rows = applyEdits(base, edits([["/slates/take-01.wav", { included: false }]]));

    expect(named(rows, "/slates/take-01.wav").included).toBe(false);
    expect(renameRequests(rows)).toEqual([]);
  });

  it("replaces the built name with the edited one", () => {
    const base = renameRows([row()], defaults());

    const rows = applyEdits(
      base,
      edits([["/slates/take-01.wav", { name: "DOORCreak_Short_NONE_NONE" }]]),
    );

    expect(named(rows, "/slates/take-01.wav").name).toBe("DOORCreak_Short_NONE_NONE");
  });

  it("revalidates an edited name", () => {
    const base = renameRows([row()], defaults());

    const rows = applyEdits(base, edits([["/slates/take-01.wav", { name: "a:b" }]]));

    expect(named(rows, "/slates/take-01.wav").verdict).toEqual({
      ok: false,
      reason: 'A file name cannot contain \\ / : * ? " < > |.',
    });
  });

  it("keeps an edit for a row that is not in the base list", () => {
    const rows = applyEdits([], edits([["/slates/gone.wav", { included: false }]]));

    expect(rows).toEqual([]);
  });

  it("leaves a row without an edit untouched", () => {
    const base = renameRows([row()], defaults());

    const rows = applyEdits(base, edits([["/slates/other.wav", { name: "x" }]]));

    expect(named(rows, "/slates/take-01.wav").name).toBe(base[0]?.name);
  });
});

describe("withEdit", () => {
  it("merges a second edit into the first", () => {
    const first = withEdit(new Map(), "/slates/take-01.wav", { included: false });
    const second = withEdit(first, "/slates/take-01.wav", { name: "DOORCreak_Short_NONE_NONE" });

    expect(second.get("/slates/take-01.wav")).toEqual({
      included: false,
      name: "DOORCreak_Short_NONE_NONE",
    });
  });

  it("does not change the map it was given", () => {
    const first = new Map<string, RenameEdit>();

    withEdit(first, "/slates/take-01.wav", { included: false });

    expect(first.size).toBe(0);
  });
});

describe("renameRequests", () => {
  it("builds one request per included row", () => {
    const rows = renameRows([row()], defaults());

    expect(renameRequests(rows)).toEqual([
      {
        from: "/slates/take-01.wav",
        to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
      },
    ]);
  });

  it("sends an edited name the local validator rejects, so the plan decides", () => {
    const base = renameRows([row()], defaults());
    const rows = applyEdits(base, edits([["/slates/take-01.wav", { name: "a:b" }]]));

    expect(renameRequests(rows)).toEqual([{ from: "/slates/take-01.wav", to: "a:b" }]);
  });
});

describe("planRequest", () => {
  it("refuses subfolders and carries the directory", () => {
    const rows = renameRows([row()], defaults());

    expect(planRequest("/slates", rows)).toEqual({
      directory: "/slates",
      requests: [{ from: "/slates/take-01.wav", to: rows[0]?.name }],
      allow_subfolders: false,
    });
  });
});

describe("parentDirectory", () => {
  it("reads the folder of a POSIX path", () => {
    expect(parentDirectory("/slates/take-01.wav")).toBe("/slates");
  });

  it("reads the folder of a Windows path", () => {
    expect(parentDirectory("C:\\slates\\take-01.wav")).toBe("C:\\slates");
  });

  it("keeps the separator of a drive root", () => {
    expect(parentDirectory("C:\\take-01.wav")).toBe("C:\\");
  });

  it("reads the root of a POSIX path", () => {
    expect(parentDirectory("/take-01.wav")).toBe("/");
  });

  it("returns null for a bare file name", () => {
    expect(parentDirectory("take-01.wav")).toBeNull();
  });
});

describe("commonDirectory", () => {
  it("returns the folder every row shares", () => {
    expect(commonDirectory(["/slates/a.wav", "/slates/b.wav"])).toBe("/slates");
  });

  it("returns null when the rows span two folders", () => {
    expect(commonDirectory(["/slates/a.wav", "/other/b.wav"])).toBeNull();
  });

  it("returns null for no rows", () => {
    expect(commonDirectory([])).toBeNull();
  });
});

describe("nameDiff", () => {
  it("marks the changed part of a name", () => {
    expect(nameDiff("take-01.wav", "DOORCreak_Wooden Door Creak Slow_NONE_NONE")).toEqual({
      from: "take-01.wav",
      to: "DOORCreak_Wooden Door Creak Slow_NONE_NONE",
      differs: true,
      prefix: "",
      fromChanged: "take-01.wav",
      toChanged: "DOORCreak_Wooden Door Creak Slow_NONE_NONE",
      suffix: "",
    });
  });

  it("keeps the shared head and tail out of the changed part", () => {
    expect(nameDiff("DOORCreak_Old_NONE_NONE", "DOORCreak_New_NONE_NONE")).toEqual({
      from: "DOORCreak_Old_NONE_NONE",
      to: "DOORCreak_New_NONE_NONE",
      differs: true,
      prefix: "DOORCreak_",
      fromChanged: "Old",
      toChanged: "New",
      suffix: "_NONE_NONE",
    });
  });

  it("reports an unchanged name as not differing", () => {
    expect(nameDiff("a.wav", "a.wav")).toEqual({
      from: "a.wav",
      to: "a.wav",
      differs: false,
      prefix: "a.wav",
      fromChanged: "",
      toChanged: "",
      suffix: "",
    });
  });

  it("marks an added trailing space as the whole change", () => {
    expect(nameDiff("a.wav", "a.wav ")).toMatchObject({
      prefix: "a.wav",
      fromChanged: "",
      toChanged: " ",
      suffix: "",
    });
  });

  it("marks an empty new name as the whole change", () => {
    expect(nameDiff("a.wav", "")).toMatchObject({
      prefix: "",
      fromChanged: "a.wav",
      toChanged: "",
      suffix: "",
    });
  });
});

describe("skipLabel", () => {
  it("names every skip identifier the tagger can report", () => {
    expect(skipLabel("unchanged")).toBe("Already has this name");
    expect(skipLabel("invalid_name")).toBe("Invalid name");
    expect(skipLabel("too_long")).toBe("Name is too long");
    expect(skipLabel("subfolder")).toBe("Name contains a folder");
    expect(skipLabel("collision_with_existing")).toBe("Name already exists");
    expect(skipLabel("collision_within_plan")).toBe("Two rows want the same name");
    expect(skipLabel("duplicate_source")).toBe("Same file twice");
  });

  it("keeps an unknown identifier visible", () => {
    expect(skipLabel("some_future_reason")).toBe("some_future_reason");
  });
});

describe("blockedGroups", () => {
  it("groups two rows that want the same name", () => {
    const groups = blockedGroups([
      entry({ skip: "collision_within_plan", reason: "another file in this plan also becomes x" }),
      entry({
        from: "/slates/take-02.wav",
        skip: "collision_within_plan",
        reason: "another file in this plan also becomes x",
      }),
    ]);

    expect(groups).toEqual([
      {
        skip: "collision_within_plan",
        label: "Two rows want the same name",
        count: 2,
        reasons: ["another file in this plan also becomes x"],
      },
    ]);
  });

  it("groups a name that already exists on disk", () => {
    const groups = blockedGroups([
      entry({
        skip: "collision_with_existing",
        reason: "/slates/DOORCreak_x_NONE_NONE already exists",
      }),
    ]);

    expect(groups).toEqual([
      {
        skip: "collision_with_existing",
        label: "Name already exists",
        count: 1,
        reasons: ["/slates/DOORCreak_x_NONE_NONE already exists"],
      },
    ]);
  });

  it("groups an invalid name with the reason the tagger gave", () => {
    const groups = blockedGroups([
      entry({ skip: "invalid_name", reason: "invalid name: the character ':' is not allowed" }),
    ]);

    expect(groups).toEqual([
      {
        skip: "invalid_name",
        label: "Invalid name",
        count: 1,
        reasons: ["invalid name: the character ':' is not allowed"],
      },
    ]);
  });

  it("groups a reserved device name under invalid_name", () => {
    const groups = blockedGroups([
      entry({ skip: "invalid_name", reason: "invalid name: CON is a reserved device name" }),
    ]);

    expect(groups[0]?.skip).toBe("invalid_name");
    expect(groups[0]?.reasons).toEqual(["invalid name: CON is a reserved device name"]);
  });

  it("groups a too-long name with its byte count", () => {
    const groups = blockedGroups([
      entry({ skip: "too_long", reason: "name is 300 bytes, over the limit" }),
    ]);

    expect(groups).toEqual([
      {
        skip: "too_long",
        label: "Name is too long",
        count: 1,
        reasons: ["name is 300 bytes, over the limit"],
      },
    ]);
  });

  it("keeps two different invalid names apart", () => {
    const groups = blockedGroups([
      entry({ skip: "invalid_name", reason: "invalid name: the name is empty" }),
      entry({
        from: "/slates/take-02.wav",
        skip: "invalid_name",
        reason: "invalid name: the character ':' is not allowed",
      }),
    ]);

    expect(groups[0]?.count).toBe(2);
    expect(groups[0]?.reasons).toEqual([
      "invalid name: the name is empty",
      "invalid name: the character ':' is not allowed",
    ]);
  });

  it("ignores an actionable entry", () => {
    expect(blockedGroups([entry()])).toEqual([]);
  });

  it("keeps the order the plan reported", () => {
    const groups = blockedGroups([
      entry({ skip: "too_long", reason: "name is 300 bytes, over the limit" }),
      entry({ skip: "unchanged", reason: "already has this name" }),
    ]);

    expect(groups.map((group) => group.skip)).toEqual(["too_long", "unchanged"]);
  });

  it("falls back to the identifier when a reason is missing", () => {
    const groups = blockedGroups([entry({ skip: "subfolder", reason: null })]);

    expect(groups[0]?.reasons).toEqual(["subfolder"]);
  });
});

describe("summarisePlan", () => {
  it("counts the actionable and blocked rows", () => {
    const summary = summarisePlan(
      reply([
        entry(),
        entry({ from: "/slates/take-02.wav", skip: "too_long", reason: "name is 300 bytes" }),
      ]),
    );

    expect(summary.actionable).toBe(1);
    expect(summary.blocked).toBe(1);
    expect(summary.groups.map((group) => group.skip)).toEqual(["too_long"]);
  });

  it("counts an empty plan as actionable", () => {
    expect(summarisePlan(reply([]))).toEqual({ actionable: 0, blocked: 0, groups: [] });
  });
});

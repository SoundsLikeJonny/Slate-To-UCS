import { describe, expect, it } from "vitest";

import {
  UNDO_BLOCKED,
  WOULD_OVERWRITE,
  applyEdits,
  applyRequest,
  appliedSentence,
  baseName,
  blockedEntries,
  blockedGroups,
  commonDirectory,
  createdStamp,
  moreBlockedSentence,
  nameDiff,
  parentDirectory,
  planRequest,
  renameFailure,
  renameRequests,
  renameRows,
  skipLabel,
  summarisePlan,
  undoneSentence,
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

function reply(
  entries: readonly RenamePlanEntry[],
  totals?: { readonly actionable: number; readonly blocked: number },
): RenamePlanReply {
  const blocked = entries.filter(
    (candidate) => candidate.skip !== null && candidate.skip !== undefined,
  ).length;
  return {
    directory: "/slates",
    entries: [...entries],
    actionable: totals?.actionable ?? entries.length - blocked,
    blocked: totals?.blocked ?? blocked,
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
      "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
    );
  });

  it("uses NONE when the settings hold no creator or source", () => {
    const rows = renameRows([row()], defaults({ creator: "", source: "" }));

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      `DOORCreak_Wooden Door Creak Slow_${NONE}_${NONE}.wav`,
    );
  });

  it("falls back to the short category when the prediction has no fx_name", () => {
    const rows = renameRows([row({ prediction: prediction({ fx_name: undefined }) })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "DOORCreak_DOORCreak_ThickAsThieves_MKH416.wav",
    );
  });

  it("builds the name from the override when the row has one", () => {
    const rows = renameRows([row({ override: "GLASSBreak" })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "GLASSBreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
    );
  });

  it("keeps a row whose override supplies the only CatID", () => {
    const rows = renameRows([row({ prediction: null, override: "GLASSBreak" })], defaults());

    expect(rows.map((candidate) => candidate.id)).toEqual(["/slates/take-01.wav"]);
    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "GLASSBreak_GLASSBreak_ThickAsThieves_MKH416.wav",
    );
  });

  it("builds an empty name when the template is empty", () => {
    const rows = renameRows([row()], defaults({ template: "" }));

    expect(named(rows, "/slates/take-01.wav").name).toBe("");
  });

  it("keeps the extension of the source file", () => {
    const rows = renameRows([row({ fileName: "take-01.WAV" })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.WAV",
    );
  });

  it("keeps only the part after the last dot of a name with several dots", () => {
    const rows = renameRows([row({ fileName: "take-01.tar.gz" })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.gz",
    );
  });

  it("adds no extension to a name that has none", () => {
    const rows = renameRows([row({ fileName: "take-01" })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
    );
  });

  it("adds no extension to a name that ends with a dot", () => {
    const rows = renameRows([row({ fileName: "take-01." })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
    );
  });

  it("adds no extension to a dot file", () => {
    const rows = renameRows([row({ fileName: ".take-01" })], defaults());

    expect(named(rows, "/slates/take-01.wav").name).toBe(
      "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
    );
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

  it("does not count a row whose override supplies a CatID", () => {
    const rows = [row({ id: "/slates/b.wav", prediction: null, override: "GLASSBreak" })];

    expect(unpredictedCount(rows)).toBe(0);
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

  it("does not resurrect a row that is not in the base list", () => {
    const base = renameRows([row()], defaults());

    const rows = applyEdits(
      base,
      edits([
        ["/slates/gone.wav", { included: false }],
        ["/slates/take-01.wav", { name: "DOORCreak_Short_NONE_NONE.wav" }],
      ]),
    );

    expect(rows.map((candidate) => candidate.id)).toEqual(["/slates/take-01.wav"]);
    expect(named(rows, "/slates/take-01.wav").name).toBe("DOORCreak_Short_NONE_NONE.wav");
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
        to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
      },
    ]);
  });

  it("keeps the queue order", () => {
    const rows = renameRows(
      [
        row({ id: "/slates/b.wav", fileName: "b.wav" }),
        row({ id: "/slates/a.wav", fileName: "a.wav" }),
      ],
      defaults(),
    );

    expect(renameRequests(rows).map((request) => request.from)).toEqual([
      "/slates/b.wav",
      "/slates/a.wav",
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

  it("allows subfolders when the recordist opts in", () => {
    const rows = renameRows([row()], defaults());

    expect(planRequest("/slates", rows, true)).toEqual({
      directory: "/slates",
      requests: [{ from: "/slates/take-01.wav", to: rows[0]?.name }],
      allow_subfolders: true,
    });
  });
});

describe("baseName", () => {
  it("reads the last segment of a POSIX path", () => {
    expect(baseName("/slates/take-01.wav")).toBe("take-01.wav");
  });

  it("reads the last segment of a Windows path", () => {
    expect(baseName("C:\\slates\\take-01.wav")).toBe("take-01.wav");
  });

  it("returns a bare file name unchanged", () => {
    expect(baseName("take-01.wav")).toBe("take-01.wav");
  });

  it("returns an empty string for a path that ends with a separator", () => {
    expect(baseName("/slates/")).toBe("");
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

  it("returns null for a name that starts with a separator", () => {
    expect(parentDirectory("\\take-01.wav")).toBeNull();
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

  it("returns null for one path with no folder", () => {
    expect(commonDirectory(["take-01.wav"])).toBeNull();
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
  it("names the skip identifiers this build knows", () => {
    expect(skipLabel("unchanged")).toBe("Already has this name");
    expect(skipLabel("invalid_name")).toBe("Invalid name");
    expect(skipLabel("too_long")).toBe("Name is too long");
    expect(skipLabel("subfolder")).toBe("Name contains a folder");
    expect(skipLabel("collision_with_existing")).toBe("Name already exists");
    expect(skipLabel("collision_within_plan")).toBe("Two rows want the same name");
    expect(skipLabel("duplicate_source")).toBe("Same file twice");
    expect(skipLabel("no_file_name")).toBe("Path has no file name");
    expect(skipLabel("non_utf8_name")).toBe("File name is not valid UTF-8");
  });

  it("keeps an unknown identifier visible", () => {
    expect(skipLabel("some_future_reason")).toBe("some_future_reason");
  });
});

describe("blockedEntries", () => {
  it("keeps the entries that carry a skip", () => {
    const blocked = entry({ skip: "too_long", reason: "name is 300 bytes" });

    expect(blockedEntries([entry(), blocked])).toEqual([blocked]);
  });

  it("drops an entry whose skip is absent", () => {
    expect(blockedEntries([entry({ skip: undefined })])).toEqual([]);
  });

  it("returns only the blocked entries of a mixed plan", () => {
    const blocked = entry({ skip: "too_long", reason: "name is 300 bytes" });
    const other = entry({
      from: "/slates/take-02.wav",
      skip: "subfolder",
      reason: "name contains a directory",
    });

    expect(blockedEntries([entry(), blocked, other])).toHaveLength(2);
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

  it("keeps different invalid names apart", () => {
    const groups = blockedGroups([
      entry({ skip: "invalid_name", reason: "invalid name: the name is empty" }),
      entry({
        from: "/slates/take-02.wav",
        skip: "invalid_name",
        reason: "invalid name: the character ':' is not allowed",
      }),
      entry({
        from: "/slates/take-03.wav",
        skip: "invalid_name",
        reason: "invalid name: CON is a reserved device name",
      }),
    ]);

    expect(groups[0]?.count).toBe(3);
    expect(groups[0]?.reasons).toEqual([
      "invalid name: the name is empty",
      "invalid name: the character ':' is not allowed",
      "invalid name: CON is a reserved device name",
    ]);
  });

  it("ignores an actionable entry", () => {
    expect(blockedGroups([entry()])).toEqual([]);
  });

  it("ignores an entry whose skip is absent", () => {
    expect(blockedGroups([entry({ skip: undefined })])).toEqual([]);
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

  it("counts an empty plan as zero", () => {
    expect(summarisePlan(reply([]))).toEqual({ actionable: 0, blocked: 0, groups: [] });
  });

  it("counts an entry whose skip is absent as actionable", () => {
    const summary = summarisePlan(reply([entry({ skip: undefined })]));

    expect(summary.actionable).toBe(1);
    expect(summary.blocked).toBe(0);
  });

  it("counts the entries when the reply totals disagree", () => {
    const summary = summarisePlan(
      reply(
        [
          entry(),
          entry({ from: "/slates/take-02.wav", skip: "too_long", reason: "name is 300 bytes" }),
        ],
        { actionable: 7, blocked: 9 },
      ),
    );

    expect(summary.actionable).toBe(1);
    expect(summary.blocked).toBe(1);
  });
});

describe("createdStamp", () => {
  it("renders an ISO-8601 UTC second, the shape the CLI writes", () => {
    expect(createdStamp(new Date("2026-12-28T10:11:12.345Z"))).toBe("2026-12-28T10:11:12Z");
  });

  it("keeps the UTC day across a local offset", () => {
    expect(createdStamp(new Date("2026-01-01T00:00:00Z"))).toBe("2026-01-01T00:00:00Z");
  });
});

describe("applyRequest", () => {
  it("carries the included rows, the stamp and the subfolder flag", () => {
    const rows: RenameRow[] = [
      {
        id: "/slates/a.wav",
        fileName: "a.wav",
        included: true,
        name: "x.wav",
        verdict: { ok: true },
      },
      {
        id: "/slates/b.wav",
        fileName: "b.wav",
        included: false,
        name: "y.wav",
        verdict: { ok: true },
      },
    ];

    const request = applyRequest("/slates", rows, "2026-12-28T10:00:00Z", true);

    expect(request).toEqual({
      directory: "/slates",
      requests: [{ from: "/slates/a.wav", to: "x.wav" }],
      created: "2026-12-28T10:00:00Z",
      allow_subfolders: true,
    });
  });

  it("refuses a subfolder by default", () => {
    const rows = renameRows([row()], defaults());

    const request = applyRequest("/slates", rows, "t");

    expect(request.allow_subfolders).toBe(false);
  });
});

describe("appliedSentence", () => {
  it("names both counts when a row was blocked", () => {
    expect(appliedSentence({ renamed: 2, blocked: 1, journal: "/j" })).toBe(
      "Renamed 2 files, 1 blocked.",
    );
  });

  it("uses the singular for one renamed file", () => {
    expect(appliedSentence({ renamed: 1, blocked: 0, journal: "/j" })).toBe("Renamed 1 file.");
  });

  it("says nothing was renamed", () => {
    expect(appliedSentence({ renamed: 0, blocked: 2, journal: "" })).toBe(
      "Renamed 0 files, 2 blocked.",
    );
  });
});

describe("undoneSentence", () => {
  it("names the restored count", () => {
    expect(undoneSentence({ restored: 2, already_restored: 0 })).toBe("Restored 2 names.");
  });

  it("uses the singular for one restored name", () => {
    expect(undoneSentence({ restored: 1, already_restored: 0 })).toBe("Restored 1 name.");
  });

  it("says nothing was left to restore on a second undo", () => {
    expect(undoneSentence({ restored: 0, already_restored: 3 })).toBe(
      "Nothing to restore: 3 names were already back.",
    );
  });

  it("uses the singular for one name that was already back", () => {
    expect(undoneSentence({ restored: 0, already_restored: 1 })).toBe(
      "Nothing to restore: 1 name was already back.",
    );
  });

  it("names both counts when some were already back", () => {
    expect(undoneSentence({ restored: 1, already_restored: 2 })).toBe(
      "Restored 1 name; 2 were already back.",
    );
  });

  it("says nothing was left to restore on an empty journal", () => {
    expect(undoneSentence({ restored: 0, already_restored: 0 })).toBe("Nothing to restore.");
  });
});

describe("moreBlockedSentence", () => {
  it("uses the singular for one row", () => {
    expect(moreBlockedSentence(1)).toBe("1 more row was blocked at apply time.");
  });

  it("uses the plural for more than one row", () => {
    expect(moreBlockedSentence(2)).toBe("2 more rows were blocked at apply time.");
  });
});

describe("renameFailure", () => {
  it("names a refused overwrite", () => {
    const failure = renameFailure(
      new Error("/slates/x.wav already exists; refusing to overwrite"),
      "apply",
    );

    expect(failure.kind).toBe("would_overwrite");
    expect(failure.sentence).toContain(WOULD_OVERWRITE);
    expect(failure.sentence).toContain("/slates/x.wav");
  });

  it("names a blocked undo", () => {
    const failure = renameFailure(
      new Error("cannot restore /slates/a.wav: it already exists"),
      "undo",
    );

    expect(failure.kind).toBe("undo_blocked");
    expect(failure.sentence).toContain(UNDO_BLOCKED);
  });

  it("reads a blocked undo wherever the message carries it", () => {
    const failure = renameFailure(
      new Error("rename_undo failed: cannot restore /slates/a.wav: it already exists"),
      "undo",
    );

    expect(failure.kind).toBe("undo_blocked");
    expect(failure.sentence).toBe(
      `${UNDO_BLOCKED} rename_undo failed: cannot restore /slates/a.wav: it already exists`,
    );
    expect(failure.sentence).not.toContain("The undo stopped:");
  });

  it("reports an apply failure as a stop partway", () => {
    const failure = renameFailure(new Error("the disk is full"), "apply");

    expect(failure.kind).toBe("other");
    expect(failure.sentence).toBe("The rename stopped partway: the disk is full");
  });

  it("does not read a path that carries the undo wording as a blocked undo", () => {
    const failure = renameFailure(
      new Error("/slates/cannot restore me.wav: no space left on device"),
      "apply",
    );

    expect(failure.kind).toBe("other");
    expect(failure.sentence).toBe(
      "The rename stopped partway: /slates/cannot restore me.wav: no space left on device",
    );
  });

  it("reports an undo failure as a failed undo", () => {
    const failure = renameFailure(new Error("the journal is gone"), "undo");

    expect(failure.kind).toBe("other");
    expect(failure.sentence).toBe("The undo failed: the journal is gone");
  });

  it("reads a value that is not an Error", () => {
    expect(renameFailure("boom", "apply").sentence).toBe("The rename stopped partway: boom");
  });
});

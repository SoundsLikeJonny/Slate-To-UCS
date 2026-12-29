/**
 * The rename preview: what each row would be called, and what stops it.
 *
 * Everything here is a pure function over plain data, so the diff, the include and exclude
 * flags, the name edits and the blocked grouping are testable without rendering a component.
 * `app/RenamePanel.tsx` only calls into this module and renders the result.
 *
 * The plan itself is the tagger's, reached over `POST /rename/plan`. This module never
 * decides whether a name is acceptable: it builds the request and reads the reply, so the
 * preview and the apply that follows it cannot disagree about a collision.
 */
import {
  filenameFromSettings,
  validateFilename,
  type FilenameDefaults,
  type FilenameVerdict,
} from "./filename.ts";
import { effectiveCatId, type ReviewRow } from "./queue.ts";
import type {
  RenameApplyReply,
  RenamePlanEntry,
  RenamePlanReply,
  RenameUndoReply,
} from "./schema.ts";

/** One `{from, to}` pair, the shape `POST /rename/plan` takes. */
export interface RenameRequest {
  /** The file as it is on disk. */
  readonly from: string;
  /** The desired file name, without a directory. */
  readonly to: string;
}

/** The body `POST /rename/plan` takes. */
export interface RenamePlanRequest {
  /** The one folder the plan applies to. */
  readonly directory: string;
  /** One request per included row, in preview order. */
  readonly requests: readonly RenameRequest[];
  /** Whether a desired name may contain a subdirectory. */
  readonly allow_subfolders: boolean;
}

/** The body `POST /rename/apply` takes. */
export interface RenameApplyRequest {
  /** The one folder the apply runs in. */
  readonly directory: string;
  /** One request per included row, in preview order. */
  readonly requests: readonly RenameRequest[];
  /** The stamp the journal is named and dated with. */
  readonly created: string;
  /** Whether a desired name may contain a subdirectory. */
  readonly allow_subfolders: boolean;
}

/** The call the panel makes to plan a dry run, injected so a test needs no IPC bridge. */
export type RenamePlanner = (request: RenamePlanRequest) => Promise<RenamePlanReply>;

/** The call the panel makes to apply, injected so a test needs no IPC bridge. */
export type RenameApplier = (request: RenameApplyRequest) => Promise<RenameApplyReply>;

/** The call the panel makes to undo, injected so a test needs no IPC bridge. */
export type RenameUndoer = (journal: string) => Promise<RenameUndoReply>;

/** One row of the preview, as the user has left it. */
export interface RenameRow {
  /** Stable identity: the absolute path, which is the plan's `from`. */
  readonly id: string;
  /** The name the file has now. */
  readonly fileName: string;
  /** Whether the row is part of the plan. */
  readonly included: boolean;
  /** The name the row would get, built or edited. */
  readonly name: string;
  /** What {@link validateFilename} says about {@link name}. */
  readonly verdict: FilenameVerdict;
}

/** What the user changed about one row. An absent field keeps the built value. */
export interface RenameEdit {
  /** Whether the row is part of the plan. */
  readonly included?: boolean;
  /** The name the row would get. */
  readonly name?: string;
}

/** One row as the panel renders it: the old name, the new name and the changed span. */
export interface NameDiff {
  /** The name the file has now. */
  readonly from: string;
  /** The name it would get. */
  readonly to: string;
  /** Whether the two names differ. */
  readonly differs: boolean;
  /** The head both names share. */
  readonly prefix: string;
  /** The part of the old name that changed. */
  readonly fromChanged: string;
  /** The part of the new name that changed. */
  readonly toChanged: string;
  /** The tail both names share. */
  readonly suffix: string;
}

/** One skip identifier, with every row the plan blocked for it. */
export interface BlockedGroup {
  /** The identifier the tagger reported, for example `collision_within_plan`. */
  readonly skip: string;
  /** The sentence the summary shows for the identifier. */
  readonly label: string;
  /** How many rows carry the identifier. */
  readonly count: number;
  /** The distinct reasons the tagger gave, in the order the plan reported them. */
  readonly reasons: readonly string[];
}

/** The counts and the reasons above the row list. */
export interface RenameSummary {
  /** How many rows the plan would rename. */
  readonly actionable: number;
  /** How many rows the plan would leave alone. */
  readonly blocked: number;
  /** The blocked rows, grouped by skip identifier. */
  readonly groups: readonly BlockedGroup[];
}

/**
 * The sentence the summary shows for a skip identifier.
 *
 * The identifiers are the ones `crates/slate-tagger/src/plan.rs` reports, so a reason added
 * there needs a sentence here.
 */
const SKIP_LABELS: Readonly<Record<string, string>> = {
  unchanged: "Already has this name",
  invalid_name: "Invalid name",
  too_long: "Name is too long",
  subfolder: "Name contains a folder",
  collision_with_existing: "Name already exists",
  collision_within_plan: "Two rows want the same name",
  duplicate_source: "Same file twice",
  no_file_name: "Path has no file name",
  non_utf8_name: "File name is not valid UTF-8",
};

/**
 * The sentence for a skip identifier.
 *
 * An identifier this build does not know is shown as itself rather than as a blank cell, so
 * a tagger that adds a reason still tells the recordist something.
 */
export function skipLabel(skip: string): string {
  return SKIP_LABELS[skip] ?? skip;
}

/**
 * The folder a path sits in, or `null` when it names no folder.
 *
 * Both separators are read, because the queue holds paths from whichever platform the app
 * runs on. A drive root keeps its separator, so `C:\a.wav` sits in `C:\` and not in `C:`.
 */
export function parentDirectory(path: string): string | null {
  const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (cut < 0) {
    return null;
  }
  if (cut === 0) {
    return path.startsWith("/") ? "/" : null;
  }
  const parent = path.slice(0, cut);
  return parent.endsWith(":") ? `${parent}\\` : parent;
}

/**
 * The last segment of a path, which is the name the recordist sees.
 *
 * Both separators are read, for the same reason {@link parentDirectory} reads both: the
 * queue holds paths from whichever platform the app runs on. A path that ends with a
 * separator has no last segment and yields the empty string.
 */
export function baseName(path: string): string {
  const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return cut < 0 ? path : path.slice(cut + 1);
}

/**
 * The one folder every path sits in, or `null` when they do not share one.
 *
 * A plan applies to one directory, and the tagger joins each desired name onto it, so a
 * queue that spans two folders cannot be planned as one. Reporting `null` lets the panel say
 * so instead of writing every name into the first folder.
 */
export function commonDirectory(paths: readonly string[]): string | null {
  const first = paths[0];
  if (first === undefined) {
    return null;
  }
  const directory = parentDirectory(first);
  return paths.every((path) => parentDirectory(path) === directory) ? directory : null;
}

/** One preview row, with its verdict read from its name. */
function rowOf(id: string, fileName: string, included: boolean, name: string): RenameRow {
  return { id, fileName, included, name, verdict: validateFilename(name) };
}

/**
 * The extension of a file name, without the dot, or `null` when it has none.
 *
 * The rule is Rust's `Path::extension`, which `crates/slate-cli/src/scan.rs` uses to build
 * the same name: a name that starts with a dot and holds no other dot has no extension, and
 * the part after the last dot wins, so `take.tar.gz` keeps `gz`. A name that ends with a dot
 * yields the empty string, which {@link withExtension} treats as absent.
 */
function extensionOf(fileName: string): string | null {
  const dot = fileName.lastIndexOf(".");
  if (dot <= 0) {
    return null;
  }
  return fileName.slice(dot + 1);
}

/**
 * Append an extension to a built name.
 *
 * An absent or empty extension leaves the name alone, which is the rule the CLI applies, so
 * a file with no extension keeps a name with no extension.
 */
function withExtension(name: string, extension: string | null): string {
  if (name === "" || extension === null || extension === "") {
    return name;
  }
  return `${name}.${extension}`;
}

/**
 * Build one preview row per row that has a CatID, in queue order.
 *
 * The CatID is {@link effectiveCatId}, so a row the user overrode is named from the override
 * and agrees with the export. A row with neither a prediction nor an override has no CatID to
 * build a name from, so it is left out and counted by {@link unpredictedCount}. The name comes
 * from the settings-derived defaults, so the creator and source the recordist set are the ones
 * the preview shows, and it keeps the source file's extension, because the tagger joins the
 * name onto the folder verbatim.
 */
export function renameRows(
  rows: readonly ReviewRow[],
  defaults: FilenameDefaults,
): RenameRow[] {
  const preview: RenameRow[] = [];
  for (const row of rows) {
    const catId = effectiveCatId(row);
    if (catId === null) {
      continue;
    }
    const prediction = row.prediction;
    const fxName = prediction?.fx_name ?? prediction?.cat_short ?? catId;
    const name = withExtension(
      filenameFromSettings({ catId, fxName }, defaults),
      extensionOf(row.fileName),
    );
    preview.push(rowOf(row.id, row.fileName, true, name));
  }
  return preview;
}

/** How many rows have no CatID, so the panel can say what it left out. */
export function unpredictedCount(rows: readonly ReviewRow[]): number {
  return rows.filter((row) => effectiveCatId(row) === null).length;
}

/**
 * Apply the user's edits to the built rows.
 *
 * The verdict is recomputed from the final name, so an edit that makes a name invalid shows
 * its reason at once. An edit for a row the base list no longer holds is ignored: the row is
 * gone from the queue, and a stale edit must not resurrect it.
 */
export function applyEdits(
  base: readonly RenameRow[],
  edits: ReadonlyMap<string, RenameEdit>,
): RenameRow[] {
  return base.map((row) => {
    const edit = edits.get(row.id);
    if (edit === undefined) {
      return row;
    }
    return rowOf(row.id, row.fileName, edit.included ?? row.included, edit.name ?? row.name);
  });
}

/** Record one edit, leaving the map it was given unchanged. */
export function withEdit(
  edits: ReadonlyMap<string, RenameEdit>,
  id: string,
  edit: RenameEdit,
): ReadonlyMap<string, RenameEdit> {
  const next = new Map(edits);
  next.set(id, { ...edits.get(id), ...edit });
  return next;
}

/**
 * One request per included row, in preview order.
 *
 * A name the local validator rejects is still sent, because the tagger owns the rules: it
 * also refuses reserved device names, over-long names and a name that escapes the folder.
 * Sending the row keeps one authority for "blocked" and shows the recordist what an apply
 * would do with that name.
 */
export function renameRequests(rows: readonly RenameRow[]): RenameRequest[] {
  return rows
    .filter((row) => row.included)
    .map((row) => ({ from: row.id, to: row.name }));
}

/** The body `POST /rename/plan` takes for these rows. */
export function planRequest(
  directory: string,
  rows: readonly RenameRow[],
  allowSubfolders = false,
): RenamePlanRequest {
  return {
    directory,
    requests: renameRequests(rows),
    allow_subfolders: allowSubfolders,
  };
}

/**
 * The body `POST /rename/apply` takes for these rows.
 *
 * It carries the same requests the preview planned, so the apply cannot rename a row the
 * recordist excluded or a name they did not see. The subfolder flag defaults to false, which
 * is the tagger's default and the only value the preview ever sends without an opt-in.
 */
export function applyRequest(
  directory: string,
  rows: readonly RenameRow[],
  created: string,
  allowSubfolders = false,
): RenameApplyRequest {
  return { ...planRequest(directory, rows, allowSubfolders), created };
}

/**
 * The stamp an apply writes into the journal, as `YYYY-MM-DDTHH:MM:SSZ`.
 *
 * It matches `format_utc` in `crates/slate-cli/src/cmd/tag.rs`, which is the shape the CLI
 * writes, so a journal from the app and a journal from the CLI sort together and neither
 * carries a sub-second part the other lacks. The value is UTC by definition, because
 * `toISOString` renders UTC whatever the machine's offset is.
 */
export function createdStamp(now: Date): string {
  return `${now.toISOString().slice(0, 19)}Z`;
}

/** `1 file` or `2 files`. */
function files(count: number): string {
  return count === 1 ? "file" : "files";
}

/** `1 name` or `2 names`. */
function names(count: number): string {
  return count === 1 ? "name" : "names";
}

/**
 * What an apply did, as one sentence.
 *
 * The counts are the apply reply's own, not the preview's, because a file that appeared
 * between the preview and the apply changes what the apply could do.
 */
export function appliedSentence(reply: RenameApplyReply): string {
  const renamed = `Renamed ${reply.renamed} ${files(reply.renamed)}`;
  return reply.blocked === 0 ? `${renamed}.` : `${renamed}, ${reply.blocked} blocked.`;
}

/**
 * How many rows the apply blocked that the preview did not, as one sentence.
 *
 * The apply re-plans against the folder as it is now, so it can block a row the preview
 * listed as ready. The count is the reply's total minus the rows the preview already
 * blocked, so the sentence names only the rows the recordist has not seen.
 */
export function moreBlockedSentence(count: number): string {
  return count === 1
    ? "1 more row was blocked at apply time."
    : `${count} more rows were blocked at apply time.`;
}

/**
 * What an undo did, as one sentence.
 *
 * A second undo restores nothing and counts every entry as already back, which is a safe
 * outcome rather than an error, so it gets its own sentence instead of a failure.
 */
export function undoneSentence(reply: RenameUndoReply): string {
  const { restored, already_restored: already } = reply;
  if (restored > 0 && already > 0) {
    return `Restored ${restored} ${names(restored)}; ${already} were already back.`;
  }
  if (restored > 0) {
    return `Restored ${restored} ${names(restored)}.`;
  }
  if (already > 0) {
    return `Nothing to restore: ${already} ${names(already)} ${
      already === 1 ? "was" : "were"
    } already back.`;
  }
  return "Nothing to restore.";
}

/** The sentence shown when a refused rename would have overwritten a file. */
export const WOULD_OVERWRITE = "A file already has that name, so nothing was overwritten.";

/** The sentence shown when a refused undo would have overwritten a file. */
export const UNDO_BLOCKED =
  "A file already has the name that would be restored, so the undo stopped partway.";

/** The sentence shown under a failed apply, because the reply carries no count. */
export const PARTIAL_FAILURE =
  "Some files may already be renamed; check the folder before you try again.";

/** Which refusal a failure is, so the panel can show its own sentence. */
export type RenameFailureKind = "would_overwrite" | "undo_blocked" | "other";

/** A refused apply or undo, as the panel shows it. */
export interface RenameFailure {
  /** The refusal, or `other` for anything else. */
  readonly kind: RenameFailureKind;
  /** The sentence to show, which names the refusal when there is one. */
  readonly sentence: string;
}

/**
 * Read a refused apply or undo.
 *
 * The shell reports every tagger error with the kind `rename`, which reaches the UI
 * unchanged, so the kind names the layer but cannot tell a refused overwrite from a full
 * disk. The tagger's own message is the only discriminator, and
 * `crates/slate-tagger/src/error.rs` pins both spellings in its tests. The undo wording is
 * matched on both halves, because an apply failure carries a path and a path can hold any
 * text. A failure that matches neither is reported as a stop partway, because
 * `rename_apply` returns no count when it fails and the renames before the failure did
 * happen.
 */
export function renameFailure(error: unknown, operation: "apply" | "undo"): RenameFailure {
  const message = error instanceof Error ? error.message : String(error);
  if (message.includes("refusing to overwrite")) {
    return {
      kind: "would_overwrite",
      sentence: `${WOULD_OVERWRITE} The rename stopped partway: ${message}`,
    };
  }
  if (message.includes("cannot restore ") && message.includes(": it already exists")) {
    return {
      kind: "undo_blocked",
      sentence: `${UNDO_BLOCKED} ${message}`,
    };
  }
  return {
    kind: "other",
    sentence:
      operation === "apply"
        ? `The rename stopped partway: ${message}`
        : `The undo failed: ${message}`,
  };
}

/**
 * The changed span of two names.
 *
 * The shared head and tail are kept out of the marked part, so a long name shows only the
 * characters that moved. The two spans never overlap: the tail search stops where the head
 * ended, so a name that is a prefix of the other marks the whole added part.
 */
export function nameDiff(from: string, to: string): NameDiff {
  if (from === to) {
    return { from, to, differs: false, prefix: from, fromChanged: "", toChanged: "", suffix: "" };
  }
  const limit = Math.min(from.length, to.length);
  let head = 0;
  while (head < limit && from[head] === to[head]) {
    head += 1;
  }
  let tail = 0;
  while (tail < limit - head && from[from.length - 1 - tail] === to[to.length - 1 - tail]) {
    tail += 1;
  }
  return {
    from,
    to,
    differs: true,
    prefix: from.slice(0, head),
    fromChanged: from.slice(head, from.length - tail),
    toChanged: to.slice(head, to.length - tail),
    suffix: tail === 0 ? "" : from.slice(from.length - tail),
  };
}

/**
 * The entries the plan blocked, in the order it reported them.
 *
 * An entry carries a skip only when it will not be applied, so this is the one predicate
 * that decides what "blocked" means for the summary, the groups and the applied result. The
 * predicate narrows the skip to a string, so a caller reads the identifier without a second
 * check.
 */
export function blockedEntries(
  entries: readonly RenamePlanEntry[],
): (RenamePlanEntry & { skip: string })[] {
  return entries.filter(
    (entry): entry is RenamePlanEntry & { skip: string } =>
      entry.skip !== null && entry.skip !== undefined,
  );
}

/**
 * Group the blocked entries by skip identifier, in the order the plan reported them.
 *
 * A group keeps every distinct reason, because one identifier can carry several: an invalid
 * name reports the character it refused, so two rows can be blocked for different reasons
 * under the same identifier.
 */
export function blockedGroups(entries: readonly RenamePlanEntry[]): BlockedGroup[] {
  const groups = new Map<string, { count: number; reasons: string[] }>();
  for (const entry of blockedEntries(entries)) {
    const skip = entry.skip;
    const reason = entry.reason ?? skip;
    const group = groups.get(skip);
    if (group === undefined) {
      groups.set(skip, { count: 1, reasons: [reason] });
      continue;
    }
    group.count += 1;
    if (!group.reasons.includes(reason)) {
      group.reasons.push(reason);
    }
  }
  return [...groups].map(([skip, group]) => ({
    skip,
    label: skipLabel(skip),
    count: group.count,
    reasons: group.reasons,
  }));
}

/**
 * Count the plan's rows and group the blocked ones.
 *
 * The counts come from the entries rather than from the reply's own totals, so the summary
 * cannot disagree with the rows the panel lists.
 */
export function summarisePlan(reply: RenamePlanReply): RenameSummary {
  const blocked = blockedEntries(reply.entries).length;
  return {
    actionable: reply.entries.length - blocked,
    blocked,
    groups: blockedGroups(reply.entries),
  };
}

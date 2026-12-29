/**
 * The rename preview, the apply and the undo.
 *
 * The panel plans through `POST /rename/plan`, which reaches the tagger's planner over IPC,
 * applies through `POST /rename/apply` and undoes through `POST /rename/undo`. Every rule
 * lives in `lib/rename.ts`, so this file only renders.
 *
 * The settings are read once through `settingsAccess`, which is the accessor the rename
 * screens consume, so the creator and source in the preview are the ones the recordist set.
 */
import { useEffect, useId, useMemo, useRef, useState } from "react";

import { IPC_ENDPOINT, ipcFetch } from "../lib/ipc.ts";
import { failureText, type ReviewRow } from "../lib/queue.ts";
import {
  PARTIAL_FAILURE,
  applyEdits,
  applyRequest,
  appliedSentence,
  baseName,
  blockedEntries,
  commonDirectory,
  createdStamp,
  moreBlockedSentence,
  nameDiff,
  parentDirectory,
  planRequest,
  renameFailure,
  renameRows,
  summarisePlan,
  undoneSentence,
  unpredictedCount,
  withEdit,
  type RenameApplier,
  type RenameEdit,
  type RenameFailure,
  type RenamePlanner,
  type RenameRow,
  type RenameUndoer,
} from "../lib/rename.ts";
import type {
  RenameApplyReply,
  RenamePlanEntry,
  RenamePlanReply,
  RenameUndoReply,
} from "../lib/schema.ts";
import { settingsAccess, type SettingsStorage } from "../lib/settings-store.ts";

/**
 * Plan a dry run over IPC.
 *
 * The shell's `rename_plan` command validates the reply against the contract schema and
 * {@link ipcFetch} re-throws a mismatch as an `EngineError` of kind `schema`, so this
 * function reads the body and reports a refused call. It does not parse the reply a second
 * time: one owner for the shape keeps the error kind the shell raised.
 */
export const planRenamesOverIpc: RenamePlanner = async (request) => {
  const response = await ipcFetch(`${IPC_ENDPOINT.baseUrl}/rename/plan`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(request),
  });
  const payload: unknown = await response.json();
  if (!response.ok) {
    const message = (payload as { message?: unknown }).message;
    throw new Error(
      typeof message === "string" ? message : `rename_plan returned ${response.status}`,
    );
  }
  return payload as RenamePlanReply;
};

/**
 * Apply a plan over IPC.
 *
 * It reads the body the same way {@link planRenamesOverIpc} does, so a refused apply reaches
 * the panel with the tagger's own message and {@link renameFailure} can name the refusal.
 */
export const applyRenamesOverIpc: RenameApplier = async (request) => {
  const response = await ipcFetch(`${IPC_ENDPOINT.baseUrl}/rename/apply`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(request),
  });
  const payload: unknown = await response.json();
  if (!response.ok) {
    const message = (payload as { message?: unknown }).message;
    throw new Error(
      typeof message === "string" ? message : `rename_apply returned ${response.status}`,
    );
  }
  return payload as RenameApplyReply;
};

/** Undo a journal over IPC. */
export const undoRenamesOverIpc: RenameUndoer = async (journal) => {
  const response = await ipcFetch(`${IPC_ENDPOINT.baseUrl}/rename/undo`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ journal }),
  });
  const payload: unknown = await response.json();
  if (!response.ok) {
    const message = (payload as { message?: unknown }).message;
    throw new Error(
      typeof message === "string" ? message : `rename_undo returned ${response.status}`,
    );
  }
  return payload as RenameUndoReply;
};

/** Where the plan call has got to. */
type PlanState =
  | { readonly state: "idle" }
  | { readonly state: "planning" }
  | { readonly state: "planned"; readonly reply: RenamePlanReply }
  | { readonly state: "failed"; readonly reason: string };

/** Where the apply has got to. */
type ApplyState =
  | { readonly state: "idle" }
  | { readonly state: "applying" }
  | {
      readonly state: "applied";
      readonly reply: RenameApplyReply;
      /**
       * The rows the preview blocked when the apply was pressed.
       *
       * They are captured here rather than read from the plan, because the plan is replaced
       * by the next keystroke and the result must keep naming the rows it was planned with.
       */
      readonly blocked: readonly RenamePlanEntry[];
    }
  | { readonly state: "failed"; readonly failure: RenameFailure };

/** Where the undo has got to. */
type UndoState =
  | { readonly state: "idle" }
  | { readonly state: "undoing" }
  | { readonly state: "undone"; readonly reply: RenameUndoReply }
  | { readonly state: "failed"; readonly failure: RenameFailure };

/** Props for {@link RenamePanel}. */
export interface RenamePanelProps {
  /** The queue, in queue order. */
  readonly rows: readonly ReviewRow[];
  /**
   * Where the settings are read. Defaults to the webview's storage.
   *
   * It is read when the panel mounts, so a later change to this prop is ignored.
   */
  readonly storage?: SettingsStorage | undefined;
  /**
   * The plan call. Defaults to {@link planRenamesOverIpc}.
   *
   * It must be stable across renders: a new function on every render would re-plan on every
   * render.
   */
  readonly plan?: RenamePlanner | undefined;
  /**
   * The apply call. Defaults to {@link applyRenamesOverIpc}.
   *
   * It is read when the button is pressed, so a later change to this prop is used.
   */
  readonly apply?: RenameApplier | undefined;
  /** The undo call. Defaults to {@link undoRenamesOverIpc}. */
  readonly undo?: RenameUndoer | undefined;
  /**
   * The clock the `created` stamp is read from. Defaults to the system clock.
   *
   * It is injected so a test can assert the stamp the journal is named with.
   */
  readonly now?: (() => Date) | undefined;
}

/** The clock a panel uses when the caller injects none. */
const systemClock = (): Date => new Date();

/** The sentence shown when the queue spans more than one folder. */
export const SPANS_FOLDERS =
  "The queue spans more than one folder, so it cannot be planned as one rename.";

/** The sentence shown when the included rows name no folder at all. */
export const NO_FOLDER = "The rows name no folder, so they cannot be planned as one rename.";

/** The sentence shown when nothing can be planned yet. */
export const NO_PREDICTIONS = "No rows have a prediction yet.";

/** The sentence shown when every row is excluded. */
export const NO_INCLUDED = "No rows are included.";

/** The sentence that says the preview touches no file. */
export const DRY_RUN = "Dry run: nothing is renamed.";

/** The label of the apply control for a count of actionable rows. */
export function applyLabel(count: number): string {
  return count === 1 ? "Apply 1 rename" : `Apply ${count} renames`;
}

/** How many rows have no prediction, as a sentence. */
export function unpredictedNotice(count: number): string | null {
  if (count === 0) {
    return null;
  }
  if (count === 1) {
    return "1 row has no prediction yet and is not listed.";
  }
  return `${count} rows have no prediction yet and are not listed.`;
}

/** One row of the preview. */
function PreviewRow({
  row,
  blocked,
  onInclude,
  onName,
}: {
  readonly row: RenameRow;
  readonly blocked: RenamePlanEntry | undefined;
  readonly onInclude: (included: boolean) => void;
  readonly onName: (name: string) => void;
}): React.ReactElement {
  const diff = nameDiff(row.fileName, row.name);
  const errorId = useId();
  const blockedId = useId();
  // Only an entry that carries a skip is a block, so an actionable row's input does not
  // describe itself with the flag paragraph.
  const isBlocked =
    blocked !== undefined && blocked.skip !== null && blocked.skip !== undefined;
  const describedBy = [row.verdict.ok ? null : errorId, isBlocked ? blockedId : null]
    .filter((id): id is string => id !== null)
    .join(" ");
  return (
    <li className={isBlocked ? "rename__row rename__row--blocked" : "rename__row"}>
      <input
        type="checkbox"
        className="rename__include"
        checked={row.included}
        aria-label={`Include ${row.fileName}`}
        onChange={(event) => onInclude(event.target.checked)}
      />
      <div className="rename__names">
        <p className="rename__old">{row.fileName}</p>
        <p className="rename__new">
          <span>{diff.prefix}</span>
          {diff.differs ? <mark className="rename__changed">{diff.toChanged}</mark> : null}
          <span>{diff.suffix}</span>
        </p>
      </div>
      <input
        type="text"
        className="field__input rename__input"
        value={row.name}
        aria-label={`New name for ${row.fileName}`}
        aria-invalid={!row.verdict.ok}
        aria-describedby={describedBy === "" ? undefined : describedBy}
        onChange={(event) => onName(event.target.value)}
      />
      {row.verdict.ok ? null : (
        <p className="field__error" id={errorId} role="alert">
          {row.verdict.reason}
        </p>
      )}
      {isBlocked ? (
        <p className="rename__blocked" id={blockedId}>
          <span className="rename__flag">Blocked</span>
          <span className="rename__reason">{blocked.reason ?? blocked.skip}</span>
        </p>
      ) : null}
    </li>
  );
}

/** The rename preview pane. */
export function RenamePanel({
  rows,
  storage,
  plan,
  apply,
  undo,
  now,
}: RenamePanelProps): React.ReactElement {
  const [settings] = useState(() => settingsAccess(storage));
  const [edits, setEdits] = useState<ReadonlyMap<string, RenameEdit>>(() => new Map());
  const [isSubfolderAllowed, setIsSubfolderAllowed] = useState(false);
  const preview = useMemo(
    () => applyEdits(renameRows(rows, settings.filename), edits),
    [rows, settings, edits],
  );
  const included = useMemo(() => preview.filter((row) => row.included), [preview]);
  const directory = useMemo(() => commonDirectory(included.map((row) => row.id)), [included]);
  const request = useMemo(
    () => (directory === null ? null : planRequest(directory, preview, isSubfolderAllowed)),
    [directory, preview, isSubfolderAllowed],
  );
  const [planState, setPlanState] = useState<PlanState>({ state: "idle" });
  const [applyState, setApplyState] = useState<ApplyState>({ state: "idle" });
  const [undoState, setUndoState] = useState<UndoState>({ state: "idle" });
  const [attempt, setAttempt] = useState(0);
  const planToken = useRef(0);
  const applyToken = useRef(0);
  const undoToken = useRef(0);
  const lastRequest = useRef<string | null>(null);
  const lastPlanner = useRef<RenamePlanner | null>(null);
  const planner = plan ?? planRenamesOverIpc;
  const applier = apply ?? applyRenamesOverIpc;
  const undoer = undo ?? undoRenamesOverIpc;
  const clock = now ?? systemClock;
  const subfolderId = useId();
  const subfolderHintId = useId();
  const summaryId = useId();

  // `attempt` is a dependency without a read in the body: it is the only way to re-run this
  // effect after a failure, because a failed body clears `lastRequest` but changes no other dep.
  useEffect(() => {
    if (request === null || request.requests.length === 0) {
      // The token moves on so a reply still in flight cannot land on an empty preview.
      planToken.current += 1;
      lastRequest.current = null;
      lastPlanner.current = null;
      setPlanState((current) => (current.state === "idle" ? current : { state: "idle" }));
      return;
    }
    const body = JSON.stringify(request);
    if (lastRequest.current === body && lastPlanner.current === planner) {
      // The same body is already planned or in flight: a re-render, a keystroke that left the
      // request unchanged, or the second mount StrictMode makes in development.
      return;
    }
    lastRequest.current = body;
    lastPlanner.current = planner;
    const token = planToken.current + 1;
    planToken.current = token;
    setPlanState({ state: "planning" });
    void Promise.resolve()
      .then(() => planner(request))
      .then(
        (reply) => {
          if (planToken.current === token) setPlanState({ state: "planned", reply });
        },
        (error: unknown) => {
          if (planToken.current === token) {
            // A failed body must be plannable again, so the guard cannot skip the retry.
            lastRequest.current = null;
            setPlanState({ state: "failed", reason: failureText(error) });
          }
        },
      );
  }, [request, planner, attempt]);

  /**
   * Apply the rows the preview planned.
   *
   * The body is rebuilt from the preview rather than from the plan reply, so the apply sends
   * exactly the rows the recordist included and the names they left in the inputs. The
   * tagger re-plans against the folder as it is now, so a file that appeared since the
   * preview blocks its row instead of being overwritten.
   */
  function handleApply(): void {
    if (request === null || applyState.state === "applying") {
      return;
    }
    const body = applyRequest(
      request.directory,
      preview,
      createdStamp(clock()),
      isSubfolderAllowed,
    );
    const blocked = planState.state === "planned" ? blockedEntries(planState.reply.entries) : [];
    const token = applyToken.current + 1;
    applyToken.current = token;
    setApplyState({ state: "applying" });
    void Promise.resolve()
      .then(() => applier(body))
      .then(
        (reply) => {
          if (applyToken.current === token) setApplyState({ state: "applied", reply, blocked });
        },
        (error: unknown) => {
          if (applyToken.current === token) {
            setApplyState({ state: "failed", failure: renameFailure(error, "apply") });
          }
        },
      );
  }

  /**
   * Drop the applied or failed result and plan the same rows again.
   *
   * `lastRequest` is cleared as well as `attempt` bumped, because the plan effect returns
   * early while the same body is already recorded. Without the clear the effect returns
   * early, so no fresh plan is issued and Apply acts on the pre-apply plan. The undo token
   * moves on so a reply still in flight cannot report a restore under the new plan.
   */
  function handleReplan(): void {
    lastRequest.current = null;
    undoToken.current += 1;
    setApplyState({ state: "idle" });
    setUndoState({ state: "idle" });
    setAttempt((current) => current + 1);
  }

  /** Undo the journal the apply returned. A second undo is safe and reports nothing to do. */
  function handleUndo(journal: string): void {
    if (undoState.state === "undoing") {
      return;
    }
    const token = undoToken.current + 1;
    undoToken.current = token;
    setUndoState({ state: "undoing" });
    void Promise.resolve()
      .then(() => undoer(journal))
      .then(
        (reply) => {
          if (undoToken.current === token) setUndoState({ state: "undone", reply });
        },
        (error: unknown) => {
          if (undoToken.current === token) {
            setUndoState({ state: "failed", failure: renameFailure(error, "undo") });
          }
        },
      );
  }

  const blocked = useMemo(() => {
    const entries = new Map<string, RenamePlanEntry>();
    if (planState.state !== "planned") {
      return entries;
    }
    for (const entry of planState.reply.entries) {
      entries.set(entry.from, entry);
    }
    return entries;
  }, [planState]);

  const summary = planState.state === "planned" ? summarisePlan(planState.reply) : null;
  const unpredicted = unpredictedNotice(unpredictedCount(rows));
  const firstIncluded = included[0];
  const folderless = firstIncluded !== undefined && parentDirectory(firstIncluded.id) === null;
  const busy =
    planState.state === "planning" ||
    applyState.state === "applying" ||
    undoState.state === "undoing";
  const busyText =
    planState.state === "planning"
      ? "Planning"
      : applyState.state === "applying"
        ? "Applying"
        : undoState.state === "undoing"
          ? "Undoing"
          : null;
  // Apply is offered only for a plan that is ready and has not been acted on. A second
  // apply would re-plan against names that no longer exist, and a retry after a failure
  // would do the same, so both go through "Try again" or "Plan again" and a fresh plan.
  const applyDisabled =
    planState.state !== "planned" ||
    summary === null ||
    summary.actionable === 0 ||
    applyState.state !== "idle";
  const journal = applyState.state === "applied" ? applyState.reply.journal : "";

  return (
    <section className="rename" aria-label="Rename preview">
      <h2 className="rename__title">Rename {preview.length} rows</h2>
      {/* `aria-live` rather than `role="status"`: the app status bar owns that role, and a
          second match would make `getByRole("status")` ambiguous. `aria-atomic` reads the
          whole sentence rather than the changed word. `aria-busy` sits on the row list and
          not on this section, because ARIA 1.2 defers an announcement while an ancestor is
          busy and this region speaks exactly when the panel is busy. */}
      <p className="rename__status" aria-live="polite" aria-atomic="true">
        {busyText ?? ""}
      </p>
      <p className="field__hint">{DRY_RUN}</p>
      {unpredicted === null ? null : <p className="field__hint">{unpredicted}</p>}
      {preview.length === 0 ? (
        <p className="field__hint">{NO_PREDICTIONS}</p>
      ) : (
        <>
          {included.length === 0 ? (
            <p className="field__hint">{NO_INCLUDED}</p>
          ) : folderless ? (
            <p className="field__error" role="alert">
              {NO_FOLDER}
            </p>
          ) : directory === null ? (
            <p className="field__error" role="alert">
              {SPANS_FOLDERS}
            </p>
          ) : (
            <>
              {summary === null ? null : (
                <div className="rename__summary">
                  <p className="rename__counts" id={summaryId}>
                    {`${summary.actionable} ready, ${summary.blocked} blocked`}
                  </p>
                  {summary.groups.length === 0 ? null : (
                    <ul className="rename__groups">
                      {summary.groups.map((group) => (
                        <li className="rename__group" key={group.skip}>
                          <span className="rename__group-label">{group.label}</span>
                          <span className="rename__group-count">{group.count}</span>
                          <span className="rename__group-reason">{group.reasons.join("; ")}</span>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              )}
              {planState.state === "failed" ? (
                <div className="rename__failure">
                  <p className="field__error" role="alert">
                    The rename plan failed: {planState.reason}
                  </p>
                  <button
                    type="button"
                    className="button"
                    onClick={() => setAttempt((current) => current + 1)}
                  >
                    Try again
                  </button>
                </div>
              ) : null}
              <div className="rename__apply">
                <div className="field">
                  <label className="field__label" htmlFor={subfolderId}>
                    Allow names that contain a folder
                  </label>
                  <input
                    id={subfolderId}
                    type="checkbox"
                    checked={isSubfolderAllowed}
                    aria-describedby={subfolderHintId}
                    onChange={(event) => setIsSubfolderAllowed(event.target.checked)}
                  />
                  <p className="field__hint" id={subfolderHintId}>
                    Off by default. A name with a folder writes into a subfolder of this one.
                  </p>
                </div>
                <button
                  type="button"
                  className="button"
                  disabled={applyDisabled}
                  aria-describedby={summary === null ? undefined : summaryId}
                  onClick={handleApply}
                >
                  {applyLabel(summary?.actionable ?? included.length)}
                </button>
              </div>
              {applyState.state === "failed" ? (
                <div className="rename__failure" role="alert">
                  <p className="field__error">{applyState.failure.sentence}</p>
                  <p className="field__hint">{PARTIAL_FAILURE}</p>
                  <button type="button" className="button" onClick={handleReplan}>
                    Try again
                  </button>
                </div>
              ) : null}
              {applyState.state === "applied" ? (
                <div className="rename__result" aria-live="polite">
                  <p className="rename__counts">{appliedSentence(applyState.reply)}</p>
                  {applyState.blocked.length === 0 ? null : (
                    <>
                      <p className="field__hint">Blocked in the preview</p>
                      <ul className="rename__result-blocked">
                        {applyState.blocked.map((entry) => (
                          <li className="rename__result-row" key={entry.from}>
                            <span className="rename__result-name">{baseName(entry.from)}</span>
                            <span className="rename__result-reason">
                              {entry.reason ?? entry.skip}
                            </span>
                          </li>
                        ))}
                      </ul>
                    </>
                  )}
                  {applyState.reply.blocked > applyState.blocked.length ? (
                    <p className="field__hint">
                      {moreBlockedSentence(applyState.reply.blocked - applyState.blocked.length)}
                    </p>
                  ) : null}
                  {journal === "" ? null : (
                    <button
                      type="button"
                      className="button"
                      disabled={undoState.state === "undoing"}
                      onClick={() => handleUndo(journal)}
                    >
                      Undo
                    </button>
                  )}
                  <button type="button" className="button" onClick={handleReplan}>
                    Plan again
                  </button>
                </div>
              ) : null}
              {undoState.state === "undone" ? (
                <p className="rename__counts" aria-live="polite">
                  {undoneSentence(undoState.reply)}
                </p>
              ) : null}
              {undoState.state === "failed" ? (
                <p className="field__error" role="alert">
                  {undoState.failure.sentence}
                </p>
              ) : null}
            </>
          )}
          <ul className="rename__rows" aria-busy={busy}>
            {preview.map((row) => (
              <PreviewRow
                key={row.id}
                row={row}
                blocked={blocked.get(row.id)}
                onInclude={(included) => {
                  setEdits((current) => withEdit(current, row.id, { included }));
                }}
                onName={(name) => {
                  setEdits((current) => withEdit(current, row.id, { name }));
                }}
              />
            ))}
          </ul>
        </>
      )}
    </section>
  );
}

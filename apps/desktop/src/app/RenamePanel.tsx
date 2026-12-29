/**
 * The rename preview: the old name, the new name and what stops each row.
 *
 * The panel is a dry run. It plans through `POST /rename/plan`, which reaches the tagger's
 * planner over IPC, and it has no apply control: apply, the journal and undo are T023. Every
 * rule lives in `lib/rename.ts`, so this file only renders.
 *
 * The settings are read once through `settingsAccess`, which is the accessor the rename
 * screens consume, so the creator and source in the preview are the ones the recordist set.
 */
import { useEffect, useId, useMemo, useRef, useState } from "react";

import { IPC_ENDPOINT, ipcFetch } from "../lib/ipc.ts";
import { failureText, type ReviewRow } from "../lib/queue.ts";
import {
  applyEdits,
  commonDirectory,
  nameDiff,
  parentDirectory,
  planRequest,
  renameRows,
  summarisePlan,
  unpredictedCount,
  withEdit,
  type RenameEdit,
  type RenamePlanner,
  type RenameRow,
} from "../lib/rename.ts";
import type { RenamePlanEntry, RenamePlanReply } from "../lib/schema.ts";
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

/** Where the plan call has got to. */
type PlanState =
  | { readonly state: "idle" }
  | { readonly state: "planning" }
  | { readonly state: "planned"; readonly reply: RenamePlanReply }
  | { readonly state: "failed"; readonly reason: string };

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
}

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
    <li className={blocked === undefined ? "rename__row" : "rename__row rename__row--blocked"}>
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
      {blocked === undefined ? null : (
        <p className="rename__blocked" id={blockedId}>
          <span className="rename__flag">Blocked</span>
          <span className="rename__reason">{blocked.reason ?? blocked.skip}</span>
        </p>
      )}
    </li>
  );
}

/** The rename preview pane. */
export function RenamePanel({ rows, storage, plan }: RenamePanelProps): React.ReactElement {
  const [settings] = useState(() => settingsAccess(storage));
  const [edits, setEdits] = useState<ReadonlyMap<string, RenameEdit>>(() => new Map());
  const preview = useMemo(
    () => applyEdits(renameRows(rows, settings.filename), edits),
    [rows, settings, edits],
  );
  const included = useMemo(() => preview.filter((row) => row.included), [preview]);
  const directory = useMemo(() => commonDirectory(included.map((row) => row.id)), [included]);
  const request = useMemo(
    () => (directory === null ? null : planRequest(directory, preview)),
    [directory, preview],
  );
  const [planState, setPlanState] = useState<PlanState>({ state: "idle" });
  const [attempt, setAttempt] = useState(0);
  const planToken = useRef(0);
  const lastRequest = useRef<string | null>(null);
  const lastPlanner = useRef<RenamePlanner | null>(null);
  const planner = plan ?? planRenamesOverIpc;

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

  return (
    <section
      className="rename"
      aria-label="Rename preview"
      aria-busy={planState.state === "planning"}
    >
      <h2 className="rename__title">Rename {preview.length} rows</h2>
      {planState.state === "planning" ? (
        <p className="rename__status" role="status">
          Planning
        </p>
      ) : null}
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
                  <p className="rename__counts">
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
            </>
          )}
          <ul className="rename__rows">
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

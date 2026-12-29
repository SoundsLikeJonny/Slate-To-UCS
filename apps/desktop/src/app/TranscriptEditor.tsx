/**
 * The transcript editor: the one place a reviewer changes what the classifier reads.
 *
 * Real slates are mis-transcribed far more often than they are mis-classified, so this is the
 * highest-value control in the app. An edit is a local draft until the user saves; a save
 * re-predicts that one row through {@link rePredictChanged}, which is the only batching path,
 * so one edit is one `/predict` request. Only the transcript text is sent: the parsed slate
 * fields stay in the inspector.
 */
import { useRef, useState } from "react";

import { useBinding } from "../lib/keyboard.ts";
import { applyPrediction, failureText, type ReviewRow } from "../lib/queue.ts";
import { predictionFor, rePredictChanged, type PredictClient } from "../lib/repredict.ts";

/** The hint under the editor, also its accessible description. */
export const TRANSCRIPT_HINT = "Ctrl/Cmd+Enter saves and re-predicts this row.";

/** The message a save shows when the app has no engine to call. */
export const NO_ENGINE = "no engine endpoint configured";

/** Props for {@link TranscriptEditor}. */
export interface TranscriptEditorProps {
  /** The selected row, whose transcript the editor starts from. */
  readonly row: ReviewRow;
  /** The engine client, or `null` when the app has no endpoint to call. */
  readonly predict: PredictClient | null;
  /**
   * Apply an update to the row with this id, reading the row as the table holds it now.
   *
   * The editor passes an updater rather than a finished row, so a reply that lands after the
   * user changed the same row — an override clicked while the save was in flight — cannot
   * write back a snapshot taken before the request.
   */
  readonly onRowChange: (id: string, update: (row: ReviewRow) => ReviewRow) => void;
}

/** The transcript editor pane. */
export function TranscriptEditor({
  row,
  predict,
  onRowChange,
}: TranscriptEditorProps): React.ReactElement {
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [isSaving, setIsSaving] = useState(false);
  const editorRef = useRef<HTMLTextAreaElement>(null);
  // Bumped by every save and by every revert, so a reply that lands after the user moved on
  // cannot overwrite the row or the draft the user is now looking at.
  const saveToken = useRef(0);

  useBinding("edit", () => {
    editorRef.current?.focus();
  });

  const value = draft ?? row.transcript ?? "";

  /**
   * Commit the draft and re-predict this row.
   *
   * An unchanged transcript costs nothing: no request, and any earlier error is cleared. A
   * failed predict keeps the draft, so the user's edit survives and Retry resends it. A reply
   * that a later save or a revert superseded is dropped, and the draft is cleared only when it
   * still holds the text that was sent.
   */
  async function handleSave(): Promise<void> {
    if (isSaving) {
      return;
    }
    const text = value;
    if (text === (row.transcript ?? "")) {
      setError(null);
      return;
    }
    if (predict === null) {
      setError(NO_ENGINE);
      return;
    }
    const token = saveToken.current + 1;
    saveToken.current = token;
    setError(null);
    setIsSaving(true);
    try {
      const edited = { ...row, transcript: text };
      const result = await rePredictChanged(predict, [edited], [row.id], () => performance.now());
      if (saveToken.current !== token) {
        return;
      }
      const prediction = predictionFor(result.predictions, row.id);
      onRowChange(row.id, (current) =>
        applyPrediction({ ...current, transcript: text }, prediction),
      );
      setDraft((current) => (current === text ? null : current));
    } catch (failure) {
      if (saveToken.current !== token) {
        return;
      }
      setError(failureText(failure));
    } finally {
      if (saveToken.current === token) {
        setIsSaving(false);
      }
    }
  }

  return (
    <div className="field">
      <label className="field__label" htmlFor="transcript-editor">
        Transcript
      </label>
      <textarea
        id="transcript-editor"
        ref={editorRef}
        className="field__input"
        rows={3}
        value={value}
        aria-describedby="transcript-hint"
        onChange={(event) => {
          setDraft(event.target.value);
        }}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            saveToken.current += 1;
            setDraft(null);
            setError(null);
            // The request is not aborted; the token discards its reply. Clearing the flag
            // here re-enables Save for retyped text instead of waiting for that reply.
            setIsSaving(false);
            event.currentTarget.blur();
            return;
          }
          if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
            event.preventDefault();
            void handleSave();
          }
        }}
      />
      <p className="field__hint" id="transcript-hint">
        {TRANSCRIPT_HINT}
      </p>
      <button
        type="button"
        className="button"
        disabled={isSaving}
        onClick={() => void handleSave()}
      >
        Save transcript
      </button>
      {error === null ? null : (
        <>
          <p className="field__error" role="alert">
            {error}
          </p>
          <button type="button" className="button" onClick={() => void handleSave()}>
            Retry
          </button>
          <button type="button" className="button" onClick={() => setError(null)}>
            Dismiss
          </button>
        </>
      )}
    </div>
  );
}

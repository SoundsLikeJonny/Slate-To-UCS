/**
 * The transcript editor: the one place a reviewer changes what the classifier reads.
 *
 * Real slates are mis-transcribed far more often than they are mis-classified, so this is the
 * highest-value control in the app. An edit is a local draft until the user saves; a save
 * re-predicts that one row through {@link rePredictChanged}, which is the only batching path,
 * so one edit is one `/predict` request. Only the transcript text is sent: the parsed slate
 * fields stay in the inspector.
 */
import { useEffect, useRef, useState } from "react";

import { resolveAction } from "../lib/keyboard.ts";
import { failureText, type ReviewRow } from "../lib/queue.ts";
import { applyPrediction, rePredictChanged, type PredictClient } from "../lib/repredict.ts";

/** The hint under the editor, also its accessible description. */
export const TRANSCRIPT_HINT = "Ctrl/Cmd+Enter saves and re-predicts this row.";

/** The message a save shows when the app has no engine to call. */
export const NO_ENGINE = "no engine endpoint configured";

/**
 * Whether a key event came from a field where typing must win over a binding.
 *
 * A select counts as a field: its arrow keys and letters belong to the list, not to the
 * inspector. A contenteditable region counts for the same reason. jsdom does not implement
 * `isContentEditable`, so the attribute is read as well as the property.
 */
export function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
    return true;
  }
  if (target.isContentEditable === true) {
    return true;
  }
  const editable = target.getAttribute("contenteditable");
  return editable === "" || editable === "true";
}

/** Props for {@link TranscriptEditor}. */
export interface TranscriptEditorProps {
  /** The selected row, whose transcript the editor starts from. */
  readonly row: ReviewRow;
  /** The engine client, or `null` when the app has no endpoint to call. */
  readonly predict: PredictClient | null;
  /** Called with the row once a save has re-predicted it. */
  readonly onRowChange: (row: ReviewRow) => void;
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

  useEffect(() => {
    function handleKeyDown(event: KeyboardEvent): void {
      const action = resolveAction({
        key: event.key,
        metaKey: event.metaKey,
        ctrlKey: event.ctrlKey,
        altKey: event.altKey,
        shiftKey: event.shiftKey,
        editable: isEditableTarget(event.target),
      });
      if (action !== "edit") {
        return;
      }
      event.preventDefault();
      editorRef.current?.focus();
    }
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, []);

  const value = draft ?? row.transcript ?? "";

  /**
   * Commit the draft and re-predict this row.
   *
   * An unchanged transcript costs nothing: no request, and any earlier error is cleared. A
   * failed predict keeps the draft, so the user's edit survives and Retry resends it.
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
    setError(null);
    setIsSaving(true);
    try {
      const edited = { ...row, transcript: text };
      const result = await rePredictChanged(predict, [edited], [row.id], () => performance.now());
      onRowChange({ ...applyPrediction(edited, result.predictions), status: "ready", error: null });
      setDraft(null);
    } catch (failure) {
      setError(failureText(failure));
    } finally {
      setIsSaving(false);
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
            setDraft(null);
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

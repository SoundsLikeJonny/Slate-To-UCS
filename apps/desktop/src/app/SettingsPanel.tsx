/**
 * The settings screen: a validated form over the stored settings.
 *
 * Each control validates on its own with `validateField`, so an invalid value shows an alert
 * beside that control and is never written. A valid value is saved immediately through the
 * injected storage and reported upward, which is how the predict path and the filename build
 * see it without reading storage themselves.
 *
 * The numeric controls are text inputs with an input mode rather than `type="number"`: a
 * number input silently discards text it cannot parse, so the user would get no alert.
 */
import { useRef, useState } from "react";

import { validateField, type Settings } from "../lib/settings.ts";
import {
  READ_FAILURE_NOTICE,
  browserStorage,
  loadSettings,
  saveSettings,
  type LoadedSettings,
  type SettingsStorage,
} from "../lib/settings-store.ts";

/** The controls whose draft is a string. */
type DraftKey =
  | "defaultCreator"
  | "defaultSource"
  | "confidenceThreshold"
  | "categoryThreshold"
  | "sttModel"
  | "model"
  | "portOverride"
  | "outputDestination"
  | "filenameTemplate";

/** The raw text each text control shows. */
type Drafts = Record<DraftKey, string>;

/** Where an error can appear: beside a control, or once for a failed save. */
type ErrorKey = DraftKey | "save";

/** The errors currently shown. */
type Errors = Partial<Record<ErrorKey, string>>;

/** One text control. */
interface TextField {
  /** The settings key the control edits. */
  readonly key: DraftKey;
  /** The visible label, which is also the accessible name. */
  readonly label: string;
  /** One sentence under the control. */
  readonly hint: string;
  /** The keyboard a touch device shows. */
  readonly inputMode?: "decimal" | "numeric" | "text" | undefined;
}

/** The text controls, in display order. */
const TEXT_FIELDS: readonly TextField[] = [
  {
    key: "defaultCreator",
    label: "Creator ID",
    hint: "Written into the filename. Leave it empty for NONE.",
  },
  {
    key: "defaultSource",
    label: "Source ID",
    hint: "Written into the filename. Leave it empty for NONE.",
  },
  {
    key: "confidenceThreshold",
    label: "Confidence threshold",
    hint: "From 0 to 1. Below this a row is shown as needing review.",
    inputMode: "decimal",
  },
  {
    key: "categoryThreshold",
    label: "Category threshold",
    hint: "From 0 to 1. Below this the engine falls back to the category.",
    inputMode: "decimal",
  },
  {
    key: "sttModel",
    label: "Whisper model",
    hint: "The speech-to-text model, for example base.en.",
  },
  {
    key: "model",
    label: "Classifier model",
    hint: "The classifier the engine loads.",
  },
  {
    key: "portOverride",
    label: "Port override",
    hint: "From 1 to 65535, or empty to let the engine choose a port.",
    inputMode: "numeric",
  },
  {
    key: "outputDestination",
    label: "Output destination",
    hint: "Empty renames in place.",
  },
  {
    key: "filenameTemplate",
    label: "Filename template",
    hint: "Tokens: {catId} {fxName} {creator} {source}.",
  },
];

/** Props for {@link SettingsPanel}. */
export interface SettingsPanelProps {
  /**
   * Where settings are read and written. Defaults to the webview's storage. It is read when
   * the panel mounts and again after each save, so a later change to this prop is ignored.
   */
  readonly storage?: SettingsStorage | undefined;
  /**
   * Called with the settings after each successful save, and with the read result that save
   * produced, so the caller does not read the store a second time.
   */
  readonly onSettingsChange?:
    | ((settings: Settings, loaded: LoadedSettings) => void)
    | undefined;
}

/** The draft text for every text control. */
function draftsFrom(settings: Settings): Drafts {
  return {
    defaultCreator: settings.defaultCreator,
    defaultSource: settings.defaultSource,
    confidenceThreshold: String(settings.confidenceThreshold),
    categoryThreshold: String(settings.categoryThreshold),
    sttModel: settings.sttModel,
    model: settings.model,
    portOverride: settings.portOverride === null ? "" : String(settings.portOverride),
    outputDestination: settings.outputDestination ?? "",
    filenameTemplate: settings.filenameTemplate,
  };
}

/**
 * The value to validate for a draft.
 *
 * An empty numeric field is `NaN` rather than zero, so it is rejected instead of silently
 * becoming a threshold of zero. An empty port or destination is `null`, which both fields
 * accept as "not set".
 */
function candidateFor(key: DraftKey, raw: string): unknown {
  switch (key) {
    case "confidenceThreshold":
    case "categoryThreshold":
      return raw.trim().length === 0 ? Number.NaN : Number(raw);
    case "portOverride":
      return raw.trim().length === 0 ? null : Number(raw);
    case "outputDestination":
      return raw.trim().length === 0 ? null : raw;
    default:
      return raw;
  }
}

/** A copy of `settings` with one field replaced. */
function withField<K extends keyof Settings>(
  settings: Settings,
  key: K,
  value: Settings[K],
): Settings {
  return { ...settings, [key]: value };
}

/** A copy of `errors` without `key`. */
function without(errors: Errors, key: ErrorKey): Errors {
  const next = { ...errors };
  delete next[key];
  return next;
}

/** The panel itself. */
export function SettingsPanel({
  storage,
  onSettingsChange,
}: SettingsPanelProps): React.ReactElement {
  const [store] = useState<SettingsStorage>(() => storage ?? browserStorage());
  // The read result is state, not a constant: a value the user fixes here must clear the
  // alert in this panel in the same session, and `commit` re-reads the same store the shell
  // reads so the two surfaces cannot disagree.
  const [loaded, setLoaded] = useState<LoadedSettings>(() => loadSettings(store));
  const [settings, setSettings] = useState<Settings>(loaded.settings);
  const [drafts, setDrafts] = useState<Drafts>(() => draftsFrom(loaded.settings));
  const [errors, setErrors] = useState<Errors>({});
  const settingsRef = useRef<Settings>(loaded.settings);

  /** Save `next`, show a failed write, and report the value upward. */
  function commit(next: Settings): void {
    settingsRef.current = next;
    setSettings(next);
    const saved = saveSettings(store, next);
    setErrors((current) =>
      saved.ok ? without(current, "save") : { ...current, save: saved.problem },
    );
    // One read per save, shared with the caller: a second read here and a third in the shell
    // would cost two extra round-trips per keystroke and could disagree with each other.
    const reread = loadSettings(store);
    setLoaded(reread);
    onSettingsChange?.(next, reread);
  }

  /** Validate one text control, saving it only when it is valid. */
  function handleText(key: DraftKey, raw: string): void {
    setDrafts((current) => ({ ...current, [key]: raw }));
    const { value, problem } = validateField(key, candidateFor(key, raw));
    if (problem !== null) {
      setErrors((current) => ({ ...current, [key]: problem }));
      return;
    }
    setErrors((current) => without(current, key));
    commit(withField(settingsRef.current, key, value));
  }

  return (
    <section aria-label="Settings" className="settings" style={{ padding: "var(--space-4)" }}>
      <h2 className="settings__title">Settings</h2>
      {loaded.readFailed ? (
        <div className="field__error" role="alert">
          <p>{READ_FAILURE_NOTICE}</p>
        </div>
      ) : loaded.problems.length > 0 ? (
        <div className="field__error" role="alert">
          <p>Some stored settings could not be used, so their defaults are shown:</p>
          <ul>
            {loaded.problems.map((problem) => (
              <li key={problem}>{problem}</li>
            ))}
          </ul>
        </div>
      ) : null}
      <div className="settings__grid">
        {TEXT_FIELDS.map((field) => {
          const problem = errors[field.key];
          const inputId = `settings-${field.key}`;
          const hintId = `${inputId}-hint`;
          const errorId = `${inputId}-error`;
          return (
            <div className="field" key={field.key}>
              <label className="field__label" htmlFor={inputId}>
                {field.label}
              </label>
              <input
                className="field__input"
                id={inputId}
                type="text"
                inputMode={field.inputMode}
                value={drafts[field.key]}
                aria-invalid={problem !== undefined}
                aria-describedby={problem === undefined ? hintId : `${hintId} ${errorId}`}
                onChange={(event) => handleText(field.key, event.target.value)}
              />
              <p className="field__hint" id={hintId}>
                {field.hint}
              </p>
              {problem !== undefined && (
                <p className="field__error" id={errorId} role="alert">
                  {problem}
                </p>
              )}
            </div>
          );
        })}
        <div className="field">
          <label className="field__label" htmlFor="settings-telemetryEnabled">
            Telemetry
          </label>
          <input
            id="settings-telemetryEnabled"
            type="checkbox"
            checked={settings.telemetryEnabled}
            aria-describedby="settings-telemetryEnabled-hint"
            onChange={(event) => {
              commit({ ...settingsRef.current, telemetryEnabled: event.target.checked });
            }}
          />
          <p className="field__hint" id="settings-telemetryEnabled-hint">
            Off by default. DO_NOT_TRACK=1 or SLATE_TELEMETRY=0 turns it off whatever this
            switch says. Counts and timings only, never a transcript or a path.
          </p>
        </div>
      </div>
      {errors.save !== undefined && (
        <p className="field__error" role="alert">
          {errors.save}
        </p>
      )}
    </section>
  );
}

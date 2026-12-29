/**
 * The shell: header, split body and status bar.
 *
 * The shell touches the engine in four places, all through the typed client: the status bar
 * probes health, the inspector's taxonomy loads once health reports a warm engine, the
 * queue's scan control picks a folder, scans it and probes every file it found, and the
 * queue's transcribe control runs the transcription driver over the rows. The rename preview
 * plans through the shell's `rename_plan` route, which that panel calls itself. A contract
 * mismatch shows up as a red status with the reason rather than as a blank window.
 */
import { useEffect, useRef, useState } from "react";

import { ErrorBoundary } from "./app/ErrorBoundary.tsx";
import { AboutPanel } from "./app/About.tsx";
import { ExportPanel } from "./app/ExportPanel.tsx";
import { Inspector } from "./app/Inspector.tsx";
import { NO_ENGINE } from "./app/TranscriptEditor.tsx";
import { RenamePanel } from "./app/RenamePanel.tsx";
import {
  IDLE_SCAN,
  IDLE_TRANSCRIPTION,
  QueuePanel,
  type ScanState,
  type TranscriptionState,
} from "./app/Queue.tsx";
import { SplitPane } from "./app/layout.tsx";
import { ROUTES, routeHref, routeLabel, useRoute } from "./app/router.tsx";
import { SettingsPanel } from "./app/SettingsPanel.tsx";
import { EngineClient, EngineError } from "./lib/engine.ts";
import {
  applyOverride,
  clearOverride,
  parseQueue,
  predictQueue,
  rowsFromScan,
  transcribeQueue,
  transcriptionProgress,
  withProbeDuration,
  type QueueFilter,
  type ReviewRow,
} from "./lib/queue.ts";
import type { Health, TaxonomyEntry } from "./lib/schema.ts";
import type { Settings } from "./lib/settings.ts";
import {
  READ_FAILURE_NOTICE,
  browserStorage,
  loadSettings,
  predictOptions,
  type LoadedSettings,
  type SettingsStorage,
} from "./lib/settings-store.ts";

/** What the status bar knows about the engine. */
export type EngineStatus =
  | { readonly state: "checking" }
  | { readonly state: "healthy"; readonly health: Health }
  | {
      readonly state: "schema_refused";
      readonly engineVersion: number;
      readonly clientVersion: number;
    }
  | { readonly state: "unavailable"; readonly reason: string };

/** The two wordings a schema refusal arrives with: the HTTP client's and the shell's. */
const SCHEMA_REFUSAL =
  /^(?:engine|ttucs serve) speaks schema_version (\d+), this client supports (\d+)$/;

/**
 * The versions a schema refusal names, or `null` when the failure is something else.
 *
 * The HTTP client reports a refusal as `schema` with "engine speaks ...", and the shell
 * reports the same refusal as `schema_mismatch` with "ttucs serve speaks ..."
 * (`crates/slate-engine/src/error.rs`). Both wordings name the two versions, so a shape
 * mismatch, which carries no versions, is still read as something else.
 *
 * The parameter is an {@link EngineError} because `EngineClient.#request` wraps every cause
 * into one, so a caller holds that type before it can reach here.
 */
function schemaRefusal(
  error: EngineError,
): { engineVersion: number; clientVersion: number } | null {
  if (error.kind !== "schema" && error.kind !== "schema_mismatch") return null;
  const match = SCHEMA_REFUSAL.exec(error.message);
  if (match === null) return null;
  const engineVersion = Number(match[1]);
  const clientVersion = Number(match[2]);
  // A version of 400 digits parses to Infinity, which is no version the status bar can name.
  if (!Number.isInteger(engineVersion) || !Number.isInteger(clientVersion)) return null;
  return { engineVersion, clientVersion };
}

/** Ask the engine for its health once, and describe the outcome. */
export async function probeEngine(client: EngineClient): Promise<EngineStatus> {
  try {
    const health = await client.health();
    return { state: "healthy", health };
  } catch (error) {
    if (!(error instanceof EngineError)) {
      return { state: "unavailable", reason: String(error) };
    }
    const refusal = schemaRefusal(error);
    if (refusal !== null) return { state: "schema_refused", ...refusal };
    return { state: "unavailable", reason: engineFailureText(error) };
  }
}

/** The text a failed engine call shows: its kind and message, or the raw failure. */
export function engineFailureText(error: unknown): string {
  return error instanceof EngineError ? `${error.kind}: ${error.message}` : String(error);
}

/** How many entries one taxonomy load asks for; the contract caps `/taxonomy/search` at 100. */
export const TAXONOMY_LIMIT = 100;

/** One taxonomy load: the entries, and whether the contract's cap cut the list short. */
export interface TaxonomyLoad {
  /** The entries the engine returned, in taxonomy order. */
  readonly entries: readonly TaxonomyEntry[];
  /** Whether the reply filled the cap, so CatIDs beyond it are unknown to this client. */
  readonly truncated: boolean;
}

/**
 * Ask the engine for the taxonomy the inspector searches.
 *
 * The client's only list route is `/taxonomy/search`, so an empty query asks for the list in
 * taxonomy order, capped at the contract's maximum. The taxonomy holds 753 CatIDs, so a reply
 * that fills the cap is reported as truncated and the inspector must not treat the missing
 * ones as invalid. A failed load returns no entries: the inspector searches nothing and the
 * status bar already reports the engine's state.
 */
export async function loadTaxonomy(client: EngineClient): Promise<TaxonomyLoad> {
  try {
    const entries = await client.searchTaxonomy("", TAXONOMY_LIMIT);
    return { entries, truncated: entries.length === TAXONOMY_LIMIT };
  } catch {
    return { entries: [], truncated: false };
  }
}

/** The dot class for a status. */
export function statusTone(status: EngineStatus): "ok" | "warn" | "danger" {
  if (status.state === "healthy") return status.health.warm ? "ok" : "warn";
  if (status.state === "checking") return "warn";
  return "danger";
}

/** The one-line summary the status bar shows. */
export function statusText(status: EngineStatus): string {
  switch (status.state) {
    case "checking":
      return "Checking the engine…";
    case "healthy":
      return `ttucs ${status.health.ttucs_version} · UCS ${status.health.ucs_version} · ${
        status.health.warm ? "warm" : "loading"
      }${status.health.offline ? " · offline" : ""}`;
    case "schema_refused":
      return (
        `Engine speaks schema_version ${status.engineVersion}, ` +
        `this client supports ${status.clientVersion} — ` +
        "update Slate-To-UCS or point it at a matching ttucs."
      );
    case "unavailable":
      return `Engine unavailable — ${status.reason}`;
  }
}

/** Props for {@link StatusBar}. */
export interface StatusBarProps {
  /** The current status. */
  readonly status: EngineStatus;
  /** A one-line notice about the stored settings, or `null` when there is none. */
  readonly notice?: string | null | undefined;
}

/** The bottom bar. */
export function StatusBar({ status, notice }: StatusBarProps): React.ReactElement {
  return (
    <footer className="status" role="status" aria-live="polite">
      <span className={`status__dot status__dot--${statusTone(status)}`} aria-hidden="true" />
      <span className="status__text">{statusText(status)}</span>
      {notice !== undefined && notice !== null && (
        <span className="status__notice">{notice}</span>
      )}
    </footer>
  );
}

/**
 * The status-bar notice for stored settings that could not be used.
 *
 * The settings panel shows the same problems in full; this line makes a corrupt store
 * visible before the user opens that screen. A storage that refused the read is named as
 * such, because "1 of the stored values could not be used" would blame a value that was
 * never read.
 */
export function settingsNotice(
  problems: readonly string[],
  readFailed = false,
): string | null {
  if (readFailed) return READ_FAILURE_NOTICE;
  if (problems.length === 0) return null;
  return `Settings: ${problems.length} of the stored values could not be used`;
}

/** Props for {@link App}. */
export interface AppProps {
  /** The engine client; omitted in tests that do not want a probe. */
  readonly client?: EngineClient;
  /** The taxonomy the inspector starts with; a load from the engine replaces it. */
  readonly taxonomy?: readonly TaxonomyEntry[];
  /** Where settings are read. Defaults to the webview's storage. */
  readonly settingsStorage?: SettingsStorage | undefined;
}

/** Build a queue row for a dropped file. */
export function droppedRow(name: string): ReviewRow {
  return {
    id: name,
    fileName: name,
    transcript: null,
    slate: null,
    prediction: null,
    override: null,
    status: "pending",
    error: null,
    durationSeconds: null,
  };
}

/** The application shell. */
export function App({
  client,
  taxonomy: initialTaxonomy = [],
  settingsStorage,
}: AppProps): React.ReactElement {
  const route = useRoute();
  const [status, setStatus] = useState<EngineStatus>({ state: "checking" });
  const [taxonomy, setTaxonomy] = useState<readonly TaxonomyEntry[]>(initialTaxonomy);
  const [isTaxonomyComplete, setIsTaxonomyComplete] = useState(false);
  const [taxonomyAttempt, setTaxonomyAttempt] = useState(0);
  const [rows, setRows] = useState<readonly ReviewRow[]>([]);
  const [filter, setFilter] = useState<QueueFilter>("all");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [scan, setScan] = useState<ScanState>(IDLE_SCAN);
  const [transcription, setTranscription] = useState<TranscriptionState>(IDLE_TRANSCRIPTION);
  const [isPredicting, setIsPredicting] = useState(false);
  // One store for the whole shell: the panel writes to it and the notice re-reads it, so a
  // webview that refuses `localStorage` cannot have the two disagree.
  const [store] = useState<SettingsStorage>(() => settingsStorage ?? browserStorage());
  const [loadedSettings] = useState(() => loadSettings(store));
  // The predict path reads the settings through this ref, so a run that started before the
  // user changed a setting still predicts with the value the user sees now.
  const settingsRef = useRef<Settings>(loadedSettings.settings);
  // The stored problems are state, not a constant: a value the user fixes in Settings must
  // clear the status-bar notice in the same session. One state holds the whole read result,
  // so the problems and the read-failure flag cannot disagree.
  const [settingsState, setSettingsState] = useState<LoadedSettings>(loadedSettings);
  const cancelRef = useRef(false);
  // The table's latest rows, kept beside the state: a run's working copy goes stale the
  // moment another run writes to the table, so every merge reads the mirror instead.
  const rowsRef = useRef<readonly ReviewRow[]>([]);

  useEffect(() => {
    if (client === undefined) {
      setStatus({ state: "unavailable", reason: NO_ENGINE });
      return;
    }
    let cancelled = false;
    void probeEngine(client).then((next) => {
      if (!cancelled) setStatus(next);
    });
    return () => {
      cancelled = true;
    };
  }, [client]);

  useEffect(() => {
    if (client === undefined || status.state !== "healthy") return;
    let cancelled = false;
    void loadTaxonomy(client).then((load) => {
      if (cancelled) return;
      if (load.entries.length > 0) {
        setTaxonomy(load.entries);
        setIsTaxonomyComplete(!load.truncated);
        return;
      }
      // A cold sidecar can answer not_ready for a moment after /health turns warm, so one
      // more attempt runs before the inspector settles on an empty taxonomy for the session.
      if (taxonomyAttempt === 0) setTaxonomyAttempt(1);
    });
    return () => {
      cancelled = true;
    };
  }, [client, status.state, taxonomyAttempt]);

  const selected = rows.find((row) => row.id === selectedId) ?? null;

  /**
   * Set the table and its mirror together, so a reader of the mirror never lags the table.
   *
   * Every write to `rows` goes through here; a write that bypassed the mirror would leave a
   * merge reading the row the table held before the write.
   */
  function writeRows(next: readonly ReviewRow[]): void {
    rowsRef.current = next;
    setRows(next);
  }

  /**
   * Apply an update to one row, reading the row as the table holds it now.
   *
   * A reply that lands after the user changed the same row — an override clicked while a
   * transcript save was in flight — must not write back a snapshot taken before the request,
   * so the update reads `rowsRef.current` and not a row captured by the caller.
   */
  function updateRow(id: string, update: (row: ReviewRow) => ReviewRow): void {
    writeRows(rowsRef.current.map((row) => (row.id === id ? update(row) : row)));
  }

  /** Replace one row, leaving the rest of the queue untouched. */
  function replaceRow(next: ReviewRow): void {
    updateRow(next.id, () => next);
  }

  /**
   * Pick a folder, scan it, and probe every file the scan found.
   *
   * A cancelled picker is not a failure: it leaves the queue and the scan state alone. A
   * probe that fails leaves its row without a duration rather than failing the scan, because
   * a header the decoder cannot read is one row's problem, not the folder's.
   */
  async function handleScan(): Promise<void> {
    const engine = client;
    if (engine === undefined) return;
    setScan((current) => ({ ...current, isScanning: true, error: null }));
    try {
      const root = await engine.pickFolder();
      if (root === null) return;
      const reply = await engine.scanFolder(root, { recursive: scan.isRecursive });
      const probed = await Promise.all(
        rowsFromScan(reply).map(async (row) => {
          try {
            return withProbeDuration(row, await engine.probeFile(row.id));
          } catch {
            return row;
          }
        }),
      );
      writeRows(probed);
      setScan((current) => ({
        ...current,
        skipped: reply.skipped.length,
        unreadable: reply.unreadable.length,
        isEmpty: reply.files.length === 0,
      }));
    } catch (error) {
      setScan((current) => ({ ...current, error: engineFailureText(error), isEmpty: false }));
    } finally {
      setScan((current) => ({ ...current, isScanning: false }));
    }
  }

  /**
   * Run the transcription driver over `queue`, mirroring each row into the table as it moves.
   *
   * The driver owns the order, the cancel flag and the failure text. This only keeps the table
   * and the progress line in step, and reads the final progress from the rows it emitted, so a
   * cancelled row cannot stay `transcribing` and a file dropped mid-run is not overwritten.
   * The parse and predict phases run over whatever the driver left behind.
   */
  async function runTranscription(queue: readonly ReviewRow[]): Promise<void> {
    const engine = client;
    if (engine === undefined) return;
    cancelRef.current = false;
    let current = queue;
    setTranscription({ isRunning: true, ...transcriptionProgress(queue) });
    await transcribeQueue(queue, {
      transcribe: (path) => engine.transcribe(path),
      cancelTranscribe: (path) => engine.cancelTranscribe(path),
      isCancelled: () => cancelRef.current,
      onRow: (row) => {
        current = current.map((candidate) => (candidate.id === row.id ? row : candidate));
        replaceRow(row);
        setTranscription({ isRunning: true, ...transcriptionProgress(current) });
      },
    });
    setTranscription({ isRunning: false, ...transcriptionProgress(current) });
    await parseQueue(current, {
      parse: (texts) => engine.parse(texts),
      onRow: (row) => {
        current = mirrorRow(current, row);
      },
    });
    await runPrediction(current);
  }

  /**
   * Fold one emitted row into a run's working copy and into the table.
   *
   * A parse reply can land after a manual Predict has already answered the same row in the
   * table, so the row the merge keeps the answer of is read from `rowsRef` — the table's
   * latest state — and not from the run's own working copy, which no longer knows what the
   * user sees. A row that arrives without an answer keeps the one the table already holds.
   */
  function mirrorRow(rows: readonly ReviewRow[], row: ReviewRow): readonly ReviewRow[] {
    const held = rowsRef.current.find((candidate) => candidate.id === row.id);
    const merged =
      held !== undefined && held.prediction !== null && row.prediction === null
        ? { ...row, prediction: held.prediction, status: held.status }
        : row;
    replaceRow(merged);
    return rows.map((candidate) => (candidate.id === row.id ? merged : candidate));
  }

  /** Run the predict driver over `queue`, mirroring each row into the table. */
  async function runPrediction(queue: readonly ReviewRow[]): Promise<void> {
    const engine = client;
    if (engine === undefined) return;
    let current = queue;
    setIsPredicting(true);
    await predictQueue(queue, {
      predict: (texts) => engine.predict(texts, predictOptions(settingsRef.current)),
      onRow: (row) => {
        current = mirrorRow(current, row);
      },
    });
    setIsPredicting(false);
  }

  /** Re-run the failed rows only: they go back to `pending`, and the driver skips the rest. */
  function handleRetryFailed(): void {
    const reset = rows.map((row): ReviewRow =>
      row.status === "failed" ? { ...row, status: "pending", error: null } : row,
    );
    writeRows(reset);
    void runTranscription(reset);
  }

  return (
    <ErrorBoundary>
      <div className="app">
        <header className="app__header">
          <h1 className="app__title">Slate-To-UCS</h1>
          <nav className="app__nav" aria-label="Screens">
            {ROUTES.map((candidate) => (
              <a
                key={candidate}
                href={routeHref(candidate)}
                aria-current={candidate === route ? "page" : undefined}
              >
                {routeLabel(candidate)}
              </a>
            ))}
          </nav>
        </header>
        <div className="app__body">
          {route === "workspace" ? (
            <SplitPane
              main={
                <>
                  <QueuePanel
                    rows={rows}
                    filter={filter}
                    selectedId={selectedId}
                    onFilterChange={setFilter}
                    onSelect={setSelectedId}
                    scan={scan}
                    onScan={() => void handleScan()}
                    onRecursiveChange={(recursive) => {
                      setScan((current) => ({ ...current, isRecursive: recursive }));
                    }}
                    transcription={transcription}
                    onTranscribe={() => void runTranscription(rows)}
                    onCancelTranscribe={() => {
                      cancelRef.current = true;
                    }}
                    onRetryFailed={handleRetryFailed}
                    isPredicting={isPredicting}
                    onPredict={() => void runPrediction(rows)}
                    onDropFiles={(names) => {
                      writeRows([...rowsRef.current, ...names.map(droppedRow)]);
                    }}
                  />
                  <ExportPanel rows={rows} onExport={() => undefined} />
                  <RenamePanel rows={rows} storage={store} />
                </>
              }
              side={
                <Inspector
                  row={selected}
                  taxonomy={taxonomy}
                  isTaxonomyComplete={isTaxonomyComplete}
                  predict={client ?? null}
                  onRowChange={updateRow}
                  onOverride={(entry) => {
                    if (selected !== null) {
                      updateRow(selected.id, (row) => applyOverride(row, entry));
                    }
                  }}
                  onClearOverride={() => {
                    if (selected !== null) updateRow(selected.id, clearOverride);
                  }}
                  onFilenameChange={() => undefined}
                />
              }
            />
          ) : route === "about" ? (
            <AboutPanel
              health={status.state === "healthy" ? status.health : undefined}
              reason={status.state === "unavailable" ? status.reason : undefined}
            />
          ) : (
            <SettingsPanel
              storage={store}
              onSettingsChange={(next, reread) => {
                settingsRef.current = next;
                setSettingsState(reread);
              }}
            />
          )}
        </div>
        <StatusBar
          status={status}
          notice={settingsNotice(settingsState.problems, settingsState.readFailed)}
        />
      </div>
    </ErrorBoundary>
  );
}

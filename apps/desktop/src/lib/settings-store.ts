/**
 * Where settings live between sessions, and the views later screens read them through.
 *
 * The storage is injected rather than reached for, so a test drives every branch with a fake
 * and no test touches a real `localStorage`. A storage that refuses a read or a write is
 * reported as a problem, never thrown: a webview with storage disabled must still start.
 */
import type { FilenameDefaults } from "./filename.ts";
import {
  DEFAULT_SETTINGS,
  parseSettings,
  serialiseSettings,
  type Settings,
  type SettingsResult,
} from "./settings.ts";

/** The key settings are stored under. The version suffix lets a future shape start clean. */
export const SETTINGS_STORAGE_KEY = "slate.settings.v1";

/** The problem recorded when the storage refuses a read. */
export const READ_FAILURE_PROBLEM = "settings could not be read from storage";

/**
 * The sentence shown when the storage refused the read.
 *
 * It is one constant because the status bar and the settings panel both show it, and two
 * copies of the same sentence drift apart.
 */
export const READ_FAILURE_NOTICE = "Settings could not be read from storage";

/** The two calls this module needs from a storage. */
export interface SettingsStorage {
  /** The stored text for `key`, or `null` when nothing is stored. */
  getItem(key: string): string | null;
  /** Store `value` under `key`. */
  setItem(key: string, value: string): void;
}

/** The outcome of a write. */
export type SaveResult =
  | { readonly ok: true }
  | { readonly ok: false; readonly problem: string };

/**
 * A storage held in memory for this session.
 *
 * It backs {@link browserStorage} when the webview refuses storage, and it lets a test run
 * without a DOM.
 */
export function memoryStorage(initial: Readonly<Record<string, string>> = {}): SettingsStorage {
  const entries = new Map<string, string>(Object.entries(initial));
  return {
    getItem: (key) => entries.get(key) ?? null,
    setItem: (key, value) => {
      entries.set(key, value);
    },
  };
}

/**
 * The store used when the webview refuses `localStorage`.
 *
 * It is one module-level store, not one per call: the app shell, the settings panel and the
 * rename screens each call {@link browserStorage}, and a fresh store per call would let them
 * read different values in the same session.
 */
const fallback = memoryStorage();

/**
 * The webview's `localStorage`, or the shared in-memory storage when it is unavailable.
 *
 * Reading `globalThis.localStorage` itself throws in a webview with storage disabled, so the
 * access is guarded. Settings then last for the session instead of stopping the app.
 */
export function browserStorage(): SettingsStorage {
  try {
    const storage = globalThis.localStorage;
    if (storage !== undefined && storage !== null) {
      return storage;
    }
  } catch {
    // The webview refused storage; the shared fallback below is the whole answer.
  }
  return fallback;
}

/**
 * The result of reading settings from storage.
 *
 * `readFailed` separates a storage that refused the read from a value that was rejected:
 * the first is a fault in the store, the second is a fault in what the store held, and the
 * two need different wording.
 */
export interface LoadedSettings extends SettingsResult {
  /** Whether the storage refused the read, so `problems` describes the store. */
  readonly readFailed: boolean;
}

/**
 * Read the stored settings.
 *
 * A storage that refuses the read is reported as a problem and the defaults are used, so a
 * caller always gets a complete, valid settings object.
 */
export function loadSettings(storage: SettingsStorage = browserStorage()): LoadedSettings {
  let text: string | null;
  try {
    text = storage.getItem(SETTINGS_STORAGE_KEY);
  } catch {
    return {
      settings: DEFAULT_SETTINGS,
      problems: [READ_FAILURE_PROBLEM],
      readFailed: true,
    };
  }
  return { ...parseSettings(text), readFailed: false };
}

/** Write the settings, reporting a storage that refuses the write. */
export function saveSettings(storage: SettingsStorage, settings: Settings): SaveResult {
  try {
    storage.setItem(SETTINGS_STORAGE_KEY, serialiseSettings(settings));
  } catch {
    return { ok: false, problem: "settings could not be saved to storage" };
  }
  return { ok: true };
}

/** The creator and source IDs a predict request carries. */
export interface PredictOptions {
  /** The creator ID, omitted when the user has not set one. */
  readonly creatorId?: string;
  /** The source ID, omitted when the user has not set one. */
  readonly sourceId?: string;
}

/**
 * The `/predict` options the settings supply.
 *
 * The contract's request body carries `creator_id` and `source_id` and nothing else from the
 * settings, so an empty ID is omitted rather than sent as an empty string.
 */
export function predictOptions(settings: Settings): PredictOptions {
  const options: { creatorId?: string; sourceId?: string } = {};
  const creator = settings.defaultCreator.trim();
  const source = settings.defaultSource.trim();
  if (creator.length > 0) options.creatorId = creator;
  if (source.length > 0) options.sourceId = source;
  return options;
}

/** The defaults {@link filenameFromSettings} builds a name from. */
export function filenameDefaults(settings: Settings): FilenameDefaults {
  return {
    creator: settings.defaultCreator,
    source: settings.defaultSource,
    template: settings.filenameTemplate,
  };
}

/** Everything a later screen needs from the settings, read in one call. */
export interface SettingsAccess {
  /** The settings to run with. */
  readonly settings: Settings;
  /** One sentence per rejected stored value. */
  readonly problems: readonly string[];
  /** Whether the storage refused the read, so `problems` describes the store. */
  readonly readFailed: boolean;
  /** The options a predict request carries. */
  readonly predict: PredictOptions;
  /** The defaults a filename is built from. */
  readonly filename: FilenameDefaults;
}

/**
 * Read the settings once and derive both views.
 *
 * The rename screens (T022, T023) and the predict path consume this rather than reading
 * storage themselves, so one read cannot disagree with another.
 */
export function settingsAccess(storage: SettingsStorage = browserStorage()): SettingsAccess {
  const { settings, problems, readFailed } = loadSettings(storage);
  return {
    settings,
    problems,
    readFailed,
    predict: predictOptions(settings),
    filename: filenameDefaults(settings),
  };
}

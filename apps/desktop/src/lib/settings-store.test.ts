import { describe, expect, it } from "vitest";

import { DEFAULT_FILENAME_TEMPLATE } from "./filename.ts";
import { DEFAULT_SETTINGS, type Settings } from "./settings.ts";
import {
  READ_FAILURE_NOTICE,
  READ_FAILURE_PROBLEM,
  SETTINGS_STORAGE_KEY,
  browserStorage,
  filenameDefaults,
  loadSettings,
  memoryStorage,
  predictOptions,
  saveSettings,
  settingsAccess,
  type SettingsStorage,
} from "./settings-store.ts";

/** A storage that records what it was asked to do, and can be told to fail. */
class FakeStorage implements SettingsStorage {
  readonly entries = new Map<string, string>();
  failRead = false;
  failWrite = false;

  constructor(initial: Readonly<Record<string, string>> = {}) {
    for (const [key, value] of Object.entries(initial)) {
      this.entries.set(key, value);
    }
  }

  getItem(key: string): string | null {
    if (this.failRead) throw new Error("read denied");
    return this.entries.get(key) ?? null;
  }

  setItem(key: string, value: string): void {
    if (this.failWrite) throw new Error("write denied");
    this.entries.set(key, value);
  }
}

/** The stored settings object, parsed back for an assertion. */
function stored(storage: FakeStorage): Record<string, unknown> {
  const text = storage.entries.get(SETTINGS_STORAGE_KEY);
  if (text === undefined) throw new Error("nothing was stored");
  return JSON.parse(text) as Record<string, unknown>;
}

describe("SETTINGS_STORAGE_KEY", () => {
  it("is namespaced and versioned", () => {
    expect(SETTINGS_STORAGE_KEY).toBe("slate.settings.v1");
  });
});

describe("memoryStorage", () => {
  it("returns null for an absent key", () => {
    expect(memoryStorage().getItem("missing")).toBeNull();
  });

  it("round-trips a value", () => {
    const storage = memoryStorage();

    storage.setItem("a", "1");

    expect(storage.getItem("a")).toBe("1");
  });

  it("starts from the entries it is given", () => {
    expect(memoryStorage({ a: "1" }).getItem("a")).toBe("1");
  });
});

describe("browserStorage", () => {
  /** Run `body` with `globalThis.localStorage` replaced, then restore it. */
  function withLocalStorage(descriptor: PropertyDescriptor, body: () => void): void {
    const original = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
    Object.defineProperty(globalThis, "localStorage", { configurable: true, ...descriptor });
    try {
      body();
    } finally {
      if (original === undefined) {
        Reflect.deleteProperty(globalThis, "localStorage");
      } else {
        Object.defineProperty(globalThis, "localStorage", original);
      }
    }
  }

  it("returns the webview's localStorage when it is available", () => {
    const fake = memoryStorage();

    withLocalStorage({ value: fake }, () => {
      expect(browserStorage()).toBe(fake);
    });
  });

  it("shares one fallback store between calls when the webview refuses storage", () => {
    withLocalStorage(
      {
        get() {
          throw new Error("storage is disabled");
        },
      },
      () => {
        browserStorage().setItem("slate.test.shared", "1");

        expect(browserStorage().getItem("slate.test.shared")).toBe("1");
      },
    );
  });

  it("falls back to memory when the webview refuses storage", () => {
    withLocalStorage(
      {
        get() {
          throw new Error("storage is disabled");
        },
      },
      () => {
        const storage = browserStorage();

        storage.setItem("slate.test.fallback", "1");

        expect(storage.getItem("slate.test.fallback")).toBe("1");
      },
    );
  });
});

describe("loadSettings", () => {
  it("returns the defaults when nothing is stored", () => {
    expect(loadSettings(new FakeStorage())).toEqual({
      settings: DEFAULT_SETTINGS,
      problems: [],
      readFailed: false,
    });
  });

  it("reads a stored value", () => {
    const storage = new FakeStorage({ [SETTINGS_STORAGE_KEY]: '{"defaultCreator":"JE"}' });

    const { settings, problems } = loadSettings(storage);

    expect(problems).toEqual([]);
    expect(settings.defaultCreator).toBe("JE");
  });

  it("reports corrupt text and keeps the defaults", () => {
    const storage = new FakeStorage({ [SETTINGS_STORAGE_KEY]: "{ not json" });

    expect(loadSettings(storage)).toEqual({
      settings: DEFAULT_SETTINGS,
      problems: ["settings file is not valid JSON"],
      readFailed: false,
    });
  });

  it("keeps the valid fields of a partial value", () => {
    const storage = new FakeStorage({
      [SETTINGS_STORAGE_KEY]: '{"sttModel":"small.en","confidenceThreshold":9}',
    });

    const { settings, problems } = loadSettings(storage);

    expect(settings.sttModel).toBe("small.en");
    expect(settings.confidenceThreshold).toBe(DEFAULT_SETTINGS.confidenceThreshold);
    expect(problems).toEqual(["confidenceThreshold must be a number from 0 to 1"]);
  });

  it("ignores a key a newer build wrote", () => {
    const storage = new FakeStorage({
      [SETTINGS_STORAGE_KEY]: '{"defaultSource":"LIB","futureKnob":3}',
    });

    const { settings, problems } = loadSettings(storage);

    expect(problems).toEqual([]);
    expect(settings.defaultSource).toBe("LIB");
    expect(settings).not.toHaveProperty("futureKnob");
  });

  it("reports a storage that refuses reads", () => {
    const storage = new FakeStorage();
    storage.failRead = true;

    expect(loadSettings(storage)).toEqual({
      settings: DEFAULT_SETTINGS,
      problems: ["settings could not be read from storage"],
      readFailed: true,
    });
  });
});

describe("READ_FAILURE_PROBLEM", () => {
  it("is the notice sentence in lower case, so the sentence exists once", () => {
    expect(READ_FAILURE_PROBLEM).toBe(READ_FAILURE_NOTICE.toLowerCase());
  });
});

describe("saveSettings", () => {
  it("writes the serialised settings", () => {
    const storage = new FakeStorage();
    const custom: Settings = { ...DEFAULT_SETTINGS, defaultCreator: "JE" };

    const result = saveSettings(storage, custom);

    expect(result).toEqual({ ok: true });
    expect(stored(storage)["defaultCreator"]).toBe("JE");
  });

  it("round-trips through loadSettings", () => {
    const storage = new FakeStorage();
    const custom: Settings = {
      ...DEFAULT_SETTINGS,
      outputDestination: "D:/slate",
      filenameTemplate: "{catId}_{fxName}_{creator}_{source}",
    };

    saveSettings(storage, custom);

    expect(loadSettings(storage).settings).toEqual(custom);
  });

  it("reports a storage that refuses writes", () => {
    const storage = new FakeStorage();
    storage.failWrite = true;

    expect(saveSettings(storage, DEFAULT_SETTINGS)).toEqual({
      ok: false,
      problem: "settings could not be saved to storage",
    });
  });
});

describe("predictOptions", () => {
  it("passes the creator and source through", () => {
    expect(
      predictOptions({ ...DEFAULT_SETTINGS, defaultCreator: "JE", defaultSource: "LIB" }),
    ).toEqual({ creatorId: "JE", sourceId: "LIB" });
  });

  it("omits an empty creator and source", () => {
    expect(predictOptions(DEFAULT_SETTINGS)).toEqual({});
  });

  it("omits a blank creator and source", () => {
    expect(
      predictOptions({ ...DEFAULT_SETTINGS, defaultCreator: "  ", defaultSource: "" }),
    ).toEqual({});
  });
});

describe("filenameDefaults", () => {
  it("maps the settings onto the filename builder", () => {
    expect(
      filenameDefaults({
        ...DEFAULT_SETTINGS,
        defaultCreator: "JE",
        defaultSource: "LIB",
        filenameTemplate: "{catId}",
      }),
    ).toEqual({ creator: "JE", source: "LIB", template: "{catId}" });
  });

  it("uses the default template when the settings carry it", () => {
    expect(filenameDefaults(DEFAULT_SETTINGS).template).toBe(DEFAULT_FILENAME_TEMPLATE);
  });
});

describe("settingsAccess", () => {
  it("reads once and derives both views", () => {
    const storage = new FakeStorage({
      [SETTINGS_STORAGE_KEY]: '{"defaultCreator":"JE","defaultSource":"LIB"}',
    });

    const access = settingsAccess(storage);

    expect(access.settings.defaultCreator).toBe("JE");
    expect(access.problems).toEqual([]);
    expect(access.readFailed).toBe(false);
    expect(access.predict).toEqual({ creatorId: "JE", sourceId: "LIB" });
    expect(access.filename).toEqual({
      creator: "JE",
      source: "LIB",
      template: DEFAULT_FILENAME_TEMPLATE,
    });
  });

  it("surfaces the problems of a corrupt value", () => {
    const storage = new FakeStorage({ [SETTINGS_STORAGE_KEY]: "nope" });

    const access = settingsAccess(storage);

    expect(access.settings).toEqual(DEFAULT_SETTINGS);
    expect(access.problems).toEqual(["settings file is not valid JSON"]);
    expect(access.readFailed).toBe(false);
  });

  it("marks a refused read as a read failure, not a rejected value", () => {
    const storage = new FakeStorage();
    storage.failRead = true;

    const access = settingsAccess(storage);

    expect(access.settings).toEqual(DEFAULT_SETTINGS);
    expect(access.readFailed).toBe(true);
  });
});

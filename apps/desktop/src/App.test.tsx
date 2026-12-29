import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  App,
  StatusBar,
  TAXONOMY_LIMIT,
  loadTaxonomy,
  probeEngine,
  settingsNotice,
  statusText,
  statusTone,
  type EngineStatus,
} from "./App.tsx";
import { Inspector } from "./app/Inspector.tsx";
import { navigate } from "./app/router.tsx";
import { EngineClient, EngineError, type FetchLike } from "./lib/engine.ts";
import { IPC_ENDPOINT, ipcFetch } from "./lib/ipc.ts";
import type { ReviewRow } from "./lib/queue.ts";
import type { Prediction, TaxonomyEntry } from "./lib/schema.ts";
import { READ_FAILURE_NOTICE, SETTINGS_STORAGE_KEY, memoryStorage } from "./lib/settings-store.ts";

const health = {
  schema_version: 1,
  status: "ok",
  warm: true,
  ttucs_version: "0.3.0",
  ucs_version: "8.2.1",
  model: { name: "bow", version: "0.2.0" },
  offline: true,
  unknown_threshold: 0.4,
  category_threshold: 0.55,
};

const taxonomyEntries = [
  { cat_id: "DOORCreak", category: "DOOR", subcategory: "Creak", cat_short: "DOORCreak" },
  { cat_id: "WNDWSlam", category: "WNDW", subcategory: "Slam", cat_short: "WNDWSlam" },
];

const endpoint = { baseUrl: "http://127.0.0.1:1", token: "t" };

function clientReturning(body: unknown, status = 200): EngineClient {
  const fetch: FetchLike = () =>
    Promise.resolve(new Response(JSON.stringify(body), { status }));
  return new EngineClient({ endpoint, fetch });
}

/** A client that answers health, then the taxonomy list with `entries` and `status`. */
function clientWithTaxonomy(entries: unknown, status = 200): EngineClient {
  const fetch: FetchLike = (input) =>
    Promise.resolve(
      new URL(input).pathname === "/health"
        ? new Response(JSON.stringify(health))
        : new Response(JSON.stringify({ schema_version: 1, entries }), { status }),
    );
  return new EngineClient({ endpoint, fetch });
}

/** A client whose health probe rejects with `error`, for the failure paths. */
function clientFailingWith(error: unknown): EngineClient {
  return { health: () => Promise.reject(error) } as unknown as EngineClient;
}

/** One request a scan client received, so a test can assert what the UI sent. */
interface ScanCall {
  readonly path: string;
  readonly body: unknown;
}

/** A scan reply with two files and nothing skipped. */
const scanReply = {
  root: "/audio",
  files: [
    { path: "/audio/a.wav", name: "a.wav" },
    { path: "/audio/b.wav", name: "b.wav" },
  ],
  skipped: [],
  unreadable: [],
};

/** The slate fields `/parse` returns for either fixture file. */
const slate = { raw_text: "door creak", description: "door creak" };
/**
 * A client that answers health, taxonomy, the folder picker, the scan, the probe and
 * transcription.
 *
 * `root: null` stands for a cancelled picker, and a non-200 `scanStatus` or `probeStatus`
 * stands for an engine that refuses that route. `fail` lists the paths whose transcription
 * returns 500, and `holdFirst` keeps the first file's transcription in flight until `release`
 * is called, so a test can cancel mid-run.
 */
function clientScanning(
  reply: unknown,
  options: {
    root?: string | null;
    scanStatus?: number;
    probeStatus?: number;
    fail?: readonly string[];
    holdFirst?: boolean;
    holdParse?: boolean;
    predictShort?: number;
  } = {},
): { client: EngineClient; calls: ScanCall[]; release: () => void } {
  const calls: ScanCall[] = [];
  let release = (): void => undefined;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  const fetch: FetchLike = async (input, init) => {
    const url = new URL(input);
    const body: unknown = init?.body === undefined ? undefined : JSON.parse(String(init.body));
    calls.push({ path: url.pathname, body });
    switch (url.pathname) {
      case "/health":
        return Promise.resolve(new Response(JSON.stringify(health)));
      case "/taxonomy/search":
        return Promise.resolve(
          new Response(JSON.stringify({ schema_version: 1, entries: taxonomyEntries })),
        );
      case "/pick/folder":
        return Promise.resolve(
          new Response(
            JSON.stringify({
              schema_version: 1,
              path: options.root === undefined ? "/audio" : options.root,
            }),
          ),
        );
      case "/scan":
        return Promise.resolve(
          new Response(JSON.stringify(reply), { status: options.scanStatus ?? 200 }),
        );
      case "/probe":
        return Promise.resolve(
          new Response(
            JSON.stringify({
              schema_version: 1,
              path: (body as { path: string }).path,
              source: {
                format: "wav",
                sample_rate: 48000,
                channels: 2,
                layout: "stereo",
                bits_per_sample: 24,
                duration_seconds: 1.5,
              },
            }),
            { status: options.probeStatus ?? 200 },
          ),
        );
      case "/transcribe": {
        const path = (body as { path: string }).path;
        if (options.holdFirst === true && path === "/audio/a.wav") await held;
        if (options.fail?.includes(path) === true) {
          return new Response(JSON.stringify({ message: "no speech" }), { status: 500 });
        }
        return new Response(
          JSON.stringify({
            schema_version: 1,
            segments: [{ start_ms: 0, end_ms: 500, text: `slate for ${path}` }],
          }),
        );
      }
      case "/transcribe/cancel":
        return new Response(JSON.stringify({ schema_version: 1, cancelled: true }));
      case "/parse": {
        if (options.holdParse === true) await held;
        return new Response(JSON.stringify({ schema_version: 1, slates: [slate, slate] }));
      }
      case "/predict": {
        const predictions = [predictionFor("DOORCreak"), predictionFor("DOORCreak")];
        const short = predictions.slice(0, options.predictShort ?? predictions.length);
        return new Response(JSON.stringify({ schema_version: 1, predictions: short }));
      }
      default:
        return Promise.resolve(
          new Response(JSON.stringify({ message: "unexpected" }), { status: 404 }),
        );
    }
  };
  return { client: new EngineClient({ endpoint, fetch }), calls, release: () => release() };
}

/**
 * Drop one file onto the queue and select the row it adds.
 *
 * `fireEvent.drop` is the one call `user-event` cannot replace: version 14 has no drop API, so
 * a drag-drop has to be dispatched directly. Every click goes through `user-event`.
 */
async function dropAndSelect(name: string): Promise<void> {
  const user = userEvent.setup();
  fireEvent.drop(screen.getByTestId("drop-zone"), {
    dataTransfer: { files: [new File(["x"], name, { type: "audio/wav" })] },
  });
  await user.click(
    screen.getByRole("button", { name: new RegExp(name.replace(".", "\\.")) }),
  );
}

/** Install a stub IPC bridge on the global the Tauri window carries. */
function bridge(
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>,
): void {
  (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
}

afterEach(() => {
  delete (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
});

/** A prediction whose file name carries `catId`, for the inspector's CatID check. */
function predictionFor(catId: string): Prediction {
  return {
    cat_id: catId,
    category: "DOORS",
    subcategory: "Creak",
    cat_short: catId,
    category_full: "Doors",
    confidence: 0.5,
    decision: "confident",
    filename: `${catId}_Door Creak_NONE_NONE`,
    keywords: [],
    alternatives: [],
  };
}

/** A ready row whose file name carries `catId`. */
function inspectorRow(catId: string): ReviewRow {
  return {
    id: "/tmp/a.wav",
    fileName: "a.wav",
    transcript: "door creak",
    slate: null,
    prediction: predictionFor(catId),
    override: null,
    status: "ready",
    error: null,
    durationSeconds: null,
  };
}

describe("probeEngine", () => {
  it("reports a healthy engine", async () => {
    const status = await probeEngine(clientReturning(health));

    expect(status.state).toBe("healthy");
  });

  it("reports an unavailable engine with the error kind", async () => {
    const status = await probeEngine(clientReturning({ error: "no" }, 401));

    expect(status.state).toBe("unavailable");
    if (status.state === "unavailable") {
      expect(status.reason).toContain("unauthorised");
    }
  });

  it("reports a schema refusal with both versions", async () => {
    const status = await probeEngine(clientReturning({ ...health, schema_version: 2 }));

    expect(status).toEqual({ state: "schema_refused", engineVersion: 2, clientVersion: 1 });
  });

  it("does not read a version out of a shape mismatch", async () => {
    const status = await probeEngine(clientReturning({ schema_version: 1 }));

    expect(status.state).toBe("unavailable");
  });

  it("reads a schema refusal from the shell's schema_mismatch kind", async () => {
    bridge(async () => {
      throw {
        kind: "schema_mismatch",
        message: "ttucs serve speaks schema_version 2, this client supports 1",
      };
    });
    const client = new EngineClient({ endpoint: IPC_ENDPOINT, fetch: ipcFetch });

    const status = await probeEngine(client);

    expect(status).toEqual({ state: "schema_refused", engineVersion: 2, clientVersion: 1 });
  });

  it("does not read a version out of a number too large to be one", async () => {
    const message = `engine speaks schema_version ${"9".repeat(400)}, this client supports 1`;

    const status = await probeEngine(clientFailingWith(new EngineError("schema", message)));

    expect(status.state).toBe("unavailable");
  });

  it("reports an unavailable engine when the failure is not an engine error", async () => {
    const status = await probeEngine(clientFailingWith(new Error("boom")));

    expect(status).toEqual({ state: "unavailable", reason: "Error: boom" });
  });
});

describe("loadTaxonomy", () => {
  it("asks the search route for the list in taxonomy order", async () => {
    const urls: string[] = [];
    const fetch: FetchLike = (input) => {
      urls.push(input);
      return Promise.resolve(
        new Response(JSON.stringify({ schema_version: 1, entries: taxonomyEntries })),
      );
    };
    const client = new EngineClient({ endpoint, fetch });

    const load = await loadTaxonomy(client);

    expect(urls[0]).toBe(`http://127.0.0.1:1/taxonomy/search?q=&limit=${TAXONOMY_LIMIT}`);
    expect(load.entries).toHaveLength(2);
    expect(load.truncated).toBe(false);
  });

  it("reports a reply that fills the cap as truncated", async () => {
    const full = Array.from({ length: TAXONOMY_LIMIT }, (_, index) => ({
      cat_id: `CAT${index}`,
      category: "DOORS",
      subcategory: "Creak",
      cat_short: `CAT${index}`,
    }));

    const load = await loadTaxonomy(clientWithTaxonomy(full));

    expect(load.entries).toHaveLength(TAXONOMY_LIMIT);
    expect(load.truncated).toBe(true);
  });

  it("returns no entries when the engine refuses", async () => {
    const load = await loadTaxonomy(clientReturning({ error: "no" }, 500));

    expect(load.entries).toEqual([]);
    expect(load.truncated).toBe(false);
  });
});

describe("statusTone", () => {
  it("is ok for a warm healthy engine", () => {
    expect(statusTone({ state: "healthy", health: { ...health, warm: true } as never })).toBe("ok");
  });

  it("is warn for a healthy but cold engine", () => {
    expect(statusTone({ state: "healthy", health: { ...health, warm: false } as never })).toBe(
      "warn",
    );
  });

  it("is warn while checking", () => {
    expect(statusTone({ state: "checking" })).toBe("warn");
  });

  it("is danger when unavailable", () => {
    expect(statusTone({ state: "unavailable", reason: "x" })).toBe("danger");
  });

  it("is danger when the engine speaks another schema version", () => {
    const status: EngineStatus = { state: "schema_refused", engineVersion: 2, clientVersion: 1 };

    expect(statusTone(status)).toBe("danger");
  });
});

describe("statusText", () => {
  it("says it is checking", () => {
    expect(statusText({ state: "checking" })).toContain("Checking");
  });

  it("names the versions when healthy", () => {
    const text = statusText({ state: "healthy", health: health as never });

    expect(text).toContain("ttucs 0.3.0");
    expect(text).toContain("UCS 8.2.1");
    expect(text).toContain("warm");
    expect(text).toContain("offline");
  });

  it("says loading when the model is cold", () => {
    const text = statusText({ state: "healthy", health: { ...health, warm: false } as never });

    expect(text).toContain("loading");
  });

  it("includes the reason when unavailable", () => {
    expect(statusText({ state: "unavailable", reason: "transport: refused" })).toContain(
      "transport: refused",
    );
  });

  it("names both versions when the engine speaks another schema version", () => {
    const text = statusText({ state: "schema_refused", engineVersion: 2, clientVersion: 1 });

    expect(text).toContain("schema_version 2");
    expect(text).toContain("this client supports 1");
    expect(text).toContain("update Slate-To-UCS");
  });
});

describe("StatusBar", () => {
  it("announces the status politely", () => {
    const status: EngineStatus = { state: "unavailable", reason: "no endpoint" };

    render(<StatusBar status={status} />);

    expect(screen.getByRole("status")).toHaveTextContent("Engine unavailable — no endpoint");
  });

  it("shows a settings notice beside the status", () => {
    const unavailable: EngineStatus = { state: "unavailable", reason: "no endpoint" };
    const notice = "Settings: 1 of the stored values could not be used";

    render(<StatusBar status={unavailable} notice={notice} />);

    expect(screen.getByRole("status")).toHaveTextContent(notice);
  });
});

describe("settingsNotice", () => {
  it("is null when nothing was rejected", () => {
    expect(settingsNotice([])).toBeNull();
  });

  it("counts the rejected values", () => {
    expect(settingsNotice(["a", "b"])).toBe(
      "Settings: 2 of the stored values could not be used",
    );
  });

  it("names a refused read as a read failure, not a rejected value", () => {
    expect(settingsNotice(["settings could not be read from storage"], true)).toBe(
      READ_FAILURE_NOTICE,
    );
  });
});

describe("App", () => {
  it("renders the workspace with both panes", () => {
    render(<App />);

    expect(screen.getByRole("heading", { name: "Slate-To-UCS" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Queue" })).toBeInTheDocument();
    expect(screen.getByRole("complementary", { name: "Inspector" })).toBeInTheDocument();
  });

  it("marks the active route in the navigation", () => {
    render(<App />);

    expect(screen.getByRole("link", { name: "Workspace" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(screen.getByRole("link", { name: "Settings" })).not.toHaveAttribute("aria-current");
  });

  it("shows the settings screen when the hash says so", () => {
    globalThis.location.hash = "#/settings";

    render(<App />);

    expect(screen.getByRole("region", { name: "Settings" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Queue" })).not.toBeInTheDocument();
  });

  it("reports stored settings that could not be used in the status bar", () => {
    const storage = memoryStorage({ [SETTINGS_STORAGE_KEY]: "{ not json" });

    render(<App settingsStorage={storage} />);

    expect(screen.getByRole("status")).toHaveTextContent(
      "Settings: 1 of the stored values could not be used",
    );
  });

  it("clears the settings notice once the user fixes the stored value", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage({
      [SETTINGS_STORAGE_KEY]: '{"confidenceThreshold":9}',
    });
    render(<App settingsStorage={storage} />);
    expect(screen.getByRole("status")).toHaveTextContent(
      "Settings: 1 of the stored values could not be used",
    );

    act(() => {
      navigate("settings");
    });
    const input = screen.getByLabelText("Confidence threshold");
    await user.clear(input);
    await user.type(input, "0.7");

    expect(screen.getByRole("status")).not.toHaveTextContent("could not be used");
  });

  it("clears the panel alert with the status notice", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage({
      [SETTINGS_STORAGE_KEY]: '{"confidenceThreshold":9}',
    });
    render(<App settingsStorage={storage} />);

    act(() => {
      navigate("settings");
    });
    const panel = screen.getByRole("region", { name: "Settings" });
    expect(within(panel).getByRole("alert")).toHaveTextContent(
      "Some stored settings could not be used",
    );
    expect(screen.getByRole("status")).toHaveTextContent("could not be used");

    const input = screen.getByLabelText("Confidence threshold");
    await user.clear(input);
    await user.type(input, "0.7");

    expect(within(panel).queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("status")).not.toHaveTextContent("could not be used");
  });

  it("reads the store once per settings save", async () => {
    const user = userEvent.setup();
    const inner = memoryStorage();
    let reads = 0;
    const storage = {
      getItem: (key: string) => {
        reads += 1;
        return inner.getItem(key);
      },
      setItem: (key: string, value: string) => {
        inner.setItem(key, value);
      },
    };
    render(<App settingsStorage={storage} />);
    act(() => {
      navigate("settings");
    });
    reads = 0;

    await user.type(screen.getByLabelText("Creator ID"), "J");

    expect(reads).toBe(1);
  });

  it("names a refused settings read in the status bar", () => {
    const storage = {
      getItem: () => {
        throw new Error("read denied");
      },
      setItem: () => undefined,
    };

    render(<App settingsStorage={storage} />);

    expect(screen.getByRole("status")).toHaveTextContent(
      "Settings could not be read from storage",
    );
  });

  it("reports a missing endpoint in the status bar", async () => {
    render(<App />);

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("no engine endpoint configured");
    });
  });

  it("reports a healthy engine in the status bar", async () => {
    render(<App client={clientReturning(health)} />);

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("ttucs 0.3.0");
    });
  });

  it("does not mention schema_version for a healthy engine", async () => {
    render(<App client={clientReturning(health)} />);

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("ttucs 0.3.0");
    });

    expect(screen.getByRole("status")).not.toHaveTextContent("schema_version");
  });

  it("reports an unreachable engine in the status bar", async () => {
    render(<App client={clientReturning({ error: "no" }, 500)} />);

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("Engine unavailable");
    });
  });

  it("loads the taxonomy into the inspector", async () => {
    render(<App client={clientWithTaxonomy(taxonomyEntries)} />);

    dropAndSelect("a.wav");

    expect(await screen.findByRole("option", { name: /DOORCreak/ })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /WNDWSlam/ })).toBeInTheDocument();
  });

  it("leaves the window usable when the taxonomy fails to load", async () => {
    render(<App client={clientWithTaxonomy([], 500)} />);

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("ttucs 0.3.0");
    });

    dropAndSelect("a.wav");

    expect(screen.getByRole("region", { name: "Queue" })).toBeInTheDocument();
    expect(screen.queryAllByRole("option")).toHaveLength(0);
  });

  it("shows a schema refusal in danger", async () => {
    render(<App client={clientReturning({ ...health, schema_version: 2 })} />);

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("schema_version 2");
    });

    expect(screen.getByRole("status").querySelector(".status__dot")).toHaveClass(
      "status__dot--danger",
    );
  });

  it("loads the taxonomy again once health reports healthy", async () => {
    let taxonomyCalls = 0;
    bridge(async (command) => {
      if (command === "health") return health;
      taxonomyCalls += 1;
      if (taxonomyCalls === 1) {
        throw { kind: "not_ready", message: "the engine is still starting" };
      }
      return { schema_version: 1, entries: taxonomyEntries };
    });
    const client = new EngineClient({ endpoint: IPC_ENDPOINT, fetch: ipcFetch });

    render(<App client={client} />);
    dropAndSelect("a.wav");

    expect(await screen.findByRole("option", { name: /DOORCreak/ })).toBeInTheDocument();
    expect(taxonomyCalls).toBe(2);
  });

  it("does not ask for the taxonomy before health reports healthy", async () => {
    let taxonomyCalls = 0;
    bridge(async (command) => {
      if (command === "health") return new Promise(() => undefined);
      taxonomyCalls += 1;
      return { schema_version: 1, entries: taxonomyEntries };
    });
    const client = new EngineClient({ endpoint: IPC_ENDPOINT, fetch: ipcFetch });

    render(<App client={client} />);

    expect(screen.getByRole("status")).toHaveTextContent("Checking the engine");
    expect(taxonomyCalls).toBe(0);
  });

  it("ignores a taxonomy reply that arrives after unmount", async () => {
    let settle: ((response: Response) => void) | undefined;
    const fetch: FetchLike = (input) => {
      if (new URL(input).pathname === "/health") {
        return Promise.resolve(new Response(JSON.stringify(health)));
      }
      return new Promise<Response>((resolve) => {
        settle = resolve;
      });
    };
    const client = new EngineClient({ endpoint, fetch });
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);

    try {
      const view = render(<App client={client} />);
      await waitFor(() => {
        expect(settle).toBeDefined();
      });

      view.unmount();
      await act(async () => {
        settle?.(new Response(JSON.stringify({ schema_version: 1, entries: taxonomyEntries })));
      });

      expect(consoleError).not.toHaveBeenCalled();
    } finally {
      consoleError.mockRestore();
    }
  });

  it("does not apply a stale taxonomy reply after the client changes", async () => {
    let settleFirst: ((response: Response) => void) | undefined;
    const firstFetch: FetchLike = (input) =>
      new URL(input).pathname === "/health"
        ? Promise.resolve(new Response(JSON.stringify(health)))
        : new Promise<Response>((resolve) => {
            settleFirst = resolve;
          });
    const stale = [
      { cat_id: "STALECat", category: "DOOR", subcategory: "Creak", cat_short: "STALECat" },
    ];
    const view = render(<App client={new EngineClient({ endpoint, fetch: firstFetch })} />);
    await waitFor(() => {
      expect(settleFirst).toBeDefined();
    });

    view.rerender(<App client={clientWithTaxonomy(taxonomyEntries)} />);
    dropAndSelect("a.wav");
    expect(await screen.findByRole("option", { name: /DOORCreak/ })).toBeInTheDocument();

    await act(async () => {
      settleFirst?.(new Response(JSON.stringify({ schema_version: 1, entries: stale })));
    });

    expect(screen.queryByRole("option", { name: /STALECat/ })).not.toBeInTheDocument();
  });
});

describe("App folder scan", () => {
  it("populates the queue from a scan with paths and durations", async () => {
    const { client, calls } = clientScanning(scanReply);
    const user = userEvent.setup();
    render(<App client={client} />);

    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    expect(await queue.findByText("a.wav")).toBeInTheDocument();
    expect(queue.getByText("b.wav")).toBeInTheDocument();
    expect(queue.getAllByText("1.5s")).toHaveLength(2);
    expect(screen.getByRole("checkbox", { name: "Include subfolders" })).toBeChecked();
    const probed = calls
      .filter((call) => call.path === "/probe")
      .map((call) => (call.body as { path: string }).path);
    expect(probed).toEqual(["/audio/a.wav", "/audio/b.wav"]);
    expect(calls.find((call) => call.path === "/scan")?.body).toEqual({
      root: "/audio",
      recursive: true,
    });
  });

  it("adds nothing when the picker is cancelled", async () => {
    const { client, calls } = clientScanning(scanReply, { root: null });
    const user = userEvent.setup();
    render(<App client={client} />);

    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Scan folder" })).toBeEnabled();
    });
    expect(calls.some((call) => call.path === "/scan")).toBe(false);
    expect(screen.queryByText("a.wav")).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("says so when the folder holds no audio", async () => {
    const { client } = clientScanning({ ...scanReply, files: [] });
    const user = userEvent.setup();
    render(<App client={client} />);

    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    expect(await screen.findByText("That folder has no audio files.")).toBeInTheDocument();
  });

  it("shows the engine error when the scan fails", async () => {
    const { client } = clientScanning({ message: "no" }, { scanStatus: 500 });
    const user = userEvent.setup();
    render(<App client={client} />);

    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "status: engine returned 500 for POST /scan",
    );
    expect(screen.getByRole("region", { name: "Queue" })).toBeInTheDocument();
  });

  it("shows the skipped and unreadable counts beside the queue", async () => {
    const { client } = clientScanning({
      ...scanReply,
      skipped: [{ path: "/audio/notes.txt", reason: "extension" }],
      unreadable: [{ path: "/audio/locked", message: "denied" }],
    });
    const user = userEvent.setup();
    render(<App client={client} />);

    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    expect(await screen.findByText("1 skipped · 1 unreadable")).toBeInTheDocument();
  });

  it("sends the recursive toggle to the scan", async () => {
    const { client, calls } = clientScanning(scanReply);
    const user = userEvent.setup();
    render(<App client={client} />);

    await user.click(screen.getByRole("checkbox", { name: "Include subfolders" }));
    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    await waitFor(() => {
      expect(calls.some((call) => call.path === "/scan")).toBe(true);
    });
    expect(calls.find((call) => call.path === "/scan")?.body).toEqual({
      root: "/audio",
      recursive: false,
    });
  });

  it("leaves a row without a duration when its probe fails", async () => {
    const { client } = clientScanning(scanReply, { probeStatus: 500 });
    const user = userEvent.setup();
    render(<App client={client} />);

    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    expect(await queue.findByText("a.wav")).toBeInTheDocument();
    expect(queue.queryByText("1.5s")).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("does nothing when there is no engine to scan with", async () => {
    const user = userEvent.setup();
    render(<App />);

    await user.click(screen.getByRole("button", { name: "Scan folder" }));

    expect(screen.getByRole("button", { name: "Scan folder" })).toBeEnabled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(
      screen.getByText("No recordings yet. Drop files or scan a folder."),
    ).toBeInTheDocument();
  });
});

describe("App pipeline", () => {
  /** Scan the two fixture files into the queue. */
  async function scanInto(
    user: ReturnType<typeof userEvent.setup>,
    client: EngineClient,
  ): Promise<void> {
    render(<App client={client} />);
    await user.click(screen.getByRole("button", { name: "Scan folder" }));
    await within(screen.getByRole("region", { name: "Queue" })).findByText("a.wav");
  }

  /** The transcription calls the client received, in order. */
  function transcribed(calls: readonly ScanCall[]): string[] {
    return calls
      .filter((call) => call.path === "/transcribe")
      .map((call) => (call.body as { path: string }).path);
  }

  it("transcribes every pending row and shows each status", async () => {
    const { client, calls } = clientScanning(scanReply);
    const user = userEvent.setup();
    await scanInto(user, client);

    await user.click(screen.getByRole("button", { name: "Transcribe" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    await waitFor(() => {
      expect(queue.getAllByText("confident")).toHaveLength(2);
    });
    expect(queue.getByText("2 / 2 transcribed")).toBeInTheDocument();
    expect(transcribed(calls)).toEqual(["/audio/a.wav", "/audio/b.wav"]);
  });

  it("keeps a finished row when a cancel arrives late", async () => {
    const { client, calls, release } = clientScanning(scanReply, { holdFirst: true });
    const user = userEvent.setup();
    await scanInto(user, client);
    await user.click(screen.getByRole("button", { name: "Transcribe" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    await waitFor(() => {
      expect(queue.getByText("transcribing")).toBeInTheDocument();
    });
    expect(queue.getByText("1 / 2 transcribed")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Transcribe" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Retry failed" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    release();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
    });
    expect(queue.queryByText("transcribing")).not.toBeInTheDocument();
    await waitFor(() => {
      expect(queue.getByText("confident")).toBeInTheDocument();
    });
    expect(calls.filter((call) => call.path === "/transcribe/cancel")).toEqual([]);
  });

  it("retries only the failed rows", async () => {
    const { client, calls } = clientScanning(scanReply, { fail: ["/audio/a.wav"] });
    const user = userEvent.setup();
    await scanInto(user, client);
    await user.click(screen.getByRole("button", { name: "Transcribe" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    await waitFor(() => {
      expect(queue.getByText("failed")).toBeInTheDocument();
    });
    await waitFor(() => {
      expect(queue.getByText("confident")).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "Retry failed" }));

    await waitFor(() => {
      expect(transcribed(calls)).toHaveLength(3);
    });
    expect(transcribed(calls)).toEqual(["/audio/a.wav", "/audio/b.wav", "/audio/a.wav"]);
    expect(queue.getAllByText("confident")).toHaveLength(1);
  });

  it("parses and predicts every transcribed row and shows it ready with a CatID", async () => {
    const { client, calls } = clientScanning(scanReply);
    const user = userEvent.setup();
    await scanInto(user, client);
    await user.click(screen.getByRole("button", { name: "Transcribe" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    await waitFor(() => {
      expect(queue.getAllByText("confident")).toHaveLength(2);
    });
    expect(queue.getAllByText("DOORCreak")).toHaveLength(2);
    expect(queue.getByText("2 / 2 predicted")).toBeInTheDocument();
    const texts = ["slate for /audio/a.wav", "slate for /audio/b.wav"];
    expect(calls.filter((call) => call.path === "/parse").map((call) => call.body)).toEqual([
      { texts },
    ]);
    expect(calls.filter((call) => call.path === "/predict").map((call) => call.body)).toEqual([
      { texts },
    ]);
  });

  it("reads the settings when predict runs, not when the run started", async () => {
    const { client, calls, release } = clientScanning(scanReply, { holdParse: true });
    const user = userEvent.setup();
    render(<App client={client} settingsStorage={memoryStorage()} />);
    await user.click(screen.getByRole("button", { name: "Scan folder" }));
    await within(screen.getByRole("region", { name: "Queue" })).findByText("a.wav");
    await user.click(screen.getByRole("button", { name: "Transcribe" }));
    await waitFor(() => {
      expect(calls.filter((call) => call.path === "/parse")).toHaveLength(1);
    });

    act(() => {
      navigate("settings");
    });
    await user.type(screen.getByLabelText("Creator ID"), "JE");
    release();

    await waitFor(() => {
      expect(calls.filter((call) => call.path === "/predict")).toHaveLength(1);
    });
    expect(calls.filter((call) => call.path === "/predict").map((call) => call.body)).toEqual([
      { texts: ["slate for /audio/a.wav", "slate for /audio/b.wav"], creator_id: "JE" },
    ]);
  });

  it("marks only the rows a short predict reply left uncovered as failed", async () => {
    const { client } = clientScanning(scanReply, { predictShort: 1 });
    const user = userEvent.setup();
    await scanInto(user, client);
    await user.click(screen.getByRole("button", { name: "Transcribe" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    await waitFor(() => {
      expect(queue.getByText("failed")).toBeInTheDocument();
    });
    expect(queue.getAllByText("confident")).toHaveLength(1);
  });

  it("re-runs only the rows that are predicting", async () => {
    const { client, calls, release } = clientScanning(scanReply, {
      fail: ["/audio/a.wav"],
      holdParse: true,
    });
    const user = userEvent.setup();
    await scanInto(user, client);
    await user.click(screen.getByRole("button", { name: "Transcribe" }));

    const queue = within(screen.getByRole("region", { name: "Queue" }));
    await waitFor(() => {
      expect(queue.getByText("predicting")).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: "Predict" }));

    await waitFor(() => {
      expect(queue.getByText("confident")).toBeInTheDocument();
    });
    expect(calls.filter((call) => call.path === "/predict").map((call) => call.body)).toEqual([
      { texts: ["slate for /audio/b.wav"] },
    ]);
    expect(screen.getByRole("button", { name: "Predict" })).toBeDisabled();

    await act(async () => {
      release();
    });
    expect(queue.getByText("confident")).toBeInTheDocument();
    expect(calls.filter((call) => call.path === "/predict")).toHaveLength(1);
  });
});

describe("Inspector taxonomy completeness", () => {
  const truncated: TaxonomyEntry[] = Array.from({ length: TAXONOMY_LIMIT }, (_, index) => ({
    cat_id: `CAT${String(index).padStart(3, "0")}`,
    category: "DOORS",
    subcategory: "Creak",
    cat_short: `CAT${index}`,
  }));

  it("does not reject a CatID outside a truncated taxonomy", () => {
    render(
      <Inspector
        row={inspectorRow("DOORCreak")}
        taxonomy={truncated}
        isTaxonomyComplete={false}
        onOverride={() => undefined}
        onClearOverride={() => undefined}
        predict={null}
        onRowChange={() => undefined}
        onFilenameChange={() => undefined}
      />,
    );

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("rejects a CatID outside a complete taxonomy", () => {
    render(
      <Inspector
        row={inspectorRow("VEHHorn")}
        taxonomy={taxonomyEntries}
        isTaxonomyComplete
        onOverride={() => undefined}
        onClearOverride={() => undefined}
        predict={null}
        onRowChange={() => undefined}
        onFilenameChange={() => undefined}
      />,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(
      '"VEHHorn" is not a CatID in this taxonomy.',
    );
  });
});

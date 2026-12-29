import { afterEach, describe, expect, it, vi } from "vitest";

import { EngineError, type EngineErrorKind } from "./engine.ts";
import { ipcFetch, isTauri } from "./ipc.ts";

/**
 * Every kind {@link EngineErrorKind} declares.
 *
 * `Record<EngineErrorKind, true>` makes `tsc --noEmit` fail until a new kind is listed here,
 * so a kind added to `engine.ts` cannot reach the UI as a transport failure unnoticed.
 */
const ALL_KINDS: Record<EngineErrorKind, true> = {
  transport: true,
  not_installed: true,
  startup_timeout: true,
  warm_timeout: true,
  unhealthy: true,
  unauthorised: true,
  schema_mismatch: true,
  request_too_large: true,
  endpoint_file: true,
  malformed: true,
  too_large: true,
  bad_request: true,
  not_found: true,
  schema: true,
  status: true,
  audio: true,
  probe_unsupported: true,
  cancelled: true,
  internal: true,
  not_ready: true,
  rename: true,
  export: true,
  transcribe: true,
};

/** Install a stub bridge on the global the window would carry. */
function bridge(invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>) {
  (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
}

afterEach(() => {
  delete (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
});

describe("isTauri", () => {
  it("is false in a plain browser tab", () => {
    expect(isTauri()).toBe(false);
  });

  it("is true once the bridge is present", () => {
    bridge(async () => ({}));

    expect(isTauri()).toBe(true);
  });
});

describe("ipcFetch", () => {
  it("routes GET /health to the health command", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, warm: true }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/health", { method: "GET" });

    expect(invoke).toHaveBeenCalledWith("health");
    await expect(response.json()).resolves.toEqual({ schema_version: 1, warm: true });
  });

  it("routes POST /predict with the texts and top_k", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, predictions: [] }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/predict", {
      method: "POST",
      body: JSON.stringify({ texts: ["a door"], top_k: 5 }),
    });

    expect(invoke).toHaveBeenCalledWith("predict", { texts: ["a door"], topK: 5 });
    await expect(response.json()).resolves.toEqual({ schema_version: 1, predictions: [] });
  });

  it("answers 404 for a route the shell does not expose", async () => {
    bridge(async () => ({}));

    const response = await ipcFetch("http://ipc.invalid/unknown", { method: "POST" });

    expect(response.status).toBe(404);
  });

  it("routes POST /scan with the root and the recursive flag", async () => {
    const invoke = vi.fn(async () => ({ root: "/slates", files: [], skipped: [], unreadable: [] }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/scan", {
      method: "POST",
      body: JSON.stringify({ root: "/slates", recursive: false }),
    });

    expect(invoke).toHaveBeenCalledWith("scan_folder", { root: "/slates", recursive: false });
    await expect(response.json()).resolves.toEqual({
      root: "/slates",
      files: [],
      skipped: [],
      unreadable: [],
    });
  });

  it("scans recursively when the body omits the flag", async () => {
    const invoke = vi.fn(async () => ({ root: "/slates", files: [], skipped: [], unreadable: [] }));
    bridge(invoke);

    await ipcFetch("http://ipc.invalid/scan", {
      method: "POST",
      body: JSON.stringify({ root: "/slates" }),
    });

    expect(invoke).toHaveBeenCalledWith("scan_folder", { root: "/slates", recursive: true });
  });

  it("routes POST /probe with the path", async () => {
    const invoke = vi.fn(async () => ({ path: "/slates/take.wav", source: {} }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/probe", {
      method: "POST",
      body: JSON.stringify({ path: "/slates/take.wav" }),
    });

    expect(invoke).toHaveBeenCalledWith("probe_file", { path: "/slates/take.wav" });
    await expect(response.json()).resolves.toEqual({ path: "/slates/take.wav", source: {} });
  });

  it("keeps the audio kind on a rejected scan", async () => {
    bridge(async () => {
      throw { kind: "audio", message: "not a directory: /slates" };
    });

    const error = await ipcFetch("http://ipc.invalid/scan", {
      method: "POST",
      body: JSON.stringify({ root: "/slates" }),
    }).catch((caught: unknown) => caught);

    expect(error).toBeInstanceOf(EngineError);
    expect((error as EngineError).kind).toBe("audio");
    expect((error as EngineError).message).toBe("not a directory: /slates");
  });

  it("keeps the probe_unsupported kind on a rejected probe", async () => {
    bridge(async () => {
      throw { kind: "probe_unsupported", message: "a FLAC header does not carry the rate" };
    });

    const error = await ipcFetch("http://ipc.invalid/probe", {
      method: "POST",
      body: JSON.stringify({ path: "/slates/take.flac" }),
    }).catch((caught: unknown) => caught);

    expect(error).toBeInstanceOf(EngineError);
    expect((error as EngineError).kind).toBe("probe_unsupported");
  });

  it("retries the health probe while the sidecar starts", async () => {
    vi.useFakeTimers();
    try {
      let calls = 0;
      bridge(async () => {
        calls += 1;
        if (calls < 3) throw { kind: "not_ready", message: "the engine is still starting" };
        return { schema_version: 1, warm: true };
      });

      const pending = ipcFetch("http://ipc.invalid/health", { method: "GET" });
      await vi.advanceTimersByTimeAsync(1_000);
      const response = await pending;

      expect(calls).toBe(3);
      await expect(response.json()).resolves.toEqual({ schema_version: 1, warm: true });
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not retry a failure that is not a starting sidecar", async () => {
    let calls = 0;
    bridge(async () => {
      calls += 1;
      throw { kind: "internal", message: "the engine lock is poisoned" };
    });

    await expect(ipcFetch("http://ipc.invalid/health", { method: "GET" })).rejects.toThrow(
      "the engine lock is poisoned",
    );
    expect(calls).toBe(1);
  });

  it("keeps the transport kind on a rejected command", async () => {
    bridge(async () => {
      throw { kind: "transport", message: "the engine is still starting" };
    });

    const error = await ipcFetch("http://ipc.invalid/health", { method: "GET" }).catch(
      (caught: unknown) => caught,
    );

    expect((error as EngineError).kind).toBe("transport");
    expect((error as EngineError).message).toBe("the engine is still starting");
  });

  it("keeps the rename kind when the /rename/apply route fails on a full disk", async () => {
    bridge(async () => {
      throw { kind: "rename", message: "/slates: no space left on device" };
    });

    const error = await ipcFetch("http://ipc.invalid/rename/apply", {
      method: "POST",
      body: JSON.stringify({
        directory: "/slates",
        requests: [{ from: "/slates/a.wav", to: "b.wav" }],
        created: "2026-12-28T10:00:00Z",
      }),
    }).catch((caught: unknown) => caught);

    expect((error as EngineError).kind).toBe("rename");
    expect((error as EngineError).message).toBe("/slates: no space left on device");
  });

  it("falls back to transport for a kind the client does not know", async () => {
    bridge(async () => {
      throw { kind: "unheard_of", message: "the shell grew a new failure" };
    });

    const error = await ipcFetch("http://ipc.invalid/health", { method: "GET" }).catch(
      (caught: unknown) => caught,
    );

    expect((error as EngineError).kind).toBe("transport");
    expect((error as EngineError).message).toBe("the shell grew a new failure");
  });

  it.each(Object.keys(ALL_KINDS) as EngineErrorKind[])(
    "keeps the %s kind every engine error kind declares",
    async (kind) => {
      bridge(async () => {
        throw { kind, message: `the shell reported ${kind}` };
      });

      const error = await ipcFetch("http://ipc.invalid/predict", {
        method: "POST",
        body: JSON.stringify({ texts: ["a door"] }),
      }).catch((caught: unknown) => caught);

      expect(error).toBeInstanceOf(EngineError);
      expect((error as EngineError).kind).toBe(kind);
      expect((error as EngineError).message).toBe(`the shell reported ${kind}`);
    },
  );

  it("answers 400 when the scan body has no root", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/scan", {
      method: "POST",
      body: JSON.stringify({ recursive: true }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the probe body has no path", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/probe", {
      method: "POST",
      body: JSON.stringify({}),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the predict body is not JSON", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/predict", {
      method: "POST",
      body: "not json",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the scan body is a JSON scalar", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/scan", {
      method: "POST",
      body: "5",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the predict body is a JSON array", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/predict", {
      method: "POST",
      body: "[1,2]",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the scan body is a JSON array", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/scan", {
      method: "POST",
      body: '["/slates"]',
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the probe body is not JSON", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/probe", {
      method: "POST",
      body: "not json",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the probe body is a JSON null", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/probe", {
      method: "POST",
      body: "null",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("routes POST /parse with the texts", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, slates: [] }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/parse", {
      method: "POST",
      body: JSON.stringify({ texts: ["a door"] }),
    });

    expect(invoke).toHaveBeenCalledWith("parse", { texts: ["a door"] });
    await expect(response.json()).resolves.toEqual({ schema_version: 1, slates: [] });
  });

  it("answers 400 when the parse body is not JSON", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/parse", {
      method: "POST",
      body: "not json",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the parse body has no texts", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/parse", {
      method: "POST",
      body: JSON.stringify({}),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the parse texts are empty", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/parse", {
      method: "POST",
      body: JSON.stringify({ texts: [] }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when a parse text is not a string", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/parse", {
      method: "POST",
      body: JSON.stringify({ texts: ["a door", 5] }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when a parse text is blank", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/parse", {
      method: "POST",
      body: JSON.stringify({ texts: [""] }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when a parse text is only whitespace", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/parse", {
      method: "POST",
      body: JSON.stringify({ texts: ["  "] }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the predict texts are not a list of strings", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/predict", {
      method: "POST",
      body: JSON.stringify({ texts: "abc" }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the predict texts are empty", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/predict", {
      method: "POST",
      body: JSON.stringify({ texts: [] }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when a predict text is blank", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/predict", {
      method: "POST",
      body: JSON.stringify({ texts: [""] }),
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("routes GET /taxonomy/search with the query and the limit", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, entries: [] }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search?q=window&limit=5", {
      method: "GET",
    });

    expect(invoke).toHaveBeenCalledWith("taxonomy_search", { query: "window", limit: 5 });
    await expect(response.json()).resolves.toEqual({ schema_version: 1, entries: [] });
  });

  it("defaults the taxonomy limit to 20", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, entries: [] }));
    bridge(invoke);

    await ipcFetch("http://ipc.invalid/taxonomy/search?q=window", { method: "GET" });

    expect(invoke).toHaveBeenCalledWith("taxonomy_search", { query: "window", limit: 20 });
  });

  it("asks for the list form when the taxonomy search has an empty q", async () => {
    const entries = [
      { cat_id: "DOORCreak", category: "DOORS", subcategory: "Creak", cat_short: "DOORCreak" },
    ];
    const invoke = vi.fn(async () => ({ schema_version: 1, entries }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search?q=&limit=", {
      method: "GET",
    });

    expect(invoke).toHaveBeenCalledWith("taxonomy_search", { query: "", limit: 20 });
    await expect(response.json()).resolves.toEqual({ schema_version: 1, entries });
  });

  it("answers 400 when the taxonomy search omits q", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search", { method: "GET" });

    expect(response.status).toBe(400);
    await expect(response.json()).resolves.toEqual({ message: "the taxonomy search has no q" });
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the taxonomy limit is not an integer", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search?q=window&limit=2.5", {
      method: "GET",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the taxonomy limit is negative", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search?q=window&limit=-1", {
      method: "GET",
    });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the taxonomy limit is zero", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search?q=window&limit=0", {
      method: "GET",
    });

    expect(response.status).toBe(400);
    await expect(response.json()).resolves.toEqual({
      message: "the taxonomy limit must be an integer from 1 to 100",
    });
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the taxonomy limit is over the contract maximum", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search?q=window&limit=101", {
      method: "GET",
    });

    expect(response.status).toBe(400);
    await expect(response.json()).resolves.toEqual({
      message: "the taxonomy limit must be an integer from 1 to 100",
    });
    expect(invoke).not.toHaveBeenCalled();
  });

  it("defaults the taxonomy limit when the parameter is empty", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, entries: [] }));
    bridge(invoke);

    await ipcFetch("http://ipc.invalid/taxonomy/search?q=window&limit=", { method: "GET" });

    expect(invoke).toHaveBeenCalledWith("taxonomy_search", { query: "window", limit: 20 });
  });

  it("defaults the taxonomy limit when the parameter is only whitespace", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, entries: [] }));
    bridge(invoke);

    await ipcFetch("http://ipc.invalid/taxonomy/search?q=window&limit=%20", { method: "GET" });

    expect(invoke).toHaveBeenCalledWith("taxonomy_search", { query: "window", limit: 20 });
  });

  it("routes GET /taxonomy/{cat_id} with the decoded id", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, entry: {} }));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/WNDWSlam", { method: "GET" });

    expect(invoke).toHaveBeenCalledWith("taxonomy_entry", { catId: "WNDWSlam" });
    await expect(response.json()).resolves.toEqual({ schema_version: 1, entry: {} });
  });

  it("decodes an escaped space in the taxonomy cat_id", async () => {
    const invoke = vi.fn(async () => ({ schema_version: 1, entry: {} }));
    bridge(invoke);

    await ipcFetch("http://ipc.invalid/taxonomy/WNDW%20Slam", { method: "GET" });

    expect(invoke).toHaveBeenCalledWith("taxonomy_entry", { catId: "WNDW Slam" });
  });

  it("answers 400 when the taxonomy route has no cat_id", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/", { method: "GET" });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("answers 400 when the taxonomy cat_id escape is malformed", async () => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/taxonomy/%ZZ", { method: "GET" });

    expect(response.status).toBe(400);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("keeps the status kind on a rejected taxonomy entry", async () => {
    bridge(async () => {
      throw { kind: "status", message: "ttucs serve returned 404 for /taxonomy/NOSUCHID: {}" };
    });

    const error = await ipcFetch("http://ipc.invalid/taxonomy/NOSUCHID", { method: "GET" }).catch(
      (caught: unknown) => caught,
    );

    expect((error as EngineError).kind).toBe("status");
  });

  it("routes POST /pick/folder and reports a cancelled picker as null", async () => {
    const invoke = vi.fn(async () => null);
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/pick/folder", { method: "POST" });

    expect(invoke).toHaveBeenCalledWith("pick_folder");
    await expect(response.json()).resolves.toEqual({ path: null });
  });

  it("routes POST /pick/file with the chosen path", async () => {
    const invoke = vi.fn(async () => "/slates/take.wav");
    bridge(invoke);

    const response = await ipcFetch("http://ipc.invalid/pick/file", { method: "POST" });

    expect(invoke).toHaveBeenCalledWith("pick_file");
    await expect(response.json()).resolves.toEqual({ path: "/slates/take.wav" });
  });

  it("fails with the schema kind when the picker reply is not a path", async () => {
    bridge(async () => 5);

    const error = await ipcFetch("http://ipc.invalid/pick/folder", { method: "POST" }).catch(
      (caught: unknown) => caught,
    );

    expect(error).toBeInstanceOf(EngineError);
    expect((error as EngineError).kind).toBe("schema");
  });

  it("keeps the kind on a rejected picker", async () => {
    bridge(async () => {
      throw { kind: "status", message: "the dialog plugin is not installed" };
    });

    const error = await ipcFetch("http://ipc.invalid/pick/folder", { method: "POST" }).catch(
      (caught: unknown) => caught,
    );

    expect(error).toBeInstanceOf(EngineError);
    expect((error as EngineError).kind).toBe("status");
    expect((error as EngineError).message).toBe("the dialog plugin is not installed");
  });

  it("fails when the bridge is missing", async () => {
    await expect(ipcFetch("http://ipc.invalid/health", { method: "GET" })).rejects.toThrow(
      "the IPC bridge is not available",
    );
  });
});

/** The seven shell routes, with a body, the invoke arguments and a reply that matches. */
const SHELL_ROUTES = [
  {
    route: "/shutdown",
    command: "shutdown",
    body: {},
    args: {},
    reply: { schema_version: 1, ok: true },
  },
  {
    route: "/transcribe",
    command: "transcribe",
    body: { path: "/slates/take.wav" },
    args: { path: "/slates/take.wav" },
    reply: { segments: [{ start_ms: 0, end_ms: 900, text: "door" }] },
  },
  {
    route: "/transcribe/cancel",
    command: "cancel_transcribe",
    body: { path: "/slates/take.wav" },
    args: { path: "/slates/take.wav" },
    reply: { cancelled: true },
  },
  {
    route: "/rename/plan",
    command: "rename_plan",
    body: {
      directory: "/slates",
      requests: [{ from: "/slates/a.wav", to: "x.wav" }],
      allow_subfolders: true,
    },
    args: {
      directory: "/slates",
      requests: [{ from: "/slates/a.wav", to: "x.wav" }],
      allowSubfolders: true,
    },
    reply: {
      directory: "/slates",
      entries: [{ from: "/slates/a.wav", to: "/slates/x.wav", skip: null, reason: null }],
      actionable: 1,
      blocked: 0,
    },
  },
  {
    route: "/rename/apply",
    command: "rename_apply",
    body: {
      directory: "/slates",
      requests: [{ from: "/slates/a.wav", to: "x.wav" }],
      created: "2026-12-26T00:00:00Z",
    },
    args: {
      directory: "/slates",
      requests: [{ from: "/slates/a.wav", to: "x.wav" }],
      created: "2026-12-26T00:00:00Z",
      allowSubfolders: false,
    },
    reply: { renamed: 1, blocked: 0, journal: "/slates/.slate-journal.json" },
  },
  {
    route: "/rename/undo",
    command: "rename_undo",
    body: { journal: "/slates/.slate-journal.json" },
    args: { journal: "/slates/.slate-journal.json" },
    reply: { restored: 1, already_restored: 0 },
  },
  {
    route: "/export",
    command: "export_write",
    body: { path: "/slates/queue.csv", contents: "file\n" },
    args: { path: "/slates/queue.csv", contents: "file\n" },
    reply: 5,
  },
] as const;

/** Bodies the shell would fail on, with the message the route answers instead. */
const BAD_SHELL_BODIES: ReadonlyArray<readonly [string, string, string]> = [
  ["/transcribe", "not json", "the transcribe body is not JSON"],
  ["/transcribe", "{}", "the transcribe body has no path"],
  ["/transcribe", '{"path":5}', "the transcribe body has no path"],
  ["/transcribe/cancel", "not json", "the transcribe cancel body is not JSON"],
  ["/transcribe/cancel", "{}", "the transcribe cancel body has no path"],
  ["/transcribe/cancel", '{"path":5}', "the transcribe cancel body has no path"],
  ["/rename/plan", "not json", "the rename plan body is not JSON"],
  ["/rename/plan", '{"requests":[]}', "the rename plan body has no directory"],
  ["/rename/plan", '{"directory":"/slates"}', "the rename plan body has no requests"],
  ["/rename/plan", '{"directory":"/s","requests":"x"}', "the rename plan body has no requests"],
  ["/rename/apply", "not json", "the rename apply body is not JSON"],
  ["/rename/apply", '{"requests":[],"created":"t"}', "the rename apply body has no directory"],
  ["/rename/apply", '{"directory":"/slates"}', "the rename apply body has no requests"],
  ["/rename/apply", '{"directory":"/s","requests":[]}', "the rename apply body has no created"],
  ["/rename/undo", "not json", "the rename undo body is not JSON"],
  ["/rename/undo", '{"journal":"  "}', "the rename undo body has no journal"],
  ["/export", "not json", "the export body is not JSON"],
  ["/export", '{"contents":"file\\n"}', "the export body has no path"],
  ["/export", '{"path":"/slates/queue.csv","contents":""}', "the export body has no contents"],
];

/** A valid body per route, with a reply that breaks its schema. */
const BAD_SHELL_REPLIES = [
  {
    route: "/shutdown",
    body: "{}",
    reply: { schema_version: 1 },
  },
  {
    route: "/transcribe",
    body: '{"path":"/slates/take.wav"}',
    reply: { segments: [{ start_ms: -1, end_ms: 0, text: "door" }] },
  },
  {
    route: "/transcribe/cancel",
    body: '{"path":"/slates/take.wav"}',
    reply: { cancelled: "yes" },
  },
  {
    route: "/rename/plan",
    body: '{"directory":"/slates","requests":[]}',
    reply: { directory: "/slates", entries: [], actionable: 0 },
  },
  {
    route: "/rename/apply",
    body: '{"directory":"/slates","requests":[],"created":"t"}',
    reply: { renamed: 0, blocked: 0 },
  },
  { route: "/rename/undo", body: '{"journal":"/slates/j.json"}', reply: { restored: 0 } },
  { route: "/export", body: '{"path":"/slates/queue.csv","contents":"file\\n"}', reply: "12" },
] as const;

describe("ipcFetch shell routes", () => {
  it.each(SHELL_ROUTES)("routes POST $route to $command", async (route) => {
    const invoke = vi.fn(async () => route.reply);
    bridge(invoke);

    const response = await ipcFetch(`http://ipc.invalid${route.route}`, {
      method: "POST",
      body: JSON.stringify(route.body),
    });

    expect(invoke).toHaveBeenCalledWith(route.command, route.args);
    await expect(response.json()).resolves.toEqual(route.reply);
  });

  it.each(BAD_SHELL_BODIES)("answers 400 for %s with %s", async (route, body, message) => {
    const invoke = vi.fn(async () => ({}));
    bridge(invoke);

    const response = await ipcFetch(`http://ipc.invalid${route}`, { method: "POST", body });

    expect(response.status).toBe(400);
    await expect(response.json()).resolves.toEqual({ message });
    expect(invoke).not.toHaveBeenCalled();
  });

  it.each(BAD_SHELL_REPLIES)("fails with the schema kind when $route answers off-contract", async (
    { route, body, reply },
  ) => {
    bridge(async () => reply);

    const error = await ipcFetch(`http://ipc.invalid${route}`, { method: "POST", body }).catch(
      (caught: unknown) => caught,
    );

    expect(error).toBeInstanceOf(EngineError);
    expect((error as EngineError).kind).toBe("schema");
  });

  it("keeps the audio kind on a rejected transcribe", async () => {
    bridge(async () => {
      throw { kind: "audio", message: "take.wav: not a container this build reads" };
    });

    const error = await ipcFetch("http://ipc.invalid/transcribe", {
      method: "POST",
      body: JSON.stringify({ path: "/slates/take.wav" }),
    }).catch((caught: unknown) => caught);

    expect(error).toBeInstanceOf(EngineError);
    expect((error as EngineError).kind).toBe("audio");
    expect((error as EngineError).message).toBe("take.wav: not a container this build reads");
  });
});

import { afterEach, describe, expect, it, vi } from "vitest";

import { ipcFetch, isTauri } from "./ipc.ts";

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

    const response = await ipcFetch("http://ipc.invalid/taxonomy/search", { method: "GET" });

    expect(response.status).toBe(404);
  });

  it("retries the health probe while the sidecar starts", async () => {
    let calls = 0;
    bridge(async () => {
      calls += 1;
      if (calls < 3) throw { kind: "not_ready", message: "the engine is still starting" };
      return { schema_version: 1, warm: true };
    });

    const response = await ipcFetch("http://ipc.invalid/health", { method: "GET" });

    expect(calls).toBe(3);
    await expect(response.json()).resolves.toEqual({ schema_version: 1, warm: true });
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

  it("turns a rejected command into a transport failure", async () => {
    bridge(async () => {
      throw { kind: "transport", message: "the engine is still starting" };
    });

    await expect(ipcFetch("http://ipc.invalid/health", { method: "GET" })).rejects.toThrow(
      "the engine is still starting",
    );
  });

  it("fails when the bridge is missing", async () => {
    await expect(ipcFetch("http://ipc.invalid/health", { method: "GET" })).rejects.toThrow(
      "the IPC bridge is not available",
    );
  });
});

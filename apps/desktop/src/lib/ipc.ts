/**
 * The `fetch` the window uses inside Tauri.
 *
 * The engine answers on loopback with no CORS headers, so a `fetch` from the webview's own
 * origin is blocked by the browser before the request leaves. The shell already holds the
 * client and the token, so every call goes over IPC instead, and this shim presents the
 * same {@link FetchLike} shape {@link EngineClient} already accepts.
 */
import { z, type ZodType } from "zod";

import {
  EngineError,
  type Endpoint,
  type EngineErrorKind,
  type FetchLike,
} from "./engine.ts";
import {
  ExportReplySchema,
  PickReplySchema,
  RenameApplyReplySchema,
  RenamePlanReplySchema,
  RenameUndoReplySchema,
  ShutdownResponseSchema,
  TranscriptSchema,
} from "./schema.ts";

/**
 * The `cancel_transcribe` reply.
 *
 * `cancelled` is `false` when no run was in flight, which is not an error: the run may have
 * finished between the recordist's click and the call.
 */
const TranscribeCancelReplySchema = z.object({ cancelled: z.boolean() });

/**
 * The endpoint the client is constructed with inside Tauri.
 *
 * {@link ipcFetch} ignores both fields: the shell holds the real address and token, and
 * neither crosses the IPC boundary. The client still needs an {@link Endpoint}, so this
 * names the stand-in once instead of at every call site.
 */
export const IPC_ENDPOINT: Endpoint = { baseUrl: "ipc://engine", token: "" };

/** The IPC bridge Tauri injects into the window. */
interface TauriInternals {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>;
}

/** The bridge, or `undefined` when the page is not running inside Tauri. */
function internals(): TauriInternals | undefined {
  return (globalThis as { __TAURI_INTERNALS__?: TauriInternals }).__TAURI_INTERNALS__;
}

/** Whether this page is the Tauri window rather than a plain browser tab. */
export function isTauri(): boolean {
  return internals() !== undefined;
}

/** A JSON response the client can parse the same way it parses the engine's. */
function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

/** The message a rejected `invoke` carries, which is the shell's `CommandError`. */
function describe(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error) {
    return String((error as { message: unknown }).message);
  }
  return String(error);
}

/**
 * The kinds a rejected `invoke` can carry through to the UI.
 *
 * `CommandError::from(ShellError)` passes `ShellError::kind()` through unchanged, so every
 * kind `crates/slate-shell/src/error.rs` can produce belongs here, including the three the
 * shell raises for its own work: `rename` for the tagger, `export` for a failed write and
 * `transcribe` for whisper. The set is complete over {@link EngineErrorKind}, so a kind the
 * shell does not raise today keeps its name instead of collapsing to transport. A collapse
 * reads as "could not reach the engine" for a `schema_mismatch`, an `unauthorised` the
 * engine answered, or a full disk during a rename.
 */
const SHELL_KINDS: ReadonlySet<string> = new Set([
  "audio",
  "probe_unsupported",
  "cancelled",
  "internal",
  "not_ready",
  "transport",
  "not_installed",
  "startup_timeout",
  "warm_timeout",
  "unhealthy",
  "unauthorised",
  "schema_mismatch",
  "request_too_large",
  "endpoint_file",
  "status",
  "malformed",
  "too_large",
  "bad_request",
  "not_found",
  "schema",
  "rename",
  "export",
  "transcribe",
]);

/**
 * The error kind a rejected `invoke` carries.
 *
 * The shell names the failure, so the UI can branch on `probe_unsupported` or `audio` instead
 * of showing every rejection as an unreachable engine. An unknown kind is a transport failure.
 */
function kindOf(error: unknown): EngineErrorKind {
  if (typeof error === "object" && error !== null && "kind" in error) {
    const kind = (error as { kind: unknown }).kind;
    if (typeof kind === "string" && SHELL_KINDS.has(kind)) return kind as EngineErrorKind;
  }
  return "transport";
}

/** Wrap a rejected `invoke` so the client re-throws it with its kind intact. */
function failure(error: unknown): EngineError {
  return new EngineError(kindOf(error), describe(error));
}

/** Whether the shell answered that the sidecar has not finished starting. */
function isNotReady(error: unknown): boolean {
  return (
    typeof error === "object" &&
    error !== null &&
    "kind" in error &&
    (error as { kind: unknown }).kind === "not_ready"
  );
}

/**
 * Parse a JSON request body, or `undefined` when it is not a JSON object.
 *
 * An array is not a record: `JSON.parse("[1,2]")` is an object to `typeof`, and accepting it
 * would answer `/predict` with an empty `texts` list and a 200 while `/scan` and `/probe`
 * answer 400 for the same body.
 */
function bodyOf(init: RequestInit | undefined): Record<string, unknown> | undefined {
  try {
    const parsed: unknown = JSON.parse(String(init?.body ?? "{}"));
    return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Whether a body field is a non-empty list of non-blank strings.
 *
 * The shell's `parse` and `predict` commands take `Vec<String>`, so an absent field would
 * reach the engine as an empty list and a wrong element type would fail deserialisation as a
 * transport error. A blank text is refused here because it classifies to nothing and the
 * recordist sees an empty row instead of a rejected request.
 */
function isTextList(value: unknown): value is string[] {
  return (
    Array.isArray(value) &&
    value.length > 0 &&
    value.every((item) => typeof item === "string" && item.trim() !== "")
  );
}

/**
 * Whether a body field is a list of `{from, to}` string pairs.
 *
 * The shell's `rename_plan` and `rename_apply` take `Vec<RenameRequestInput>`, so a wrong
 * element type would fail deserialisation as a transport error the UI cannot explain. An
 * empty list is allowed: the shell plans nothing and reports an empty reply.
 */
function isRenameRequests(value: unknown): value is { from: string; to: string }[] {
  return (
    Array.isArray(value) &&
    value.every((item: unknown) => {
      if (typeof item !== "object" || item === null) return false;
      const request = item as { from?: unknown; to?: unknown };
      return typeof request.from === "string" && typeof request.to === "string";
    })
  );
}

/**
 * Decode one path segment, or `undefined` when the escape is malformed.
 *
 * `decodeURIComponent` throws a `URIError` for `%ZZ`, and that throw would leave
 * {@link ipcFetch} as a non-`EngineError` the UI cannot branch on.
 */
function decodeSegment(segment: string): string | undefined {
  try {
    return decodeURIComponent(segment);
  } catch {
    return undefined;
  }
}

/** How long the first health probe waits for a cold sidecar. */
const READY_TIMEOUT_MS = 30_000;

/** How often the health probe asks again while the sidecar starts. */
const READY_POLL_MS = 250;

/** The limit a taxonomy search uses when the caller names none, matching the contract. */
const DEFAULT_TAXONOMY_LIMIT = 20;

/** The largest limit the contract allows on a taxonomy search. */
const MAX_TAXONOMY_LIMIT = 100;

/** Wait one poll interval. */
function sleep(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

/**
 * Run one picker command and validate its reply.
 *
 * The shell answers the chosen path or `null`; anything else is a contract break the UI must
 * see as a schema failure rather than as a cancelled dialog.
 */
async function pick(
  bridge: TauriInternals,
  command: "pick_folder" | "pick_file",
): Promise<Response> {
  let reply: unknown;
  try {
    reply = await bridge.invoke(command);
  } catch (error) {
    throw failure(error);
  }
  const parsed = PickReplySchema.safeParse({ path: reply });
  if (!parsed.success) {
    throw new EngineError("schema", `the ${command} reply did not match the contract`);
  }
  return json(parsed.data);
}

/**
 * Run one shell command and validate its reply against the contract.
 *
 * A reply that does not match is a contract break the UI must see as a schema failure,
 * the way {@link pick} reports one, rather than as a blank panel.
 */
async function invokeChecked<T>(
  bridge: TauriInternals,
  command: string,
  args: Record<string, unknown>,
  schema: ZodType<T>,
): Promise<Response> {
  let reply: unknown;
  try {
    reply = await bridge.invoke(command, args);
  } catch (error) {
    throw failure(error);
  }
  const parsed = schema.safeParse(reply);
  if (!parsed.success) {
    throw new EngineError("schema", `the ${command} reply did not match the contract`);
  }
  return json(parsed.data);
}

/**
 * `GET /health`, retried while the sidecar is still starting.
 *
 * The window paints before the engine is warm, so the first probe legitimately arrives
 * early. Retrying here keeps the retry out of the UI, which would otherwise show a
 * permanent "engine unavailable" for a startup that is merely slow.
 */
async function health(bridge: TauriInternals): Promise<Response> {
  const deadline = Date.now() + READY_TIMEOUT_MS;
  for (;;) {
    try {
      return json(await bridge.invoke("health"));
    } catch (error) {
      if (!isNotReady(error) || Date.now() >= deadline) {
        throw failure(error);
      }
      await sleep(READY_POLL_MS);
    }
  }
}

/**
 * Route one engine call over IPC.
 *
 * Only the routes the shell exposes are answered; anything else is a 404 so a future caller
 * fails loudly instead of silently reaching the wrong place.
 */
export const ipcFetch: FetchLike = async (input, init) => {
  const bridge = internals();
  if (bridge === undefined) {
    throw new EngineError("transport", "the IPC bridge is not available");
  }
  const url = new URL(input, "http://ipc.invalid");
  const method = (init?.method ?? "GET").toUpperCase();
  if (method === "GET" && url.pathname === "/health") {
    return health(bridge);
  }
  if (method === "POST" && url.pathname === "/predict") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the predict body is not JSON" }, 400);
    }
    const texts = body["texts"];
    if (!isTextList(texts)) {
      return json({ message: "the predict body has no texts" }, 400);
    }
    try {
      const reply = await bridge.invoke("predict", {
        texts,
        topK: body["top_k"] as number | undefined,
      });
      return json(reply);
    } catch (error) {
      throw failure(error);
    }
  }
  if (method === "POST" && url.pathname === "/scan") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the scan body is not JSON" }, 400);
    }
    const root = body["root"];
    if (typeof root !== "string" || root === "") {
      return json({ message: "the scan body has no root" }, 400);
    }
    try {
      const reply = await bridge.invoke("scan_folder", {
        root,
        recursive: (body["recursive"] as boolean | undefined) ?? true,
      });
      return json(reply);
    } catch (error) {
      throw failure(error);
    }
  }
  if (method === "POST" && url.pathname === "/probe") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the probe body is not JSON" }, 400);
    }
    const path = body["path"];
    if (typeof path !== "string" || path === "") {
      return json({ message: "the probe body has no path" }, 400);
    }
    try {
      const reply = await bridge.invoke("probe_file", { path });
      return json(reply);
    } catch (error) {
      throw failure(error);
    }
  }
  if (method === "POST" && url.pathname === "/parse") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the parse body is not JSON" }, 400);
    }
    const texts = body["texts"];
    if (!isTextList(texts)) {
      return json({ message: "the parse body has no texts" }, 400);
    }
    try {
      const reply = await bridge.invoke("parse", { texts });
      return json(reply);
    } catch (error) {
      throw failure(error);
    }
  }
  // `GET /taxonomy/search?q=&limit=` is the list form the contract documents, so an empty `q`
  // is a valid request rather than a missing one. The contract marks `q` required but never
  // requires it to be non-empty, and the app asks for the list at startup to fill the
  // inspector, so refusing an empty `q` here would leave the inspector with no taxonomy. An
  // absent `q` is a different request: the contract marks the parameter required, so it is
  // refused instead of being read as the list form.
  if (method === "GET" && url.pathname === "/taxonomy/search") {
    const query = url.searchParams.get("q");
    if (query === null) {
      return json({ message: "the taxonomy search has no q" }, 400);
    }
    const raw = url.searchParams.get("limit")?.trim() ?? "";
    const limit = raw === "" ? DEFAULT_TAXONOMY_LIMIT : Number(raw);
    if (!Number.isInteger(limit) || limit < 1 || limit > MAX_TAXONOMY_LIMIT) {
      return json({ message: "the taxonomy limit must be an integer from 1 to 100" }, 400);
    }
    try {
      const reply = await bridge.invoke("taxonomy_search", { query, limit });
      return json(reply);
    } catch (error) {
      throw failure(error);
    }
  }
  if (method === "GET" && url.pathname.startsWith("/taxonomy/")) {
    const catId = decodeSegment(url.pathname.slice("/taxonomy/".length));
    if (catId === undefined) {
      return json({ message: "the taxonomy cat_id escape is malformed" }, 400);
    }
    if (catId === "") {
      return json({ message: "the taxonomy route has no cat_id" }, 400);
    }
    try {
      const reply = await bridge.invoke("taxonomy_entry", { catId });
      return json(reply);
    } catch (error) {
      throw failure(error);
    }
  }
  if (method === "POST" && url.pathname === "/shutdown") {
    return invokeChecked(bridge, "shutdown", {}, ShutdownResponseSchema);
  }
  if (method === "POST" && url.pathname === "/pick/folder") {
    return pick(bridge, "pick_folder");
  }
  if (method === "POST" && url.pathname === "/pick/file") {
    return pick(bridge, "pick_file");
  }
  if (method === "POST" && url.pathname === "/transcribe") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the transcribe body is not JSON" }, 400);
    }
    const path = body["path"];
    if (typeof path !== "string" || path === "") {
      return json({ message: "the transcribe body has no path" }, 400);
    }
    return invokeChecked(bridge, "transcribe", { path }, TranscriptSchema);
  }
  if (method === "POST" && url.pathname === "/transcribe/cancel") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the transcribe cancel body is not JSON" }, 400);
    }
    const path = body["path"];
    if (typeof path !== "string" || path === "") {
      return json({ message: "the transcribe cancel body has no path" }, 400);
    }
    return invokeChecked(bridge, "cancel_transcribe", { path }, TranscribeCancelReplySchema);
  }
  if (method === "POST" && url.pathname === "/rename/plan") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the rename plan body is not JSON" }, 400);
    }
    const directory = body["directory"];
    if (typeof directory !== "string" || directory === "") {
      return json({ message: "the rename plan body has no directory" }, 400);
    }
    const requests = body["requests"];
    if (!isRenameRequests(requests)) {
      return json({ message: "the rename plan body has no requests" }, 400);
    }
    return invokeChecked(
      bridge,
      "rename_plan",
      {
        directory,
        requests,
        allowSubfolders: (body["allow_subfolders"] as boolean | undefined) ?? false,
      },
      RenamePlanReplySchema,
    );
  }
  if (method === "POST" && url.pathname === "/rename/apply") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the rename apply body is not JSON" }, 400);
    }
    const directory = body["directory"];
    if (typeof directory !== "string" || directory === "") {
      return json({ message: "the rename apply body has no directory" }, 400);
    }
    const requests = body["requests"];
    if (!isRenameRequests(requests)) {
      return json({ message: "the rename apply body has no requests" }, 400);
    }
    const created = body["created"];
    if (typeof created !== "string") {
      return json({ message: "the rename apply body has no created" }, 400);
    }
    return invokeChecked(
      bridge,
      "rename_apply",
      {
        directory,
        requests,
        created,
        allowSubfolders: (body["allow_subfolders"] as boolean | undefined) ?? false,
      },
      RenameApplyReplySchema,
    );
  }
  if (method === "POST" && url.pathname === "/rename/undo") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the rename undo body is not JSON" }, 400);
    }
    const journal = body["journal"];
    if (typeof journal !== "string" || journal.trim() === "") {
      return json({ message: "the rename undo body has no journal" }, 400);
    }
    return invokeChecked(bridge, "rename_undo", { journal }, RenameUndoReplySchema);
  }
  if (method === "POST" && url.pathname === "/export") {
    const body = bodyOf(init);
    if (body === undefined) {
      return json({ message: "the export body is not JSON" }, 400);
    }
    const path = body["path"];
    if (typeof path !== "string" || path === "") {
      return json({ message: "the export body has no path" }, 400);
    }
    const contents = body["contents"];
    if (typeof contents !== "string" || contents === "") {
      return json({ message: "the export body has no contents" }, 400);
    }
    return invokeChecked(bridge, "export_write", { path, contents }, ExportReplySchema);
  }
  return json({ message: `no IPC route for ${method} ${url.pathname}` }, 404);
};

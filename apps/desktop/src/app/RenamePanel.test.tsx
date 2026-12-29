import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  RenamePanel,
  NO_FOLDER,
  SPANS_FOLDERS,
  applyRenamesOverIpc,
  planRenamesOverIpc,
  undoRenamesOverIpc,
} from "./RenamePanel.tsx";
import { ipcFetch } from "../lib/ipc.ts";
import { DEFAULT_SETTINGS, type Settings } from "../lib/settings.ts";
import {
  memoryStorage,
  saveSettings,
  type SettingsStorage,
} from "../lib/settings-store.ts";
import type { ReviewRow } from "../lib/queue.ts";
import type {
  Prediction,
  RenameApplyReply,
  RenamePlanEntry,
  RenamePlanReply,
  RenameUndoReply,
} from "../lib/schema.ts";
import {
  PARTIAL_FAILURE,
  UNDO_BLOCKED,
  WOULD_OVERWRITE,
  type RenameApplyRequest,
  type RenamePlanRequest,
  type RenamePlanner,
} from "../lib/rename.ts";

const holder = vi.hoisted(() => ({
  realIpcFetch: null as null | typeof import("../lib/ipc.ts").ipcFetch,
}));

vi.mock("../lib/ipc.ts", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/ipc.ts")>();
  holder.realIpcFetch = actual.ipcFetch;
  return { ...actual, ipcFetch: vi.fn(actual.ipcFetch) };
});

function prediction(overrides: Partial<Prediction> = {}): Prediction {
  return {
    cat_id: "DOORCreak",
    category: "DOORS",
    subcategory: "Creak",
    cat_short: "DOORCreak",
    category_full: "Doors",
    confidence: 0.5,
    decision: "confident",
    fx_name: "Wooden Door Creak Slow",
    filename: "DOORCreak_Wooden Door Creak Slow_NONE_NONE",
    ...overrides,
  };
}

function row(overrides: Partial<ReviewRow> = {}): ReviewRow {
  return {
    id: "/slates/take-01.wav",
    fileName: "take-01.wav",
    transcript: "door creak",
    slate: null,
    prediction: prediction(),
    override: null,
    status: "ready",
    error: null,
    durationSeconds: null,
    ...overrides,
  };
}

function storageWith(settings: Partial<Settings> = {}): SettingsStorage {
  const storage = memoryStorage();
  saveSettings(storage, { ...DEFAULT_SETTINGS, ...settings });
  return storage;
}

function entry(overrides: Partial<RenamePlanEntry> = {}): RenamePlanEntry {
  return {
    from: "/slates/take-01.wav",
    to: "/slates/DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
    skip: null,
    reason: null,
    ...overrides,
  };
}

function reply(entries: readonly RenamePlanEntry[]): RenamePlanReply {
  const blocked = entries.filter((candidate) => candidate.skip !== null).length;
  return {
    directory: "/slates",
    entries: [...entries],
    actionable: entries.length - blocked,
    blocked,
  };
}

/** A planner that answers `plan` and records every request it was given. */
function recording(plan: RenamePlanReply) {
  return vi.fn(async (_request: RenamePlanRequest) => plan);
}

/**
 * A planner that answers one actionable entry per request.
 *
 * The counts then follow the preview, so a test that excludes a row sees the apply label
 * change with it. The reply's `to` is the joined path, which differs from the bare name the
 * preview holds, so a body built from the reply cannot pass as one built from the preview.
 */
function echoing() {
  return vi.fn(async (request: RenamePlanRequest) =>
    reply(
      request.requests.map((candidate) =>
        entry({ from: candidate.from, to: `/slates/${candidate.to}` }),
      ),
    ),
  );
}

/** Install a stub IPC bridge on the global the window would carry. */
function bridge(invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>) {
  (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
}

/** A promise a test settles by hand, so two replies can land out of order. */
function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void } {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}

afterEach(() => {
  delete (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.mocked(ipcFetch).mockReset();
  if (holder.realIpcFetch !== null) {
    vi.mocked(ipcFetch).mockImplementation(holder.realIpcFetch);
  }
});

const CREATOR = "ThickAsThieves";
const SOURCE = "MKH416";

/** Wait for the plan reply to land, so no state update escapes the test. */
async function settled(): Promise<void> {
  await screen.findByText(/^\d+ ready, \d+ blocked$/, { selector: "p" });
}

/**
 * The panel's live region.
 *
 * It carries `aria-live` and `aria-atomic` rather than `role="status"`, because the app
 * status bar owns that role and a second match would make `getByRole("status")` ambiguous.
 * Every match is counted, so a second region that carries both attributes fails here rather
 * than passing on whichever one the document lists first.
 */
function liveRegion(): HTMLElement {
  const regions = document.querySelectorAll<HTMLElement>(
    '[aria-live="polite"][aria-atomic="true"]',
  );
  const region = regions.length === 1 ? regions.item(0) : null;
  if (region === null) {
    throw new Error(`the rename panel has ${regions.length} live regions, not 1`);
  }
  return region;
}

describe("RenamePanel", () => {
  it("is a region named Rename preview", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(screen.getByRole("region", { name: "Rename preview" })).toBeInTheDocument();
    await settled();
  });

  it("shows the old name and the new name", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(screen.getByText("take-01.wav", { selector: "p" })).toBeInTheDocument();
    expect(
      await screen.findByDisplayValue(
        "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
      ),
    ).toBeInTheDocument();
  });

  it("marks the changed part of the new name", async () => {
    render(
      <RenamePanel
        rows={[row({ fileName: "DOORCreak_Old_NONE_NONE.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(
      screen.getByText("Wooden Door Creak Slow_ThickAsThieves_MKH416", { selector: "mark" }),
    ).toBeInTheDocument();
    await settled();
  });

  it("shows a skip reason and a text label beside a blocked row", async () => {
    const blocked = entry({
      skip: "collision_with_existing",
      reason: "/slates/DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav already exists",
    });
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([blocked]))}
      />,
    );

    expect(await screen.findByText("Blocked")).toBeInTheDocument();
    expect(
      screen.getByText(
        "/slates/DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav already exists",
        { selector: "span.rename__reason" },
      ),
    ).toBeInTheDocument();
  });

  it("falls back to the skip identifier when the plan gives no reason", async () => {
    const blocked = entry({ skip: "too_long", reason: null });
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([blocked]))}
      />,
    );

    expect(await screen.findByText("Blocked")).toBeInTheDocument();
    expect(
      screen.getByText("too_long", { selector: "span.rename__reason" }),
    ).toBeInTheDocument();
  });

  it("marks only a row that carries a skip as blocked", async () => {
    const blocked = entry({
      from: "/slates/take-02.wav",
      to: "/slates/take-02_NONE_NONE.wav",
      skip: "too_long",
      reason: "name is 300 bytes, over the limit",
    });
    render(
      <RenamePanel
        rows={[row(), row({ id: "/slates/take-02.wav", fileName: "take-02.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry(), blocked]))}
      />,
    );

    expect(await screen.findByText("Blocked")).toBeInTheDocument();
    expect(screen.getAllByText("Blocked")).toHaveLength(1);
    expect(
      screen.getByRole("checkbox", { name: "Include take-01.wav" }).closest("li"),
    ).not.toHaveClass("rename__row--blocked");
    expect(screen.getByRole("checkbox", { name: "Include take-02.wav" }).closest("li")).toHaveClass(
      "rename__row--blocked",
    );
  });

  it("shows the actionable and blocked counts", async () => {
    const blocked = entry({ skip: "too_long", reason: "name is 300 bytes, over the limit" });
    render(
      <RenamePanel
        rows={[row(), row({ id: "/slates/take-02.wav", fileName: "take-02.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(
          reply([entry(), { ...blocked, from: "/slates/take-02.wav" }]),
        )}
      />,
    );

    expect(
      await screen.findByText("1 ready, 1 blocked", { selector: "p" }),
    ).toBeInTheDocument();
    expect(screen.getByText("Name is too long")).toBeInTheDocument();
  });

  it("calls rename_plan once with the settings-derived body", async () => {
    const plan = recording(reply([entry()]));
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );

    await waitFor(() => expect(plan).toHaveBeenCalledTimes(1));
    expect(plan).toHaveBeenCalledWith({
      directory: "/slates",
      requests: [
        {
          from: "/slates/take-01.wav",
          to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
        },
      ],
      allow_subfolders: false,
    });
  });

  it("carries the creator and source from settingsAccess", async () => {
    const plan = recording(reply([entry()]));
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: "FieldUnit", defaultSource: "ZoomF6" })}
        plan={plan}
      />,
    );

    await waitFor(() => expect(plan).toHaveBeenCalledTimes(1));
    expect(plan.mock.calls[0]?.[0].requests[0]?.to).toBe(
      "DOORCreak_Wooden Door Creak Slow_FieldUnit_ZoomF6.wav",
    );
  });

  it("revalidates an edited name", async () => {
    const user = userEvent.setup();
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    const input = screen.getByRole("textbox", { name: "New name for take-01.wav" });
    await user.clear(input);
    await user.type(input, "a:b");

    expect(
      await screen.findByText('A file name cannot contain \\ / : * ? " < > |.'),
    ).toBeInTheDocument();
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAccessibleDescription('A file name cannot contain \\ / : * ? " < > |.');
  });

  it("plans the edited name", async () => {
    const user = userEvent.setup();
    const plan = recording(reply([entry()]));
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(1));

    const input = screen.getByRole("textbox", { name: "New name for take-01.wav" });
    await user.clear(input);
    await user.type(input, "DOORCreak_Short_NONE_NONE");

    await waitFor(() =>
      expect(plan).toHaveBeenLastCalledWith(
        expect.objectContaining({
          requests: [{ from: "/slates/take-01.wav", to: "DOORCreak_Short_NONE_NONE" }],
        }),
      ),
    );
  });

  it("drops an excluded row from the plan", async () => {
    const user = userEvent.setup();
    const plan = recording(
      reply([entry(), entry({ from: "/slates/take-02.wav", to: "/slates/b_NONE_NONE" })]),
    );
    render(
      <RenamePanel
        rows={[row(), row({ id: "/slates/take-02.wav", fileName: "take-02.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(1));

    await user.click(screen.getByRole("checkbox", { name: "Include take-02.wav" }));

    await waitFor(() =>
      expect(plan).toHaveBeenLastCalledWith(
        expect.objectContaining({
          requests: [
            {
              from: "/slates/take-01.wav",
              to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
            },
          ],
        }),
      ),
    );
  });

  it("shows the error state when the plan call rejects", async () => {
    const plan = vi.fn(async () => {
      throw new Error("the rename plan body has no directory");
    });
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The rename plan failed: the rename plan body has no directory",
    );
  });

  it("shows the error state when the plan call throws before it returns a promise", async () => {
    const plan = vi.fn((_request: RenamePlanRequest): Promise<RenamePlanReply> => {
      throw new Error("the planner is not ready");
    });
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The rename plan failed: the planner is not ready",
    );
  });

  it("plans again when the retry button is pressed after a failure", async () => {
    const user = userEvent.setup();
    const plan = vi
      .fn<(request: RenamePlanRequest) => Promise<RenamePlanReply>>()
      .mockRejectedValueOnce(new Error("the sidecar is not ready"))
      .mockResolvedValueOnce(reply([entry()]));
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The rename plan failed: the sidecar is not ready",
    );

    await user.click(screen.getByRole("button", { name: "Try again" }));

    expect(await screen.findByText("1 ready, 0 blocked", { selector: "p" })).toBeInTheDocument();
    expect(plan).toHaveBeenCalledTimes(2);
  });

  it("announces that the plan is running", async () => {
    const pending = deferred<RenamePlanReply>();
    const plan = vi.fn(() => pending.promise);
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );

    await waitFor(() => expect(liveRegion()).toHaveTextContent("Planning"));
    expect(screen.queryByRole("status")).toBeNull();
    // ARIA 1.2 defers a live-region announcement while an ancestor is busy, so the region
    // must sit outside the busy subtree or the announcement window is suppressed.
    expect(liveRegion().closest("[aria-busy]")).toBeNull();

    await act(async () => {
      pending.resolve(reply([entry()]));
      await Promise.resolve();
    });
    await settled();
    expect(liveRegion()).toBeEmptyDOMElement();
  });

  it("fails when a second region carries both live attributes", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );
    await settled();
    const second = document.createElement("p");
    second.setAttribute("aria-live", "polite");
    second.setAttribute("aria-atomic", "true");
    screen.getByRole("region", { name: "Rename preview" }).append(second);

    expect(() => liveRegion()).toThrow("the rename panel has 2 live regions, not 1");
  });

  it("does not plan again when the request body is unchanged", async () => {
    const storage = storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE });
    const plan = recording(reply([entry()]));
    const { rerender } = render(<RenamePanel rows={[row()]} storage={storage} plan={plan} />);
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(1));

    rerender(<RenamePanel rows={[row()]} storage={storage} plan={plan} />);

    expect(plan).toHaveBeenCalledTimes(1);
  });

  it("shows an empty state when there are no rows", () => {
    const plan = recording(reply([]));
    render(<RenamePanel rows={[]} storage={storageWith()} plan={plan} />);

    expect(screen.getByText("No rows have a prediction yet.")).toBeInTheDocument();
    expect(plan).not.toHaveBeenCalled();
  });

  it("says how many rows have no prediction", async () => {
    render(
      <RenamePanel
        rows={[row(), row({ id: "/slates/take-02.wav", prediction: null })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(screen.getByText("1 row has no prediction yet and is not listed.")).toBeInTheDocument();
    await settled();
  });

  it("says how many rows have no prediction in the plural", async () => {
    render(
      <RenamePanel
        rows={[
          row(),
          row({ id: "/slates/take-02.wav", fileName: "take-02.wav", prediction: null }),
          row({ id: "/slates/take-03.wav", fileName: "take-03.wav", prediction: null }),
        ]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(
      screen.getByText("2 rows have no prediction yet and are not listed."),
    ).toBeInTheDocument();
    await settled();
  });

  it("plans a second folder once every row in it is excluded", async () => {
    const user = userEvent.setup();
    const plan = recording(reply([entry()]));
    render(
      <RenamePanel
        rows={[row(), row({ id: "/other/take-02.wav", fileName: "take-02.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );
    expect(plan).not.toHaveBeenCalled();

    await user.click(screen.getByRole("checkbox", { name: "Include take-02.wav" }));

    await waitFor(() =>
      expect(plan).toHaveBeenCalledWith({
        directory: "/slates",
        requests: [
          {
            from: "/slates/take-01.wav",
            to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
          },
        ],
        allow_subfolders: false,
      }),
    );
  });

  it("says when no rows are included", async () => {
    const user = userEvent.setup();
    const plan = recording(reply([entry()]));
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(1));

    await user.click(screen.getByRole("checkbox", { name: "Include take-01.wav" }));

    expect(screen.getByText("No rows are included.")).toBeInTheDocument();
    expect(plan).toHaveBeenCalledTimes(1);
  });

  it("refuses a queue that spans two folders", () => {
    const plan = recording(reply([entry()]));
    render(
      <RenamePanel
        rows={[row(), row({ id: "/other/take-02.wav", fileName: "take-02.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(SPANS_FOLDERS);
    expect(plan).not.toHaveBeenCalled();
  });

  it("says when the rows name no folder", () => {
    const plan = recording(reply([entry()]));
    render(
      <RenamePanel
        rows={[row({ id: "take-01.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(NO_FOLDER);
    expect(screen.queryByText(SPANS_FOLDERS)).not.toBeInTheDocument();
    expect(plan).not.toHaveBeenCalled();
  });

  it("offers an apply control once the plan is ready", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    await settled();
    expect(screen.getByRole("button", { name: "Apply 1 rename" })).toBeEnabled();
  });

  it("describes the apply control with the counts", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    await settled();
    expect(screen.getByRole("button", { name: "Apply 1 rename" })).toHaveAccessibleDescription(
      "1 ready, 0 blocked",
    );
  });

  it("says the preview is a dry run", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(screen.getByText("Dry run: nothing is renamed.")).toBeInTheDocument();
    await settled();
  });

  it("renders the second reply when the first lands last", async () => {
    const user = userEvent.setup();
    const first = deferred<RenamePlanReply>();
    const second = deferred<RenamePlanReply>();
    const plan = vi.fn<(request: RenamePlanRequest) => Promise<RenamePlanReply>>();
    plan.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
      />,
    );
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(1));

    const input = screen.getByRole("textbox", { name: "New name for take-01.wav" });
    await user.clear(input);
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(2));
    expect(document.querySelector("ul.rename__rows")).toHaveAttribute("aria-busy", "true");

    await act(async () => {
      second.resolve(reply([entry()]));
      await Promise.resolve();
    });
    await act(async () => {
      first.resolve(reply([entry({ skip: "too_long", reason: "name is 300 bytes" })]));
      await Promise.resolve();
    });

    expect(screen.getByText("1 ready, 0 blocked")).toBeInTheDocument();
    expect(screen.queryByText("0 ready, 1 blocked")).not.toBeInTheDocument();
  });
});

describe("planRenamesOverIpc", () => {
  const request: RenamePlanRequest = {
    directory: "/slates",
    requests: [{ from: "/slates/take-01.wav", to: "DOORCreak_x_NONE_NONE.wav" }],
    allow_subfolders: false,
  };

  it("posts the request to the rename plan route and returns the reply", async () => {
    const invoke = vi.fn(async () => reply([entry()]));
    bridge(invoke);

    const planned = await planRenamesOverIpc(request);

    expect(planned).toEqual(reply([entry()]));
    expect(vi.mocked(ipcFetch)).toHaveBeenCalledWith(
      "ipc://engine/rename/plan",
      expect.objectContaining({ method: "POST", body: JSON.stringify(request) }),
    );
    expect(invoke).toHaveBeenCalledWith("rename_plan", {
      directory: "/slates",
      requests: request.requests,
      allowSubfolders: false,
    });
  });

  it("reports the message a refused call carries", async () => {
    const invoke = vi.fn(async () => reply([entry()]));
    bridge(invoke);

    await expect(planRenamesOverIpc({ ...request, directory: "" })).rejects.toThrow(
      "the rename plan body has no directory",
    );
    expect(invoke).not.toHaveBeenCalled();
  });

  it("names the status when a refused call carries no message", async () => {
    vi.mocked(ipcFetch).mockResolvedValueOnce(
      new Response(JSON.stringify({ message: 42 }), { status: 503 }),
    );

    await expect(planRenamesOverIpc(request)).rejects.toThrow("rename_plan returned 503");
  });

  it("reports a reply that does not match the contract as a schema failure", async () => {
    bridge(vi.fn(async () => ({ directory: "/slates" })));

    await expect(planRenamesOverIpc(request)).rejects.toMatchObject({ kind: "schema" });
  });
});

describe("RenamePanel apply", () => {
  const CREATED = "2026-12-28T10:00:00Z";

  /** A clock the test controls, so the `created` stamp is fixed. */
  function clock(): Date {
    return new Date(CREATED);
  }

  /** An applier that answers `outcome` and records every request it was given. */
  function applier(outcome: RenameApplyReply) {
    return vi.fn(async (_request: RenameApplyRequest) => outcome);
  }

  /** An undoer that answers each outcome in turn. */
  function undoer(...outcomes: RenameUndoReply[]) {
    const undo = vi.fn<(journal: string) => Promise<RenameUndoReply>>();
    for (const outcome of outcomes) {
      undo.mockResolvedValueOnce(outcome);
    }
    return undo;
  }

  function applied(overrides: Partial<RenameApplyReply> = {}): RenameApplyReply {
    return {
      renamed: 1,
      blocked: 0,
      journal: "/slates/slate-undo-2026-12-28T10-00-00Z.json",
      ...overrides,
    };
  }

  function undone(overrides: Partial<RenameUndoReply> = {}): RenameUndoReply {
    return { restored: 1, already_restored: 0, ...overrides };
  }

  /** Render the panel with a fixed clock and the injected apply and undo calls. */
  function renderPanel(options: {
    readonly rows?: readonly ReviewRow[];
    readonly plan?: RenamePlanReply;
    readonly planCall?: RenamePlanner;
    readonly apply?: ReturnType<typeof applier>;
    readonly undo?: ReturnType<typeof undoer>;
  }) {
    return render(
      <RenamePanel
        rows={options.rows ?? [row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={options.planCall ?? recording(options.plan ?? reply([entry()]))}
        apply={options.apply ?? applier(applied())}
        undo={options.undo ?? undoer(undone())}
        now={clock}
      />,
    );
  }

  it("sends the included rows, the created stamp and the subfolder flag", async () => {
    const user = userEvent.setup();
    const apply = applier(applied());
    renderPanel({ apply });
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    await waitFor(() => expect(apply).toHaveBeenCalledTimes(1));
    expect(apply).toHaveBeenCalledWith({
      directory: "/slates",
      requests: [
        {
          from: "/slates/take-01.wav",
          to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416.wav",
        },
      ],
      created: CREATED,
      allow_subfolders: false,
    });
  });

  it("disables apply while nothing is actionable", async () => {
    const blocked = entry({ skip: "too_long", reason: "name is 300 bytes, over the limit" });
    renderPanel({ plan: reply([blocked]) });

    expect(await screen.findByRole("button", { name: "Apply 0 renames" })).toBeDisabled();
  });

  it("disables apply while the plan is in flight", async () => {
    const pending = deferred<RenamePlanReply>();
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={vi.fn(() => pending.promise)}
        apply={applier(applied())}
        undo={undoer(undone())}
        now={clock}
      />,
    );

    expect(await screen.findByRole("button", { name: "Apply 1 rename" })).toBeDisabled();

    await act(async () => {
      pending.resolve(reply([entry()]));
      await Promise.resolve();
    });
    await settled();
    expect(screen.getByRole("button", { name: "Apply 1 rename" })).toBeEnabled();
  });

  it("disables apply while it is applying", async () => {
    const user = userEvent.setup();
    const pending = deferred<RenameApplyReply>();
    renderPanel({ apply: vi.fn(() => pending.promise) });
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    expect(screen.getByRole("button", { name: "Apply 1 rename" })).toBeDisabled();
    expect(liveRegion()).toHaveTextContent("Applying");

    await act(async () => {
      pending.resolve(applied());
      await Promise.resolve();
    });
    expect(await screen.findByText("Renamed 1 file.")).toBeInTheDocument();
  });

  it("reports how many were renamed and how many were blocked", async () => {
    const user = userEvent.setup();
    const blocked = entry({
      from: "/slates/take-02.wav",
      to: "/slates/take-02_NONE_NONE.wav",
      skip: "collision_with_existing",
      reason: "/slates/take-02_NONE_NONE.wav already exists",
    });
    const unreasoned = entry({
      from: "/slates/take-03.wav",
      to: "/slates/take-03_NONE_NONE.wav",
      skip: "too_long",
      reason: null,
    });
    renderPanel({
      rows: [
        row(),
        row({ id: "/slates/take-02.wav", fileName: "take-02.wav" }),
        row({ id: "/slates/take-03.wav", fileName: "take-03.wav" }),
      ],
      plan: reply([entry(), blocked, unreasoned]),
      apply: applier(applied({ blocked: 2 })),
    });
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    expect(await screen.findByText("Renamed 1 file, 2 blocked.")).toBeInTheDocument();
    expect(screen.getByText("take-02.wav", { selector: "span.rename__result-name" })).toBeVisible();
    expect(
      screen.getByText("/slates/take-02_NONE_NONE.wav already exists", {
        selector: "span.rename__result-reason",
      }),
    ).toBeVisible();
    expect(screen.getByText("too_long", { selector: "span.rename__result-reason" })).toBeVisible();
  });

  it("reports a partial failure as partial", async () => {
    const user = userEvent.setup();
    const apply = vi.fn(async (_request: RenameApplyRequest): Promise<RenameApplyReply> => {
      throw new Error("the disk is full");
    });
    renderPanel({ apply });
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("The rename stopped partway: the disk is full");
    expect(alert).toHaveTextContent(PARTIAL_FAILURE);
    expect(screen.queryByText(/^Renamed /)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
  });

  it("renders a refused overwrite as its own sentence", async () => {
    const user = userEvent.setup();
    const apply = vi.fn(async (_request: RenameApplyRequest): Promise<RenameApplyReply> => {
      throw new Error("/slates/x.wav already exists; refusing to overwrite");
    });
    renderPanel({ apply });
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(WOULD_OVERWRITE);
  });

  it("offers no undo when nothing was renamed", async () => {
    const user = userEvent.setup();
    renderPanel({ apply: applier(applied({ renamed: 0, blocked: 1, journal: "" })) });
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    expect(await screen.findByText("Renamed 0 files, 1 blocked.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
  });

  it("undoes with the journal and shows the counts", async () => {
    const user = userEvent.setup();
    const undo = undoer(undone({ restored: 2, already_restored: 0 }));
    renderPanel({ apply: applier(applied({ renamed: 2 })), undo });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    await user.click(await screen.findByRole("button", { name: "Undo" }));

    await waitFor(() => expect(undo).toHaveBeenCalledTimes(1));
    expect(undo).toHaveBeenCalledWith("/slates/slate-undo-2026-12-28T10-00-00Z.json");
    expect(await screen.findByText("Restored 2 names.")).toBeInTheDocument();
  });

  it("undoes twice safely and says nothing was left to restore", async () => {
    const user = userEvent.setup();
    const undo = undoer(undone(), undone({ restored: 0, already_restored: 1 }));
    renderPanel({ undo });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));
    await user.click(await screen.findByRole("button", { name: "Undo" }));
    await screen.findByText("Restored 1 name.");

    await user.click(screen.getByRole("button", { name: "Undo" }));

    expect(await screen.findByText("Nothing to restore: 1 name was already back.")).toBeVisible();
    expect(undo).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("renders a blocked undo as its own sentence", async () => {
    const user = userEvent.setup();
    const undo = vi.fn(async (_journal: string): Promise<RenameUndoReply> => {
      throw new Error("cannot restore /slates/a.wav: it already exists");
    });
    renderPanel({ undo });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    await user.click(await screen.findByRole("button", { name: "Undo" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(UNDO_BLOCKED);
  });

  it("carries the subfolder opt-in into the plan and the apply", async () => {
    const user = userEvent.setup();
    const plan = recording(reply([entry()]));
    const apply = applier(applied());
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={plan}
        apply={apply}
        undo={undoer(undone())}
        now={clock}
      />,
    );
    await settled();
    expect(plan.mock.calls[0]?.[0].allow_subfolders).toBe(false);

    await user.click(
      screen.getByRole("checkbox", { name: "Allow names that contain a folder" }),
    );

    await waitFor(() =>
      expect(plan).toHaveBeenLastCalledWith(expect.objectContaining({ allow_subfolders: true })),
    );
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    await waitFor(() => expect(apply).toHaveBeenCalledTimes(1));
    expect(apply.mock.calls[0]?.[0].allow_subfolders).toBe(true);
  });

  it("plans again when try again is pressed after a failed apply", async () => {
    const user = userEvent.setup();
    const plan = recording(reply([entry()]));
    const apply = vi.fn(async (_request: RenameApplyRequest): Promise<RenameApplyReply> => {
      throw new Error("the disk is full");
    });
    renderPanel({ apply, planCall: plan });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The rename stopped partway: the disk is full",
    );

    await user.click(screen.getByRole("button", { name: "Try again" }));

    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
    expect(await screen.findByRole("button", { name: "Apply 1 rename" })).toBeEnabled();
    expect(plan).toHaveBeenCalledTimes(2);
  });

  it("plans again when plan again is pressed after an apply", async () => {
    const user = userEvent.setup();
    const plan = recording(reply([entry()]));
    renderPanel({ planCall: plan });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));
    await screen.findByText("Renamed 1 file.");

    await user.click(screen.getByRole("button", { name: "Plan again" }));

    await waitFor(() => expect(screen.queryByText("Renamed 1 file.")).not.toBeInTheDocument());
    expect(await screen.findByRole("button", { name: "Apply 1 rename" })).toBeEnabled();
    expect(plan).toHaveBeenCalledTimes(2);
  });

  it("keeps the blocked list the apply was planned with", async () => {
    const user = userEvent.setup();
    const blocked = entry({
      from: "/slates/take-02.wav",
      to: "/slates/take-02_NONE_NONE.wav",
      skip: "collision_with_existing",
      reason: "/slates/take-02_NONE_NONE.wav already exists",
    });
    const plan = vi
      .fn<(request: RenamePlanRequest) => Promise<RenamePlanReply>>()
      .mockResolvedValueOnce(reply([entry(), blocked]))
      .mockResolvedValue(reply([entry()]));
    renderPanel({
      rows: [row(), row({ id: "/slates/take-02.wav", fileName: "take-02.wav" })],
      apply: applier(applied({ blocked: 1 })),
      planCall: plan,
    });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));
    expect(await screen.findByText("Blocked in the preview")).toBeVisible();

    const input = screen.getByRole("textbox", { name: "New name for take-01.wav" });
    await user.clear(input);
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(2));

    expect(screen.getByText("Blocked in the preview")).toBeVisible();
    expect(screen.getByText("take-02.wav", { selector: "span.rename__result-name" })).toBeVisible();
  });

  it("sends the edited name and drops the unticked row", async () => {
    const user = userEvent.setup();
    const apply = applier(applied());
    renderPanel({
      rows: [row(), row({ id: "/slates/take-02.wav", fileName: "take-02.wav" })],
      planCall: echoing(),
      apply,
    });
    await settled();
    const input = screen.getByRole("textbox", { name: "New name for take-01.wav" });
    await user.clear(input);
    await user.type(input, "DOORCreak_Short_NONE_NONE.wav");
    await user.click(screen.getByRole("checkbox", { name: "Include take-02.wav" }));
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    await waitFor(() => expect(apply).toHaveBeenCalledTimes(1));
    expect(apply.mock.calls[0]?.[0].requests).toEqual([
      { from: "/slates/take-01.wav", to: "DOORCreak_Short_NONE_NONE.wav" },
    ]);
  });

  it("says how many rows were blocked at apply time", async () => {
    const user = userEvent.setup();
    const blocked = entry({
      from: "/slates/take-02.wav",
      to: "/slates/take-02_NONE_NONE.wav",
      skip: "too_long",
      reason: "name is 300 bytes, over the limit",
    });
    renderPanel({
      rows: [row(), row({ id: "/slates/take-02.wav", fileName: "take-02.wav" })],
      plan: reply([entry(), blocked]),
      apply: applier(applied({ blocked: 2 })),
    });
    await settled();

    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    expect(
      await screen.findByText("1 more row was blocked at apply time."),
    ).toBeInTheDocument();
  });

  it("disables undo and announces undoing while the undo is in flight", async () => {
    const user = userEvent.setup();
    const pending = deferred<RenameUndoReply>();
    renderPanel({ undo: vi.fn(() => pending.promise) });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));

    await user.click(await screen.findByRole("button", { name: "Undo" }));

    expect(screen.getByRole("button", { name: "Undo" })).toBeDisabled();
    expect(liveRegion()).toHaveTextContent("Undoing");

    await act(async () => {
      pending.resolve(undone());
      await Promise.resolve();
    });
    expect(await screen.findByText("Restored 1 name.")).toBeInTheDocument();
  });

  it("drops a stale undo reply when a new plan is made", async () => {
    const user = userEvent.setup();
    const pending = deferred<RenameUndoReply>();
    const plan = recording(reply([entry()]));
    renderPanel({ planCall: plan, undo: vi.fn(() => pending.promise) });
    await settled();
    await user.click(screen.getByRole("button", { name: "Apply 1 rename" }));
    await user.click(await screen.findByRole("button", { name: "Undo" }));
    expect(liveRegion()).toHaveTextContent("Undoing");

    await user.click(screen.getByRole("button", { name: "Plan again" }));
    await waitFor(() => expect(plan).toHaveBeenCalledTimes(2));

    await act(async () => {
      pending.resolve(undone());
      await Promise.resolve();
    });

    expect(screen.queryByText("Restored 1 name.")).not.toBeInTheDocument();
  });
});

describe("applyRenamesOverIpc", () => {
  const request: RenameApplyRequest = {
    directory: "/slates",
    requests: [{ from: "/slates/take-01.wav", to: "DOORCreak_x_NONE_NONE.wav" }],
    created: "2026-12-28T10:00:00Z",
    allow_subfolders: false,
  };

  it("posts the request to the rename apply route and returns the reply", async () => {
    const invoke = vi.fn(async () => ({ renamed: 1, blocked: 0, journal: "/slates/j.json" }));
    bridge(invoke);

    const outcome = await applyRenamesOverIpc(request);

    expect(outcome).toEqual({ renamed: 1, blocked: 0, journal: "/slates/j.json" });
    expect(vi.mocked(ipcFetch)).toHaveBeenCalledWith(
      "ipc://engine/rename/apply",
      expect.objectContaining({ method: "POST", body: JSON.stringify(request) }),
    );
    expect(invoke).toHaveBeenCalledWith("rename_apply", {
      directory: "/slates",
      requests: request.requests,
      created: "2026-12-28T10:00:00Z",
      allowSubfolders: false,
    });
  });

  it("reports the message a refused call carries", async () => {
    bridge(vi.fn(async () => ({ renamed: 0, blocked: 0, journal: "" })));

    await expect(
      applyRenamesOverIpc({ ...request, created: undefined as unknown as string }),
    ).rejects.toThrow("the rename apply body has no created");
  });

  it("reports a reply that does not match the contract as a schema failure", async () => {
    bridge(vi.fn(async () => ({ renamed: 1 })));

    await expect(applyRenamesOverIpc(request)).rejects.toMatchObject({ kind: "schema" });
  });

  it("names the status when a refused call carries no message", async () => {
    vi.mocked(ipcFetch).mockResolvedValueOnce(
      new Response(JSON.stringify({ message: 42 }), { status: 503 }),
    );

    await expect(applyRenamesOverIpc(request)).rejects.toThrow("rename_apply returned 503");
  });
});

describe("undoRenamesOverIpc", () => {
  it("posts the journal to the rename undo route and returns the reply", async () => {
    const invoke = vi.fn(async () => ({ restored: 2, already_restored: 0 }));
    bridge(invoke);

    const outcome = await undoRenamesOverIpc("/slates/j.json");

    expect(outcome).toEqual({ restored: 2, already_restored: 0 });
    expect(vi.mocked(ipcFetch)).toHaveBeenCalledWith(
      "ipc://engine/rename/undo",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({ journal: "/slates/j.json" }),
      }),
    );
    expect(invoke).toHaveBeenCalledWith("rename_undo", { journal: "/slates/j.json" });
  });

  it("reports the message a refused call carries", async () => {
    bridge(vi.fn(async () => ({ restored: 0, already_restored: 0 })));

    await expect(undoRenamesOverIpc("  ")).rejects.toThrow(
      "the rename undo body has no journal",
    );
  });

  it("names the status when a refused call carries no message", async () => {
    vi.mocked(ipcFetch).mockResolvedValueOnce(
      new Response(JSON.stringify({ message: 42 }), { status: 503 }),
    );

    await expect(undoRenamesOverIpc("/slates/j.json")).rejects.toThrow(
      "rename_undo returned 503",
    );
  });
});

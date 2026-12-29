import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { RenamePanel } from "./RenamePanel.tsx";
import { DEFAULT_SETTINGS, type Settings } from "../lib/settings.ts";
import {
  memoryStorage,
  saveSettings,
  type SettingsStorage,
} from "../lib/settings-store.ts";
import type { ReviewRow } from "../lib/queue.ts";
import type { Prediction, RenamePlanEntry, RenamePlanReply } from "../lib/schema.ts";
import type { RenamePlanRequest } from "../lib/rename.ts";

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
    to: "/slates/DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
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

const CREATOR = "ThickAsThieves";
const SOURCE = "MKH416";

/** Wait for the plan reply to land, so no state update escapes the test. */
async function settled(): Promise<void> {
  await screen.findByText(/^\d+ ready, \d+ blocked$/, { selector: "p" });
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
        "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
      ),
    ).toBeInTheDocument();
  });

  it("marks the changed part of the new name", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(
      screen.getByText("DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416", {
        selector: "mark",
      }),
    ).toBeInTheDocument();
    await settled();
  });

  it("shows a skip reason and a text label beside a blocked row", async () => {
    const blocked = entry({
      skip: "collision_with_existing",
      reason: "/slates/DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416 already exists",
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
        "/slates/DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416 already exists",
        { selector: "span.rename__reason" },
      ),
    ).toBeInTheDocument();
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
          to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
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
      "DOORCreak_Wooden Door Creak Slow_FieldUnit_ZoomF6",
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
              to: "DOORCreak_Wooden Door Creak Slow_ThickAsThieves_MKH416",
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

  it("shows an empty state when there are no rows", () => {
    render(<RenamePanel rows={[]} storage={storageWith()} plan={recording(reply([]))} />);

    expect(screen.getByText("No rows have a prediction yet.")).toBeInTheDocument();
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

  it("refuses a queue that spans two folders", () => {
    render(
      <RenamePanel
        rows={[row(), row({ id: "/other/take-02.wav", fileName: "take-02.wav" })]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(
      "The queue spans more than one folder, so it cannot be planned as one rename.",
    );
  });

  it("has no apply control", async () => {
    render(
      <RenamePanel
        rows={[row()]}
        storage={storageWith({ defaultCreator: CREATOR, defaultSource: SOURCE })}
        plan={recording(reply([entry()]))}
      />,
    );

    await settled();
    expect(screen.queryByRole("button", { name: /apply/i })).not.toBeInTheDocument();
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
});

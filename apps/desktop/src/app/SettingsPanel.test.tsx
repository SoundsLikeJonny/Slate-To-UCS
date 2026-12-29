import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { SettingsPanel } from "./SettingsPanel.tsx";
import { EngineClient, type FetchLike } from "../lib/engine.ts";
import { DEFAULT_FILENAME_TEMPLATE, filenameFromSettings } from "../lib/filename.ts";
import { DEFAULT_SETTINGS, type Settings } from "../lib/settings.ts";
import {
  READ_FAILURE_NOTICE,
  SETTINGS_STORAGE_KEY,
  memoryStorage,
  saveSettings,
  settingsAccess,
  type SettingsStorage,
} from "../lib/settings-store.ts";

/** The stored settings object, parsed back for an assertion. */
function stored(storage: SettingsStorage): Record<string, unknown> {
  const text = storage.getItem(SETTINGS_STORAGE_KEY);
  if (text === null) throw new Error("nothing was stored");
  return JSON.parse(text) as Record<string, unknown>;
}

/** A storage that refuses writes, for the save-failure path. */
function readOnlyStorage(): SettingsStorage {
  const inner = memoryStorage();
  return {
    getItem: (key) => inner.getItem(key),
    setItem: () => {
      throw new Error("write denied");
    },
  };
}

/** A storage holding `settings`, as a previous session would have left it. */
function storageWith(settings: Partial<Settings>): SettingsStorage {
  const storage = memoryStorage();
  saveSettings(storage, { ...DEFAULT_SETTINGS, ...settings });
  return storage;
}

describe("SettingsPanel", () => {
  it("is a region named Settings", () => {
    render(<SettingsPanel storage={memoryStorage()} />);

    expect(screen.getByRole("region", { name: "Settings" })).toBeInTheDocument();
  });

  it("labels every control", () => {
    render(<SettingsPanel storage={memoryStorage()} />);

    for (const label of [
      "Creator ID",
      "Source ID",
      "Confidence threshold",
      "Category threshold",
      "Whisper model",
      "Classifier model",
      "Port override",
      "Telemetry",
      "Output destination",
      "Filename template",
    ]) {
      expect(screen.getByLabelText(label)).toBeInTheDocument();
    }
  });

  it("moves through the controls with the keyboard", async () => {
    const user = userEvent.setup();
    render(<SettingsPanel storage={memoryStorage()} />);

    await user.tab();
    expect(screen.getByLabelText("Creator ID")).toHaveFocus();
    await user.tab();
    expect(screen.getByLabelText("Source ID")).toHaveFocus();
  });

  it("shows the stored value in every control", () => {
    const storage = storageWith({
      defaultCreator: "JE",
      defaultSource: "LIB",
      confidenceThreshold: 0.75,
      categoryThreshold: 0.4,
      sttModel: "small.en",
      model: "bow-v2",
      portOverride: 8731,
      telemetryEnabled: true,
      outputDestination: "D:/slate",
      filenameTemplate: "{catId}_{fxName}_{creator}_{source}",
    });

    render(<SettingsPanel storage={storage} />);

    expect(screen.getByLabelText("Creator ID")).toHaveValue("JE");
    expect(screen.getByLabelText("Source ID")).toHaveValue("LIB");
    expect(screen.getByLabelText("Confidence threshold")).toHaveValue("0.75");
    expect(screen.getByLabelText("Category threshold")).toHaveValue("0.4");
    expect(screen.getByLabelText("Whisper model")).toHaveValue("small.en");
    expect(screen.getByLabelText("Classifier model")).toHaveValue("bow-v2");
    expect(screen.getByLabelText("Port override")).toHaveValue("8731");
    expect(screen.getByLabelText("Telemetry")).toBeChecked();
    expect(screen.getByLabelText("Output destination")).toHaveValue("D:/slate");
    expect(screen.getByLabelText("Filename template")).toHaveValue(
      "{catId}_{fxName}_{creator}_{source}",
    );
  });

  it("shows the defaults and the problem for corrupt stored text", () => {
    const storage = memoryStorage({ [SETTINGS_STORAGE_KEY]: "{ not json" });

    render(<SettingsPanel storage={storage} />);

    expect(screen.getByRole("alert")).toHaveTextContent("settings file is not valid JSON");
    expect(screen.getByLabelText("Classifier model")).toHaveValue(DEFAULT_SETTINGS.model);
    expect(screen.getByLabelText("Filename template")).toHaveValue(DEFAULT_FILENAME_TEMPLATE);
  });

  it("keeps a good stored field and shows the default for a bad one", () => {
    const storage = memoryStorage({
      [SETTINGS_STORAGE_KEY]: '{"sttModel":"small.en","confidenceThreshold":9}',
    });

    render(<SettingsPanel storage={storage} />);

    expect(screen.getByLabelText("Whisper model")).toHaveValue("small.en");
    expect(screen.getByLabelText("Confidence threshold")).toHaveValue(
      String(DEFAULT_SETTINGS.confidenceThreshold),
    );
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Some stored settings could not be used, so their defaults are shown",
    );
    expect(screen.getByRole("alert")).toHaveTextContent(
      "confidenceThreshold must be a number from 0 to 1",
    );
  });

  it("clears the stored-problem alert once the user fixes the value", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage({
      [SETTINGS_STORAGE_KEY]: '{"confidenceThreshold":9}',
    });
    render(<SettingsPanel storage={storage} />);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Some stored settings could not be used",
    );

    const input = screen.getByLabelText("Confidence threshold");
    await user.clear(input);
    await user.type(input, "0.7");

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(stored(storage)["confidenceThreshold"]).toBe(0.7);
  });

  it("names a refused read as a read failure, not a rejected value", () => {
    const storage: SettingsStorage = {
      getItem: () => {
        throw new Error("read denied");
      },
      setItem: () => undefined,
    };

    render(<SettingsPanel storage={storage} />);

    expect(screen.getByRole("alert")).toHaveTextContent(READ_FAILURE_NOTICE);
    expect(screen.getByRole("alert")).not.toHaveTextContent("could not be used");
  });

  it("persists a valid creator and reports it upward", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage();
    const onChange = vi.fn();
    render(<SettingsPanel storage={storage} onSettingsChange={onChange} />);

    await user.type(screen.getByLabelText("Creator ID"), "JE");

    expect(stored(storage)["defaultCreator"]).toBe("JE");
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ defaultCreator: "JE" }),
      expect.objectContaining({ readFailed: false, problems: [] }),
    );
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("rejects a confidence above one and does not persist it", async () => {
    const user = userEvent.setup();
    const storage = storageWith({ confidenceThreshold: 0.6 });
    render(<SettingsPanel storage={storage} />);
    const input = screen.getByLabelText("Confidence threshold");

    await user.clear(input);
    await user.type(input, "2");

    expect(screen.getByRole("alert")).toHaveTextContent(
      "confidenceThreshold must be a number from 0 to 1",
    );
    expect(stored(storage)["confidenceThreshold"]).toBe(0.6);
  });

  it("clears the alert once the value is valid again", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage();
    render(<SettingsPanel storage={storage} />);
    const input = screen.getByLabelText("Confidence threshold");

    await user.clear(input);
    await user.type(input, "2");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "confidenceThreshold must be a number from 0 to 1",
    );

    await user.clear(input);
    await user.type(input, "0.8");

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(stored(storage)["confidenceThreshold"]).toBe(0.8);
  });

  it("rejects a port of zero", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage();
    render(<SettingsPanel storage={storage} />);

    await user.type(screen.getByLabelText("Port override"), "0");

    expect(screen.getByRole("alert")).toHaveTextContent(
      "portOverride must be null or an integer from 1 to 65535",
    );
    expect(storage.getItem(SETTINGS_STORAGE_KEY)).toBeNull();
  });

  it("persists a port override", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage();
    render(<SettingsPanel storage={storage} />);

    await user.type(screen.getByLabelText("Port override"), "8731");

    expect(stored(storage)["portOverride"]).toBe(8731);
  });

  it("clears the destination to null when the field is emptied", async () => {
    const user = userEvent.setup();
    const storage = storageWith({ outputDestination: "D:/slate" });
    render(<SettingsPanel storage={storage} />);

    await user.clear(screen.getByLabelText("Output destination"));

    expect(stored(storage)["outputDestination"]).toBeNull();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("rejects a template with an unknown token", async () => {
    const user = userEvent.setup();
    const storage = storageWith({ filenameTemplate: DEFAULT_FILENAME_TEMPLATE });
    render(<SettingsPanel storage={storage} />);
    const input = screen.getByLabelText("Filename template");

    await user.clear(input);
    await user.type(input, "{{catId}_{{nope}");

    expect(input).toHaveValue("{catId}_{nope}");
    expect(screen.getByRole("alert")).toHaveTextContent('"nope" is not a filename token.');
    // Nothing typed here validated, so the stored template is still the one it started with.
    expect(stored(storage)["filenameTemplate"]).toBe(DEFAULT_FILENAME_TEMPLATE);
  });

  it("describes each control with its hint", () => {
    render(<SettingsPanel storage={memoryStorage()} />);

    expect(screen.getByLabelText("Confidence threshold")).toHaveAccessibleDescription(
      "From 0 to 1. Below this a row is shown as needing review.",
    );
    expect(screen.getByLabelText("Telemetry")).toHaveAccessibleDescription(
      /^Off by default\. .*never a transcript or a path\.$/,
    );
  });

  it("describes a control with its hint and its error together", async () => {
    const user = userEvent.setup();
    render(<SettingsPanel storage={memoryStorage()} />);
    const input = screen.getByLabelText("Confidence threshold");

    await user.clear(input);
    await user.type(input, "2");

    expect(input).toHaveAccessibleDescription(
      "From 0 to 1. Below this a row is shown as needing review. " +
        "confidenceThreshold must be a number from 0 to 1",
    );
  });

  it("persists the telemetry switch", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage();
    render(<SettingsPanel storage={storage} />);

    await user.click(screen.getByLabelText("Telemetry"));

    expect(stored(storage)["telemetryEnabled"]).toBe(true);
  });

  it("shows an alert when the storage refuses a write", async () => {
    const user = userEvent.setup();
    render(<SettingsPanel storage={readOnlyStorage()} />);

    await user.type(screen.getByLabelText("Creator ID"), "JE");

    expect(screen.getByRole("alert")).toHaveTextContent(
      "settings could not be saved to storage",
    );
  });

  it("reaches the predict request", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage();
    render(<SettingsPanel storage={storage} />);
    const bodies: unknown[] = [];
    const fetch: FetchLike = (_input, init) => {
      bodies.push(JSON.parse(String(init?.body)));
      return Promise.resolve(
        new Response(JSON.stringify({ schema_version: 1, predictions: [] })),
      );
    };
    const client = new EngineClient({
      endpoint: { baseUrl: "http://127.0.0.1:1", token: "t" },
      fetch,
    });

    await user.type(screen.getByLabelText("Creator ID"), "JE");
    await user.type(screen.getByLabelText("Source ID"), "LIB");
    await client.predict(["door creak"], settingsAccess(storage).predict);

    expect(bodies).toEqual([{ texts: ["door creak"], creator_id: "JE", source_id: "LIB" }]);
  });

  it("reaches the filename build", async () => {
    const user = userEvent.setup();
    const storage = memoryStorage();
    render(<SettingsPanel storage={storage} />);

    await user.type(screen.getByLabelText("Creator ID"), "JE");
    await user.type(screen.getByLabelText("Source ID"), "LIB");

    const name = filenameFromSettings(
      { catId: "DOORCreak", fxName: "Door Creak" },
      settingsAccess(storage).filename,
    );

    expect(name).toBe("DOORCreak_Door Creak_JE_LIB");
  });
});

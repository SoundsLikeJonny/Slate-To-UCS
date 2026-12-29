import { useState } from "react";

import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi, type Mock } from "vitest";

import {
  ABSENT,
  Inspector,
  OVERRIDE_LIMIT,
  SlateFieldsView,
  searchTaxonomy,
  slateFields,
  type InspectorProps,
} from "./Inspector.tsx";
import { applyOverride, type ReviewRow } from "../lib/queue.ts";
import type { PredictClient } from "../lib/repredict.ts";
import {
  SlateFieldsSchema,
  type Prediction,
  type SlateFields,
  type TaxonomyEntry,
} from "../lib/schema.ts";

function prediction(overrides: Partial<Prediction> = {}): Prediction {
  return {
    cat_id: "DOORCreak",
    category: "DOORS",
    subcategory: "Creak",
    cat_short: "DOORCreak",
    category_full: "Doors",
    confidence: 0.5,
    decision: "confident",
    filename: "DOORCreak_Door Creak_NONE_NONE",
    keywords: ["Door", "Creak"],
    alternatives: [
      {
        cat_id: "DOORSlid",
        category: "DOORS",
        subcategory: "Slide",
        cat_short: "DOORSlid",
        confidence: 0.3,
      },
    ],
    ...overrides,
  };
}

function row(overrides: Partial<ReviewRow> = {}): ReviewRow {
  return {
    id: "/tmp/a.wav",
    fileName: "a.wav",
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

function entry(catId: string, category = "DOORS", subcategory = "Creak"): TaxonomyEntry {
  return { cat_id: catId, category, subcategory, cat_short: catId };
}

const TAXONOMY: TaxonomyEntry[] = [
  entry("DOORCreak"),
  entry("DOORSlid", "DOORS", "Slide"),
  entry("VEHHorn", "VEHICLES", "Horn"),
  entry("WNDWMisc", "WINDOWS", "Misc"),
];

const SLATE: SlateFields = {
  raw_text: "raw slate text",
  description: "door creak",
  project: "ThickAsThieves",
  location: "Stage 4",
  scene: "12",
  take: "3",
  slate: "A1",
  perspective: ["Exterior"],
  microphones: ["MKH416"],
  mic_types: ["Shotgun"],
  mic_setup: ["Boom"],
  recorder: "MixPre-6",
  sample_rate: 48_000,
  bit_depth: "24",
  date: "2026-12-01",
  creator: "JE",
  notes: "wind",
  unparsed: ["extra"],
};

/** The label the inspector shows for a schema key: `mic_types` becomes `Mic types`. */
function labelFor(key: string): string {
  const words = key.split("_").join(" ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/**
 * The slate fields in the order the inspector reads them.
 *
 * Spelled out rather than derived, because the order is a reading order and not the schema's
 * declaration order. A swap of two fields must fail, so the list is compared in order.
 */
const SLATE_FIELD_ORDER: readonly string[] = [
  "description",
  "project",
  "location",
  "scene",
  "take",
  "slate",
  "perspective",
  "microphones",
  "mic_types",
  "mic_setup",
  "recorder",
  "sample_rate",
  "bit_depth",
  "date",
  "creator",
  "notes",
  "unparsed",
];

/** Render the inspector with the props every test needs, and return the row-change spy. */
function renderInspector(overrides: Partial<InspectorProps> = {}): { onRowChange: Mock } {
  const onRowChange = vi.fn();
  render(
    <Inspector
      row={row()}
      taxonomy={TAXONOMY}
      predict={null}
      onRowChange={onRowChange}
      onOverride={vi.fn()}
      onClearOverride={vi.fn()}
      onFilenameChange={vi.fn()}
      {...overrides}
    />,
  );
  return { onRowChange };
}

/** Props for {@link StatefulInspector}. */
interface StatefulInspectorProps {
  /** The row the table starts from. */
  readonly initial: ReviewRow;
  /** The engine client the transcript editor re-predicts through. */
  readonly predict: PredictClient;
}

/**
 * An inspector over a row the table holds, updated the way `App` updates it.
 *
 * `onRowChange` applies the editor's updater to the row as the table holds it now, so a
 * reply that lands after an override click keeps the override.
 */
function StatefulInspector({ initial, predict }: StatefulInspectorProps): React.ReactElement {
  const [held, setHeld] = useState(initial);
  return (
    <Inspector
      row={held}
      taxonomy={TAXONOMY}
      predict={predict}
      onRowChange={(id, update) => {
        setHeld((current) => (current.id === id ? update(current) : current));
      }}
      onOverride={(chosen) => {
        setHeld((current) => applyOverride(current, chosen));
      }}
      onClearOverride={() => undefined}
      onFilenameChange={() => undefined}
    />
  );
}

/** The value the slate block shows for a field. */
function slateValue(label: string): string | null {
  return screen.getByText(label).nextElementSibling?.textContent ?? null;
}

describe("searchTaxonomy", () => {
  it("returns the first entries for an empty query", () => {
    expect(searchTaxonomy(TAXONOMY, "").map((item) => item.cat_id)).toEqual([
      "DOORCreak",
      "DOORSlid",
      "VEHHorn",
      "WNDWMisc",
    ]);
  });

  it("ranks a CatID prefix first", () => {
    expect(searchTaxonomy(TAXONOMY, "DOOR")[0]?.cat_id).toBe("DOORCreak");
  });

  it("matches a CatID substring", () => {
    expect(searchTaxonomy(TAXONOMY, "Slid").map((item) => item.cat_id)).toEqual(["DOORSlid"]);
  });

  it("matches a subcategory", () => {
    expect(searchTaxonomy(TAXONOMY, "horn").map((item) => item.cat_id)).toEqual(["VEHHorn"]);
  });

  it("matches a category", () => {
    expect(searchTaxonomy(TAXONOMY, "windows").map((item) => item.cat_id)).toEqual(["WNDWMisc"]);
  });

  it("is case-insensitive", () => {
    expect(searchTaxonomy(TAXONOMY, "doorcreak").map((item) => item.cat_id)).toEqual(["DOORCreak"]);
  });

  it("trims the query", () => {
    expect(searchTaxonomy(TAXONOMY, "  horn  ").map((item) => item.cat_id)).toEqual(["VEHHorn"]);
  });

  it("returns nothing for an unmatched query", () => {
    expect(searchTaxonomy(TAXONOMY, "zzz")).toEqual([]);
  });

  it("limits the result", () => {
    expect(searchTaxonomy(TAXONOMY, "", 2)).toHaveLength(2);
  });

  it("defaults to the override limit", () => {
    const many = Array.from({ length: 20 }, (_, index) => entry(`CAT${index}`));
    expect(searchTaxonomy(many, "")).toHaveLength(OVERRIDE_LIMIT);
  });

  it("breaks ties on CatID", () => {
    const tied = [entry("ZZZ", "SAME", "SAME"), entry("AAA", "SAME", "SAME")];
    expect(searchTaxonomy(tied, "same").map((item) => item.cat_id)).toEqual(["AAA", "ZZZ"]);
  });

  it("rejects a zero limit", () => {
    expect(() => searchTaxonomy(TAXONOMY, "", 0)).toThrow(RangeError);
  });

  it("rejects a fractional limit", () => {
    expect(() => searchTaxonomy(TAXONOMY, "", 1.5)).toThrow(RangeError);
  });
});

describe("slateFields", () => {
  it("lists the schema fields in reading order", () => {
    expect(slateFields(SLATE).map((field) => field.label)).toEqual(
      SLATE_FIELD_ORDER.map(labelFor),
    );
  });

  it("covers every schema key except the raw text", () => {
    const keys = Object.keys(SlateFieldsSchema.shape).filter((key) => key !== "raw_text");
    const labels = slateFields(SLATE).map((field) => field.label);

    expect([...labels].sort()).toEqual(keys.map(labelFor).sort());
  });

  it("does not show the raw text, which the transcript editor already shows", () => {
    expect(slateFields(SLATE).map((field) => field.label)).not.toContain("Raw text");
  });

  it("joins a list field with a comma", () => {
    expect(slateFields(SLATE).find((field) => field.label === "Microphones")?.value).toBe("MKH416");
  });

  it("formats the sample rate in hertz", () => {
    expect(slateFields(SLATE).find((field) => field.label === "Sample rate")?.value).toBe(
      "48000 Hz",
    );
  });

  it("shows an em dash for a field the slate does not carry", () => {
    const sparse: SlateFields = { raw_text: "raw", description: "door creak" };

    expect(slateFields(sparse).find((field) => field.label === "Location")?.value).toBe(ABSENT);
  });

  it("shows an em dash for a blank field", () => {
    const blank: SlateFields = { raw_text: "raw", description: "door creak", project: "   " };

    expect(slateFields(blank).find((field) => field.label === "Project")?.value).toBe(ABSENT);
  });

  it("shows an em dash for an empty list field", () => {
    const empty: SlateFields = { raw_text: "raw", description: "door creak", microphones: [] };

    expect(slateFields(empty).find((field) => field.label === "Microphones")?.value).toBe(ABSENT);
  });

  it("shows an em dash for a null sample rate", () => {
    const nullRate: SlateFields = { raw_text: "raw", description: "door creak", sample_rate: null };

    expect(slateFields(nullRate).find((field) => field.label === "Sample rate")?.value).toBe(
      ABSENT,
    );
  });
});

describe("SlateFieldsView", () => {
  it("shows a hint when the row has no parsed slate fields", () => {
    render(<SlateFieldsView slate={null} />);

    expect(screen.getByText("No parsed slate fields for this row.")).toBeInTheDocument();
  });

  it("shows the parsed values", () => {
    render(<SlateFieldsView slate={SLATE} />);

    expect(slateValue("Location")).toBe("Stage 4");
    expect(slateValue("Take")).toBe("3");
    expect(slateValue("Recorder")).toBe("MixPre-6");
  });

  it("shows an em dash for an absent value", () => {
    render(<SlateFieldsView slate={{ raw_text: "raw", description: "door creak" }} />);

    expect(slateValue("Location")).toBe(ABSENT);
    expect(slateValue("Scene")).toBe(ABSENT);
  });

  it("names the block for assistive technology", () => {
    render(<SlateFieldsView slate={SLATE} />);

    expect(screen.getByLabelText("Parsed slate fields")).toBeInTheDocument();
  });
});

describe("Inspector", () => {
  it("shows a placeholder with no row", () => {
    renderInspector({ row: null });

    expect(screen.getByText("Select a row to inspect its prediction.")).toBeInTheDocument();
  });

  it("shows the file name and transcript", () => {
    renderInspector();

    expect(screen.getByRole("heading", { name: "a.wav" })).toBeInTheDocument();
    expect(screen.getByDisplayValue("door creak")).toBeInTheDocument();
  });

  it("shows the decision and confidence", () => {
    renderInspector();

    expect(screen.getByText("confident")).toBeInTheDocument();
    expect(screen.getByText("50%")).toBeInTheDocument();
  });

  it("lists the alternatives", () => {
    renderInspector();

    expect(screen.getAllByText("DOORSlid").length).toBeGreaterThan(0);
    expect(screen.getByText("30%")).toBeInTheDocument();
  });

  it("lists the keywords", () => {
    renderInspector();

    expect(screen.getByText("Door, Creak")).toBeInTheDocument();
  });

  it("shows a dash when there are no keywords", () => {
    renderInspector({ row: row({ prediction: prediction({ keywords: [] }) }) });

    expect(screen.getByText(ABSENT)).toBeInTheDocument();
  });

  it("shows the parsed slate fields", () => {
    renderInspector({ row: row({ slate: SLATE }) });

    expect(slateValue("Project")).toBe("ThickAsThieves");
  });

  it("shows a hint when the row has no slate fields", () => {
    renderInspector();

    expect(screen.getByText("No parsed slate fields for this row.")).toBeInTheDocument();
  });

  it("issues one predict request when a transcript is saved", async () => {
    const user = userEvent.setup();
    const calls: string[][] = [];
    const predict: PredictClient = {
      predict: (texts: readonly string[]) => {
        calls.push([...texts]);
        return Promise.resolve([prediction()]);
      },
    };
    const { onRowChange } = renderInspector({ predict });

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), " loud");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));

    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual(["door creak loud"]);
    expect(onRowChange).toHaveBeenCalledOnce();
  });

  it("keeps an override clicked while a save is in flight", async () => {
    const user = userEvent.setup();
    let release: (value: Prediction[]) => void = () => undefined;
    const predict: PredictClient = {
      predict: () =>
        new Promise<Prediction[]>((resolve) => {
          release = resolve;
        }),
    };
    render(<StatefulInspector initial={row()} predict={predict} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), " loud");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));
    fireEvent.mouseDown(screen.getByRole("option", { name: /VEHHorn/ }));

    expect(screen.getByText("Current CatID: VEHHorn")).toBeInTheDocument();

    await act(async () => {
      release([prediction()]);
    });

    expect(screen.getByText("Current CatID: VEHHorn")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Transcript" })).toHaveValue("door creak loud");
  });

  it("reports an invalid file name", () => {
    renderInspector();

    fireEvent.change(screen.getByDisplayValue("DOORCreak_Door Creak_NONE_NONE"), {
      target: { value: "broken" },
    });

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Expected CATID_FxName_UserCategory_VendorCategory.",
    );
  });

  it("marks the input invalid while the name is invalid", () => {
    renderInspector();

    const input = screen.getByDisplayValue("DOORCreak_Door Creak_NONE_NONE");
    fireEvent.change(input, { target: { value: "broken" } });

    expect(input).toHaveAttribute("aria-invalid", "true");
  });

  it("reports a CatID outside the taxonomy", () => {
    renderInspector();

    fireEvent.change(screen.getByDisplayValue("DOORCreak_Door Creak_NONE_NONE"), {
      target: { value: "NOPE_Door Creak_NONE_NONE" },
    });

    expect(screen.getByRole("alert")).toHaveTextContent('"NOPE" is not a CatID in this taxonomy.');
  });

  it("calls onFilenameChange as the user types", () => {
    const onFilenameChange = vi.fn();
    renderInspector({ onFilenameChange });

    fireEvent.change(screen.getByDisplayValue("DOORCreak_Door Creak_NONE_NONE"), {
      target: { value: "DOORCreak_Door Creak_NONE_USER" },
    });

    expect(onFilenameChange).toHaveBeenCalledWith("DOORCreak_Door Creak_NONE_USER");
  });

  it("filters the override list as the user types", () => {
    renderInspector();

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "horn" } });

    expect(screen.getByRole("option", { name: /VEHHorn/ })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: /WNDWMisc/ })).not.toBeInTheDocument();
  });

  it("chooses the active candidate on Enter", () => {
    const onOverride = vi.fn();
    renderInspector({ onOverride });

    const input = screen.getByRole("combobox");
    fireEvent.change(input, { target: { value: "DOOR" } });
    fireEvent.keyDown(input, { key: "Enter" });

    expect(onOverride).toHaveBeenCalledWith(expect.objectContaining({ cat_id: "DOORCreak" }));
  });

  it("moves the active candidate with the arrow keys", () => {
    const onOverride = vi.fn();
    renderInspector({ onOverride });

    const input = screen.getByRole("combobox");
    fireEvent.change(input, { target: { value: "DOOR" } });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });

    expect(onOverride).toHaveBeenCalledWith(expect.objectContaining({ cat_id: "DOORSlid" }));
  });

  it("does not move above the first candidate", () => {
    const onOverride = vi.fn();
    renderInspector({ onOverride });

    const input = screen.getByRole("combobox");
    fireEvent.change(input, { target: { value: "DOOR" } });
    fireEvent.keyDown(input, { key: "ArrowUp" });
    fireEvent.keyDown(input, { key: "Enter" });

    expect(onOverride).toHaveBeenCalledWith(expect.objectContaining({ cat_id: "DOORCreak" }));
  });

  it("clears the query on Escape", () => {
    renderInspector();

    const input = screen.getByRole("combobox");
    fireEvent.change(input, { target: { value: "horn" } });
    fireEvent.keyDown(input, { key: "Escape" });

    expect(input).toHaveValue("");
  });

  it("chooses a candidate on mouse down", () => {
    const onOverride = vi.fn();
    renderInspector({ onOverride });

    fireEvent.mouseDown(screen.getByRole("option", { name: /VEHHorn/ }));

    expect(onOverride).toHaveBeenCalledWith(expect.objectContaining({ cat_id: "VEHHorn" }));
  });

  it("shows the clear button only when overridden", () => {
    const { rerender } = render(
      <Inspector
        row={row()}
        taxonomy={TAXONOMY}
        predict={null}
        onRowChange={vi.fn()}
        onOverride={vi.fn()}
        onClearOverride={vi.fn()}
        onFilenameChange={vi.fn()}
      />,
    );
    expect(screen.queryByRole("button", { name: /Clear override/ })).not.toBeInTheDocument();

    rerender(
      <Inspector
        row={row({ override: "DOORSlid" })}
        taxonomy={TAXONOMY}
        predict={null}
        onRowChange={vi.fn()}
        onOverride={vi.fn()}
        onClearOverride={vi.fn()}
        onFilenameChange={vi.fn()}
      />,
    );

    expect(screen.getByRole("button", { name: /Clear override/ })).toBeInTheDocument();
  });

  it("calls onClearOverride", () => {
    const onClearOverride = vi.fn();
    renderInspector({ row: row({ override: "DOORSlid" }), onClearOverride });

    fireEvent.click(screen.getByRole("button", { name: /Clear override/ }));

    expect(onClearOverride).toHaveBeenCalledOnce();
  });

  it("shows the effective CatID", () => {
    renderInspector({ row: row({ override: "DOORSlid" }) });

    expect(screen.getByText("Current CatID: DOORSlid")).toBeInTheDocument();
  });
});

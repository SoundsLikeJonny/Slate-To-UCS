import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi, type Mock } from "vitest";

import { TranscriptEditor } from "./TranscriptEditor.tsx";
import type { ReviewRow } from "../lib/queue.ts";
import type { PredictClient } from "../lib/repredict.ts";
import type { Prediction } from "../lib/schema.ts";

afterEach(() => {
  vi.restoreAllMocks();
});

function prediction(catId: string): Prediction {
  return {
    cat_id: catId,
    category: "DOORS",
    subcategory: "Creak",
    cat_short: catId,
    category_full: "Doors",
    confidence: 0.9,
    decision: "confident",
    filename: `${catId}_Door Creak_NONE_NONE`,
    keywords: ["Door"],
    alternatives: [],
  };
}

function row(overrides: Partial<ReviewRow> = {}): ReviewRow {
  return {
    id: "/tmp/a.wav",
    fileName: "a.wav",
    transcript: "door creak",
    slate: null,
    prediction: prediction("DOORCreak"),
    override: null,
    status: "ready",
    error: null,
    durationSeconds: null,
    ...overrides,
  };
}

/** A client that records every call and answers each text with a prediction. */
function stubClient(): PredictClient & { readonly calls: string[][] } {
  const calls: string[][] = [];
  return {
    calls,
    predict: (texts: readonly string[]) => {
      calls.push([...texts]);
      return Promise.resolve(texts.map((text) => prediction(`NEW${text.length}`)));
    },
  };
}

/** A client whose first call rejects and whose later calls succeed. */
function flakyClient(): PredictClient & { readonly calls: string[][] } {
  const calls: string[][] = [];
  return {
    calls,
    predict: (texts: readonly string[]) => {
      calls.push([...texts]);
      if (calls.length === 1) return Promise.reject(new Error("transport closed"));
      return Promise.resolve(texts.map((text) => prediction(`NEW${text.length}`)));
    },
  };
}

/**
 * Apply the updater from the last `onRowChange` call to `current`.
 *
 * The editor hands the table an updater rather than a finished row, so a reply that lands
 * after the user changed the same row cannot write back a stale snapshot. This helper is
 * the table's side of that contract.
 */
function appliedRow(onRowChange: Mock, current: ReviewRow): ReviewRow {
  const call = onRowChange.mock.calls.at(-1) as
    | [string, (row: ReviewRow) => ReviewRow]
    | undefined;
  if (call === undefined) {
    throw new Error("onRowChange was not called");
  }
  const [id, update] = call;
  expect(id).toBe(current.id);
  return update(current);
}

describe("TranscriptEditor", () => {
  it("renders the transcript in an editable textarea", () => {
    render(<TranscriptEditor row={row()} predict={stubClient()} onRowChange={vi.fn()} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });

    expect(editor).toHaveValue("door creak");
    expect(editor).not.toHaveAttribute("readonly");
  });

  it("describes the editor with the save hint", () => {
    render(<TranscriptEditor row={row()} predict={stubClient()} onRowChange={vi.fn()} />);

    expect(screen.getByRole("textbox", { name: "Transcript" })).toHaveAccessibleDescription(
      /Ctrl\/Cmd\+Enter saves/,
    );
  });

  it("renders an empty editor for a row without a transcript", () => {
    render(
      <TranscriptEditor
        row={row({ transcript: null })}
        predict={stubClient()}
        onRowChange={vi.fn()}
      />,
    );

    expect(screen.getByRole("textbox", { name: "Transcript" })).toHaveValue("");
  });

  it("saves an edit and issues one predict request", async () => {
    const user = userEvent.setup();
    const client = stubClient();
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={onRowChange} />);

    await user.clear(screen.getByRole("textbox", { name: "Transcript" }));
    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "door creak loud");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));

    expect(client.calls).toHaveLength(1);
    expect(client.calls[0]).toEqual(["door creak loud"]);
    expect(onRowChange).toHaveBeenCalledOnce();
    expect(appliedRow(onRowChange, row())).toMatchObject({
      transcript: "door creak loud",
      status: "ready",
      error: null,
      prediction: { cat_id: "NEW15" },
    });
  });

  it("saves on Ctrl+Enter", async () => {
    const user = userEvent.setup();
    const client = stubClient();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={vi.fn()} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "!");
    await user.keyboard("{Control>}{Enter}{/Control}");

    expect(client.calls).toHaveLength(1);
  });

  it("saves on Meta+Enter", async () => {
    const user = userEvent.setup();
    const client = stubClient();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={vi.fn()} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "!");
    await user.keyboard("{Meta>}{Enter}{/Meta}");

    expect(client.calls).toHaveLength(1);
  });

  it("issues no request when the transcript is unchanged", async () => {
    const user = userEvent.setup();
    const client = stubClient();
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={onRowChange} />);

    await user.click(screen.getByRole("button", { name: "Save transcript" }));

    expect(client.calls).toHaveLength(0);
    expect(onRowChange).not.toHaveBeenCalled();
  });

  it("clears a previous error when a no-op save follows a failure", async () => {
    const user = userEvent.setup();
    const client: PredictClient = { predict: () => Promise.reject(new Error("transport closed")) };
    render(<TranscriptEditor row={row()} predict={client} onRowChange={vi.fn()} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "!");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));
    expect(screen.getByRole("alert")).toHaveTextContent("transport closed");

    await user.clear(screen.getByRole("textbox", { name: "Transcript" }));
    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "door creak");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows a clearable alert and keeps the draft when the predict fails", async () => {
    const user = userEvent.setup();
    const client: PredictClient = { predict: () => Promise.reject(new Error("transport closed")) };
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={onRowChange} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), " loud");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));

    expect(screen.getByRole("alert")).toHaveTextContent("transport closed");
    expect(screen.getByRole("textbox", { name: "Transcript" })).toHaveValue("door creak loud");
    expect(onRowChange).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Dismiss" }));

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("retries the failed save", async () => {
    const user = userEvent.setup();
    const client = flakyClient();
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={onRowChange} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), " loud");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));
    expect(screen.getByRole("alert")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Retry" }));

    expect(client.calls).toHaveLength(2);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(appliedRow(onRowChange, row())).toMatchObject({
      transcript: "door creak loud",
      status: "ready",
    });
  });

  it("reports a missing engine without issuing a request", async () => {
    const user = userEvent.setup();
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={null} onRowChange={onRowChange} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "!");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));

    expect(screen.getByRole("alert")).toHaveTextContent("no engine endpoint configured");
    expect(onRowChange).not.toHaveBeenCalled();
  });

  it("disables the save button while a save is in flight", async () => {
    const user = userEvent.setup();
    let release: (value: Prediction[]) => void = () => undefined;
    const client: PredictClient = {
      predict: () =>
        new Promise<Prediction[]>((resolve) => {
          release = resolve;
        }),
    };
    render(<TranscriptEditor row={row()} predict={client} onRowChange={vi.fn()} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "!");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));

    expect(screen.getByRole("button", { name: "Save transcript" })).toBeDisabled();

    await act(async () => {
      release([prediction("NEW")]);
    });
  });

  it("ignores a second save while one is in flight", async () => {
    const user = userEvent.setup();
    const calls: string[][] = [];
    let release: (value: Prediction[]) => void = () => undefined;
    const client: PredictClient = {
      predict: (texts: readonly string[]) => {
        calls.push([...texts]);
        return new Promise<Prediction[]>((resolve) => {
          release = resolve;
        });
      },
    };
    render(<TranscriptEditor row={row()} predict={client} onRowChange={vi.fn()} />);

    await user.type(screen.getByRole("textbox", { name: "Transcript" }), "!");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await user.keyboard("{Control>}{Enter}{/Control}");

    expect(calls).toHaveLength(1);

    await act(async () => {
      release([prediction("NEW")]);
    });
  });

  it("keeps an edit typed while the previous save is in flight", async () => {
    const user = userEvent.setup();
    const calls: string[][] = [];
    let release: (value: Prediction[]) => void = () => undefined;
    const client: PredictClient = {
      predict: (texts: readonly string[]) => {
        calls.push([...texts]);
        return new Promise<Prediction[]>((resolve) => {
          release = resolve;
        });
      },
    };
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={onRowChange} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });
    await user.type(editor, " loud");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await user.type(editor, "er");
    await user.keyboard("{Control>}{Enter}{/Control}");

    await act(async () => {
      release([prediction("NEW")]);
    });

    expect(calls).toHaveLength(1);
    expect(editor).toHaveValue("door creak louder");
    expect(appliedRow(onRowChange, row())).toMatchObject({ transcript: "door creak loud" });
  });

  it("does not apply a save that Escape reverted", async () => {
    const user = userEvent.setup();
    let release: (value: Prediction[]) => void = () => undefined;
    const client: PredictClient = {
      predict: () =>
        new Promise<Prediction[]>((resolve) => {
          release = resolve;
        }),
    };
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={onRowChange} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });
    await user.type(editor, " loud");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await user.keyboard("{Escape}");

    await act(async () => {
      release([prediction("NEW")]);
    });

    expect(onRowChange).not.toHaveBeenCalled();
    expect(editor).toHaveValue("door creak");
  });

  it("does not report a failure that Escape reverted", async () => {
    const user = userEvent.setup();
    let rejectWith: (reason: Error) => void = () => undefined;
    const client: PredictClient = {
      predict: () =>
        new Promise<Prediction[]>((_resolve, reject) => {
          rejectWith = reject;
        }),
    };
    const onRowChange = vi.fn();
    render(<TranscriptEditor row={row()} predict={client} onRowChange={onRowChange} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });
    await user.type(editor, " loud");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await user.keyboard("{Escape}");

    await act(async () => {
      rejectWith(new Error("transport closed"));
    });

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(onRowChange).not.toHaveBeenCalled();
  });

  it("saves again after Escape abandons an in-flight save", async () => {
    const user = userEvent.setup();
    const calls: string[][] = [];
    const releases: Array<(value: Prediction[]) => void> = [];
    const client: PredictClient = {
      predict: (texts: readonly string[]) => {
        calls.push([...texts]);
        return new Promise<Prediction[]>((resolve) => {
          releases.push(resolve);
        });
      },
    };
    render(<TranscriptEditor row={row()} predict={client} onRowChange={vi.fn()} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });
    await user.type(editor, " loud");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await user.keyboard("{Escape}");

    expect(screen.getByRole("button", { name: "Save transcript" })).toBeEnabled();

    await user.clear(editor);
    await user.type(editor, "door creak louder");
    await user.keyboard("{Control>}{Enter}{/Control}");

    expect(calls).toHaveLength(2);
    expect(calls[1]).toEqual(["door creak louder"]);

    await act(async () => {
      releases[0]?.([prediction("OLD")]);
    });
    // The abandoned reply must not re-enable Save: the second save is still in flight.
    expect(screen.getByRole("button", { name: "Save transcript" })).toBeDisabled();

    await act(async () => {
      releases[1]?.([prediction("NEW")]);
    });
    expect(screen.getByRole("button", { name: "Save transcript" })).toBeEnabled();
  });

  it("clears the error when Escape reverts the draft", async () => {
    const user = userEvent.setup();
    const client: PredictClient = { predict: () => Promise.reject(new Error("transport closed")) };
    render(<TranscriptEditor row={row()} predict={client} onRowChange={vi.fn()} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });
    await user.type(editor, " loud");
    await user.click(screen.getByRole("button", { name: "Save transcript" }));
    expect(screen.getByRole("alert")).toHaveTextContent("transport closed");

    await user.click(editor);
    await user.keyboard("{Escape}");

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });

  it("focuses the editor when e is pressed", async () => {
    const user = userEvent.setup();
    render(<TranscriptEditor row={row()} predict={stubClient()} onRowChange={vi.fn()} />);

    await user.keyboard("e");

    expect(screen.getByRole("textbox", { name: "Transcript" })).toHaveFocus();
  });

  it("leaves the letter e alone while the editor has focus", async () => {
    const user = userEvent.setup();
    render(<TranscriptEditor row={row()} predict={stubClient()} onRowChange={vi.fn()} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });
    await user.click(editor);
    await user.keyboard("e");

    expect(editor).toHaveValue("door creake");
  });

  it("reverts the draft on Escape and blurs", async () => {
    const user = userEvent.setup();
    render(<TranscriptEditor row={row()} predict={stubClient()} onRowChange={vi.fn()} />);

    const editor = screen.getByRole("textbox", { name: "Transcript" });
    await user.click(editor);
    await user.keyboard(" loud");
    await user.keyboard("{Escape}");

    expect(editor).toHaveValue("door creak");
    expect(editor).not.toHaveFocus();
  });

  it("removes its key listener on unmount", () => {
    const add = vi.spyOn(document, "addEventListener");
    const remove = vi.spyOn(document, "removeEventListener");
    const { unmount } = render(
      <TranscriptEditor row={row()} predict={stubClient()} onRowChange={vi.fn()} />,
    );

    const added = add.mock.calls.filter((call) => call[0] === "keydown");
    unmount();
    const removed = remove.mock.calls.filter((call) => call[0] === "keydown");

    expect(added).toHaveLength(1);
    expect(removed).toHaveLength(1);
    expect(removed[0]?.[1]).toBe(added[0]?.[1]);

    add.mockRestore();
    remove.mockRestore();
  });
});

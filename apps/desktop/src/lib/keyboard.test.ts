import { renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  BINDINGS,
  BOUND_ACTIONS,
  bindingFor,
  describeBindings,
  isEditableTarget,
  resolveAction,
  useBinding,
  type Action,
} from "./keyboard.ts";

afterEach(() => {
  vi.restoreAllMocks();
});

/** Every action the union declares, so a missing binding is a test failure. */
const ALL_ACTIONS: readonly Action[] = [
  "next",
  "previous",
  "open",
  "edit",
  "confirm",
  "override",
  "play",
  "export",
];

describe("resolveAction", () => {
  it("maps j to next", () => {
    expect(resolveAction({ key: "j" })).toBe("next");
  });

  it("maps k to previous", () => {
    expect(resolveAction({ key: "k" })).toBe("previous");
  });

  it("maps Enter to open", () => {
    expect(resolveAction({ key: "Enter" })).toBe("open");
  });

  it("maps e to edit", () => {
    expect(resolveAction({ key: "e" })).toBe("edit");
  });

  it("maps c to confirm", () => {
    expect(resolveAction({ key: "c" })).toBe("confirm");
  });

  it("maps o to override", () => {
    expect(resolveAction({ key: "o" })).toBe("override");
  });

  it("maps the space bar to play", () => {
    expect(resolveAction({ key: " " })).toBe("play");
  });

  it("maps the legacy space bar name to play", () => {
    expect(resolveAction({ key: "Spacebar" })).toBe("play");
  });

  it("maps the DOM space bar name to play", () => {
    expect(resolveAction({ key: "Space" })).toBe("play");
  });

  it("maps Cmd+E to export", () => {
    expect(resolveAction({ key: "e", metaKey: true })).toBe("export");
  });

  it("maps Ctrl+E to export", () => {
    expect(resolveAction({ key: "e", ctrlKey: true })).toBe("export");
  });

  it("maps Cmd+Shift+E to export", () => {
    expect(resolveAction({ key: "E", metaKey: true, shiftKey: true })).toBe("export");
  });

  it("ignores an uppercase letter without a modifier", () => {
    expect(resolveAction({ key: "J", shiftKey: true })).toBe("next");
  });

  it("ignores a command key that is not E", () => {
    expect(resolveAction({ key: "j", metaKey: true })).toBeNull();
  });

  it("ignores alt, so alt+j is not next", () => {
    expect(resolveAction({ key: "j", altKey: true })).toBeNull();
  });

  it("ignores alt even with the command key", () => {
    expect(resolveAction({ key: "e", metaKey: true, altKey: true })).toBeNull();
  });

  it("ignores every binding while a text field has focus", () => {
    for (const key of ["j", "k", "e", "c", "o", "Enter", " "]) {
      expect(resolveAction({ key, editable: true })).toBeNull();
    }
  });

  it("still exports from a text field, because the command key is deliberate", () => {
    expect(resolveAction({ key: "e", metaKey: true, editable: true })).toBe("export");
  });

  it("ignores an unbound key", () => {
    expect(resolveAction({ key: "q" })).toBeNull();
  });

  it("ignores an unbound named key", () => {
    expect(resolveAction({ key: "Escape" })).toBeNull();
  });

  it("ignores an empty key", () => {
    expect(resolveAction({ key: "" })).toBeNull();
  });

  it("is case-insensitive for letters", () => {
    expect(resolveAction({ key: "O" })).toBe("override");
  });
});

describe("BINDINGS", () => {
  it("covers every action in the union", () => {
    expect([...BOUND_ACTIONS].sort()).toEqual([...ALL_ACTIONS].sort());
  });

  it("binds each action once", () => {
    expect(new Set(BOUND_ACTIONS).size).toBe(BOUND_ACTIONS.length);
  });

  it("gives every action a label a button can show", () => {
    for (const entry of BINDINGS) {
      expect(entry.label.length).toBeGreaterThan(3);
      expect(entry.label.trim()).toBe(entry.label);
    }
  });

  it("gives every action at least one key", () => {
    for (const entry of BINDINGS) {
      expect(entry.keys.length).toBeGreaterThan(0);
    }
  });

  it("names no key twice", () => {
    const keys = BINDINGS.flatMap((entry) => entry.keys);

    expect(new Set(keys).size).toBe(keys.length);
  });
});

describe("bindingFor", () => {
  it("returns the binding for an action", () => {
    expect(bindingFor("export").keys).toEqual(["Cmd/Ctrl+E"]);
  });

  it("returns the same object the table holds", () => {
    expect(bindingFor("next")).toBe(BINDINGS[0]);
  });

  it("throws for an action with no binding", () => {
    expect(() => bindingFor("nope" as Action)).toThrow(/no binding for action: nope/);
  });
});

describe("describeBindings", () => {
  it("writes one line per binding", () => {
    expect(describeBindings().split("\n")).toHaveLength(BINDINGS.length);
  });

  it("starts with the next-row line", () => {
    expect(describeBindings().split("\n")[0]).toBe("j — Next row");
  });

  it("shows the export chord", () => {
    expect(describeBindings()).toContain("Cmd/Ctrl+E — Export the queue");
  });
});

describe("isEditableTarget", () => {
  it("accepts an input", () => {
    expect(isEditableTarget(document.createElement("input"))).toBe(true);
  });

  it("accepts a textarea", () => {
    expect(isEditableTarget(document.createElement("textarea"))).toBe(true);
  });

  it("accepts a select", () => {
    expect(isEditableTarget(document.createElement("select"))).toBe(true);
  });

  it("accepts a contenteditable element", () => {
    const element = document.createElement("div");
    element.setAttribute("contenteditable", "true");
    expect(isEditableTarget(element)).toBe(true);
  });

  it("accepts a contenteditable element with an empty attribute", () => {
    const element = document.createElement("div");
    element.setAttribute("contenteditable", "");
    expect(isEditableTarget(element)).toBe(true);
  });

  it("rejects a contenteditable element that is switched off", () => {
    const element = document.createElement("div");
    element.setAttribute("contenteditable", "false");
    expect(isEditableTarget(element)).toBe(false);
  });

  it("rejects a plain element", () => {
    expect(isEditableTarget(document.createElement("div"))).toBe(false);
  });

  it("rejects a null target", () => {
    expect(isEditableTarget(null)).toBe(false);
  });

  it("rejects a target that is not an element", () => {
    expect(isEditableTarget(document)).toBe(false);
  });
});

/** Dispatch a keydown on `target`, which defaults to the document. */
function press(key: string, target: EventTarget = document): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}

describe("useBinding", () => {
  it("calls the handler when its action's key is pressed", () => {
    const handler = vi.fn();
    renderHook(() => useBinding("edit", handler));

    press("e");

    expect(handler).toHaveBeenCalledOnce();
  });

  it("ignores another action's key", () => {
    const handler = vi.fn();
    renderHook(() => useBinding("edit", handler));

    press("j");

    expect(handler).not.toHaveBeenCalled();
  });

  it("ignores the key while a text field has focus", () => {
    const handler = vi.fn();
    renderHook(() => useBinding("edit", handler));
    const input = document.createElement("input");
    document.body.append(input);

    press("e", input);

    expect(handler).not.toHaveBeenCalled();
    input.remove();
  });

  it("prevents the default action of the key it handles", () => {
    renderHook(() => useBinding("edit", vi.fn()));

    expect(press("e").defaultPrevented).toBe(true);
  });

  it("leaves the default action of a key it ignores alone", () => {
    renderHook(() => useBinding("edit", vi.fn()));

    expect(press("j").defaultPrevented).toBe(false);
  });

  it("calls the latest handler without resubscribing", () => {
    const add = vi.spyOn(document, "addEventListener");
    const first = vi.fn();
    const second = vi.fn();
    const { rerender } = renderHook(({ handler }) => useBinding("edit", handler), {
      initialProps: { handler: first },
    });

    rerender({ handler: second });
    press("e");

    const added = add.mock.calls.filter((call) => call[0] === "keydown");
    expect(added).toHaveLength(1);
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledOnce();
  });

  it("stops listening after unmount", () => {
    const handler = vi.fn();
    const { unmount } = renderHook(() => useBinding("edit", handler));

    unmount();
    press("e");

    expect(handler).not.toHaveBeenCalled();
  });
});

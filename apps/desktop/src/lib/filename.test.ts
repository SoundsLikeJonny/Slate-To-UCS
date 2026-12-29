import { describe, expect, it } from "vitest";

import {
  DEFAULT_FILENAME_TEMPLATE,
  FILENAME_TOKENS,
  NONE,
  TEMPLATE_SHAPE_REASON,
  USER_DATA_TOKEN_REASON,
  buildFilename,
  expandTemplate,
  filenameFromSettings,
  isFilenameToken,
  parseFilename,
  validateFilename,
  validateTemplate,
} from "./filename.ts";

describe("buildFilename", () => {
  it("joins the four fields with underscores", () => {
    expect(
      buildFilename({ catId: "DOORCreak", fxName: "Door Creak", userCategory: NONE, vendorCategory: NONE }),
    ).toBe("DOORCreak_Door Creak_NONE_NONE");
  });

  it("keeps an underscore inside the effect name", () => {
    expect(
      buildFilename({ catId: "DOORCreak", fxName: "Door_Creak", userCategory: NONE, vendorCategory: NONE }),
    ).toBe("DOORCreak_Door_Creak_NONE_NONE");
  });
});

describe("parseFilename", () => {
  it("splits a plain name", () => {
    expect(parseFilename("DOORCreak_Door Creak_NONE_NONE")).toEqual({
      catId: "DOORCreak",
      fxName: "Door Creak",
      userCategory: NONE,
      vendorCategory: NONE,
    });
  });

  it("keeps an underscore inside the effect name", () => {
    expect(parseFilename("DOORCreak_Door_Creak_NONE_NONE")?.fxName).toBe("Door_Creak");
  });

  it("returns null with fewer than four fields", () => {
    expect(parseFilename("DOORCreak_Door Creak_NONE")).toBeNull();
  });

  it("returns null for an empty string", () => {
    expect(parseFilename("")).toBeNull();
  });

  it("round-trips through buildFilename", () => {
    const parts = { catId: "VEHHorn", fxName: "Car Horn Honk", userCategory: "USER", vendorCategory: "VEND" };
    expect(parseFilename(buildFilename(parts))).toEqual(parts);
  });
});

describe("validateFilename", () => {
  it("accepts a well-formed name", () => {
    expect(validateFilename("DOORCreak_Door Creak_NONE_NONE")).toEqual({ ok: true });
  });

  it("rejects an empty name", () => {
    const verdict = validateFilename("");
    expect(verdict.ok).toBe(false);
    expect(verdict).toMatchObject({ reason: "A file name cannot be empty." });
  });

  it("rejects a name with surrounding spaces", () => {
    const verdict = validateFilename(" DOORCreak_Door Creak_NONE_NONE");
    expect(verdict).toMatchObject({ reason: "A file name cannot start or end with a space." });
  });

  it.each(["\\", "/", ":", "*", "?", '"', "<", ">", "|"])(
    "rejects the reserved character %s",
    (character) => {
      const verdict = validateFilename(`DOORCreak_Door${character}Creak_NONE_NONE`);
      expect(verdict.ok).toBe(false);
    },
  );

  it("rejects too few fields", () => {
    expect(validateFilename("DOORCreak_Door Creak_NONE")).toMatchObject({
      reason: "Expected CATID_FxName_UserCategory_VendorCategory.",
    });
  });

  it("rejects a missing CatID", () => {
    expect(validateFilename("_Door Creak_NONE_NONE")).toMatchObject({ reason: "The CatID is missing." });
  });

  it("rejects a missing effect name", () => {
    expect(validateFilename("DOORCreak__NONE_NONE")).toMatchObject({
      reason: "The effect name is missing.",
    });
  });

  it("rejects an empty user category", () => {
    expect(validateFilename("DOORCreak_Door Creak__NONE")).toMatchObject({
      reason: "Use NONE for an empty user or vendor category.",
    });
  });

  it("rejects an empty vendor category", () => {
    expect(validateFilename("DOORCreak_Door Creak_NONE_")).toMatchObject({
      reason: "Use NONE for an empty user or vendor category.",
    });
  });

  it("rejects a CatID outside the taxonomy", () => {
    const verdict = validateFilename("NOPE_Door Creak_NONE_NONE", new Set(["DOORCreak"]));
    expect(verdict).toMatchObject({ reason: '"NOPE" is not a CatID in this taxonomy.' });
  });

  it("accepts a CatID inside the taxonomy", () => {
    expect(validateFilename("DOORCreak_Door Creak_NONE_NONE", new Set(["DOORCreak"]))).toEqual({ ok: true });
  });

  it("skips the taxonomy check when no taxonomy is loaded", () => {
    expect(validateFilename("NOPE_Door Creak_NONE_NONE", new Set())).toEqual({ ok: true });
  });
});

describe("FILENAME_TOKENS", () => {
  it("lists the five tokens once each", () => {
    expect([...FILENAME_TOKENS]).toEqual(["catId", "fxName", "creator", "source", "userData"]);
    expect(new Set(FILENAME_TOKENS).size).toBe(FILENAME_TOKENS.length);
  });

  it("builds the UCS shape from the default template", () => {
    expect(DEFAULT_FILENAME_TEMPLATE).toBe("{catId}_{fxName}_{creator}_{source}");
  });
});

describe("isFilenameToken", () => {
  it.each([...FILENAME_TOKENS])("accepts %s", (token) => {
    expect(isFilenameToken(token)).toBe(true);
  });

  it("rejects an unknown name", () => {
    expect(isFilenameToken("nope")).toBe(false);
  });

  it("rejects a differently cased name", () => {
    expect(isFilenameToken("catid")).toBe(false);
  });

  it("rejects the empty string", () => {
    expect(isFilenameToken("")).toBe(false);
  });
});

describe("validateTemplate", () => {
  it("accepts the UCS shape", () => {
    expect(validateTemplate(DEFAULT_FILENAME_TEMPLATE)).toEqual({ ok: true });
  });

  it("rejects the user data token until T025 lands", () => {
    expect(validateTemplate("{catId}_{fxName}_{creator}_{source}_{userData}")).toMatchObject({
      reason: USER_DATA_TOKEN_REASON,
    });
  });

  it("rejects an empty template", () => {
    expect(validateTemplate("")).toMatchObject({ reason: "A filename template cannot be empty." });
  });

  it("rejects a template with surrounding spaces", () => {
    expect(validateTemplate(" {catId}")).toMatchObject({
      reason: "A filename template cannot start or end with a space.",
    });
  });

  it.each(["\\", "/", ":", "*", "?", '"', "<", ">", "|"])(
    "rejects the reserved character %s",
    (character) => {
      expect(validateTemplate(`{catId}${character}{fxName}`).ok).toBe(false);
    },
  );

  it("rejects a template with no token", () => {
    expect(validateTemplate("DOORCreak_Door Creak")).toMatchObject({
      reason: "A filename template needs at least one token.",
    });
  });

  it("rejects an unclosed brace", () => {
    expect(validateTemplate("{catId}_{fxName")).toMatchObject({
      reason: "A filename template has an unclosed brace.",
    });
  });

  it("rejects a stray closing brace", () => {
    expect(validateTemplate("{catId}}")).toMatchObject({
      reason: "A filename template has an unclosed brace.",
    });
  });

  it("rejects an unknown token", () => {
    expect(validateTemplate("{catId}_{nope}")).toMatchObject({
      reason: '"nope" is not a filename token.',
    });
  });

  it("rejects an empty token", () => {
    expect(validateTemplate("{catId}_{}")).toMatchObject({
      reason: '"" is not a filename token.',
    });
  });

  it("rejects a template that drops a UCS field", () => {
    expect(validateTemplate("{catId}_{fxName}")).toMatchObject({
      reason: TEMPLATE_SHAPE_REASON,
    });
  });

  it("rejects a template with a single token", () => {
    expect(validateTemplate("{fxName}")).toMatchObject({ reason: TEMPLATE_SHAPE_REASON });
  });

  it("rejects a template whose fields are out of order", () => {
    expect(validateTemplate("{fxName}_{catId}_{creator}_{source}")).toMatchObject({
      reason: TEMPLATE_SHAPE_REASON,
    });
  });

  it("rejects a template that separates the fields with anything but an underscore", () => {
    expect(validateTemplate("{catId}-{fxName}-{creator}-{source}")).toMatchObject({
      reason: TEMPLATE_SHAPE_REASON,
    });
  });

  it("rejects a template with a literal prefix", () => {
    expect(validateTemplate("take_{catId}_{fxName}_{creator}_{source}")).toMatchObject({
      reason: TEMPLATE_SHAPE_REASON,
    });
  });
});

describe("template round-trip", () => {
  const candidates = [
    DEFAULT_FILENAME_TEMPLATE,
    "{catId}_{fxName}_{creator}_{source}_{userData}",
    "{catId}_{fxName}",
    "{fxName}",
    "{catId}-{fxName}-{creator}-{source}",
    "{catId}_{fxName}_{creator}_{source}_{catId}",
  ];

  it("accepts only the UCS shape", () => {
    const accepted = candidates.filter((template) => validateTemplate(template).ok);

    expect(accepted).toEqual([DEFAULT_FILENAME_TEMPLATE]);
  });

  it.each(candidates.filter((template) => validateTemplate(template).ok))(
    "builds a name the validator accepts and the parser reads back for %s",
    (template) => {
      const defaults = { creator: "JE", source: "LIB", template };

      const name = filenameFromSettings({ catId: "DOORCreak", fxName: "Door Creak" }, defaults);

      expect(validateFilename(name)).toEqual({ ok: true });
      expect(parseFilename(name)).toMatchObject({
        catId: "DOORCreak",
        fxName: "Door Creak",
        userCategory: "JE",
        vendorCategory: "LIB",
      });
    },
  );
});

describe("expandTemplate", () => {
  const values = {
    catId: "DOORCreak",
    fxName: "Door Creak",
    creator: "JE",
    source: "LIB",
    userData: "MKH416",
  };

  it("expands every token", () => {
    const template = FILENAME_TOKENS.map((token) => `{${token}}`).join("_");

    expect(expandTemplate(template, values)).toBe("DOORCreak_Door Creak_JE_LIB_MKH416");
  });

  it("expands the default template", () => {
    expect(expandTemplate(DEFAULT_FILENAME_TEMPLATE, values)).toBe("DOORCreak_Door Creak_JE_LIB");
  });

  it("expands a missing user data to nothing", () => {
    expect(expandTemplate("{catId}_{userData}", { ...values, userData: undefined })).toBe(
      "DOORCreak_",
    );
  });

  it("leaves an unknown token as written", () => {
    expect(expandTemplate("{catId}_{nope}", values)).toBe("DOORCreak_{nope}");
  });

  it("leaves an unclosed brace as written", () => {
    expect(expandTemplate("{catId}_{fxName", values)).toBe("DOORCreak_{fxName");
  });
});

describe("filenameFromSettings", () => {
  const defaults = { creator: "JE", source: "LIB", template: DEFAULT_FILENAME_TEMPLATE };

  it("uses the default creator and source", () => {
    expect(filenameFromSettings({ catId: "DOORCreak", fxName: "Door Creak" }, defaults)).toBe(
      "DOORCreak_Door Creak_JE_LIB",
    );
  });

  it("writes NONE for an empty creator and source", () => {
    expect(
      filenameFromSettings(
        { catId: "DOORCreak", fxName: "Door Creak" },
        { creator: "", source: "  ", template: DEFAULT_FILENAME_TEMPLATE },
      ),
    ).toBe("DOORCreak_Door Creak_NONE_NONE");
  });

  it("produces a name the validator accepts", () => {
    const name = filenameFromSettings({ catId: "DOORCreak", fxName: "Door Creak" }, defaults);

    expect(validateFilename(name)).toEqual({ ok: true });
  });
});

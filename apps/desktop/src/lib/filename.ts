/**
 * Building and validating UCS file names in the inspector.
 *
 * The format is `<cat_id>_<fx_name>_<user_category>_<vendor_category>`, the same one
 * `slate-ucs` builds and parses. Validation splits from the right, so an `fx_name` that
 * contains an underscore still round-trips.
 *
 * A name can also be built from a template, which is the form the settings screen stores.
 * The token set is closed, so a template cannot name a field the builder does not have.
 */

/** The placeholder UCS uses for an empty user or vendor category. */
export const NONE = "NONE";

/** The tokens a filename template may use, in the order the settings screen lists them. */
export const FILENAME_TOKENS = ["catId", "fxName", "creator", "source", "userData"] as const;

/** One token a filename template may use. */
export type FilenameToken = (typeof FILENAME_TOKENS)[number];

/** The template that produces the UCS filename shape. */
export const DEFAULT_FILENAME_TEMPLATE = "{catId}_{fxName}_{creator}_{source}";

/** Whether a name is one of the {@link FILENAME_TOKENS}. */
export function isFilenameToken(value: string): value is FilenameToken {
  return (FILENAME_TOKENS as readonly string[]).includes(value);
}

/** The values a template expands with. */
export interface TemplateValues {
  /** The CatID, for example `DOORCreak`. */
  readonly catId: string;
  /** The human-readable effect name. */
  readonly fxName: string;
  /** The creator ID, or `NONE`. */
  readonly creator: string;
  /** The source ID, or `NONE`. */
  readonly source: string;
  /** The optional user data field. */
  readonly userData?: string | undefined;
}

/** The defaults a filename is built from, which the settings screen stores. */
export interface FilenameDefaults {
  /** The creator ID, or the empty string for none. */
  readonly creator: string;
  /** The source ID, or the empty string for none. */
  readonly source: string;
  /** The template to expand. */
  readonly template: string;
}

/** What a filename is built from. */
export interface FilenameInput {
  /** The CatID the classifier or the user chose. */
  readonly catId: string;
  /** The human-readable effect name. */
  readonly fxName: string;
  /** The optional user data field. */
  readonly userData?: string | undefined;
}

/** The outcome of validating a file name. */
export type FilenameVerdict = { readonly ok: true } | { readonly ok: false; readonly reason: string };

/** The tokens a UCS filename template must use, in order, joined by `_`. */
export const UCS_TEMPLATE_TOKENS = ["catId", "fxName", "creator", "source"] as const;

/**
 * The reason a template that is not the UCS shape is rejected.
 *
 * A template that drops a field, reorders the fields or separates them with anything but an
 * underscore expands to a name {@link validateFilename} rejects. Rejecting the template is
 * the only way to keep "every accepted template round-trips" true.
 */
export const TEMPLATE_SHAPE_REASON =
  "A filename template must be {catId}_{fxName}_{creator}_{source}.";

/**
 * The reason the `userData` token is rejected.
 *
 * A fifth field cannot be told apart from an effect name that contains an underscore, so
 * {@link parseFilename} would mis-split the name. T025 owns the collision and template
 * rules and adds the token with a disambiguation rule.
 */
export const USER_DATA_TOKEN_REASON = "The {userData} token is not available yet.";

/** The parts of a file name. */
export interface FilenameParts {
  /** The CatID, for example `DOORCreak`. */
  readonly catId: string;
  /** The human-readable effect name. */
  readonly fxName: string;
  /** The user category, usually `NONE`. */
  readonly userCategory: string;
  /** The vendor category, usually `NONE`. */
  readonly vendorCategory: string;
}

/** Join the parts into a file name. */
export function buildFilename(parts: FilenameParts): string {
  return [parts.catId, parts.fxName, parts.userCategory, parts.vendorCategory].join("_");
}

/**
 * Split a file name back into its parts.
 *
 * Returns `null` when there are fewer than four fields, because the split is then
 * ambiguous: any guess would silently move text between fields.
 */
export function parseFilename(value: string): FilenameParts | null {
  const fields = value.split("_");
  if (fields.length < 4) {
    return null;
  }
  const [catId = "", ...rest] = fields;
  const vendorCategory = rest.pop() as string;
  const userCategory = rest.pop() as string;
  const fxName = rest.join("_");
  return { catId, fxName, userCategory, vendorCategory };
}

/**
 * Validate a file name as the user types it.
 *
 * `knownCatIds` is the taxonomy the engine reported; when it is empty the CatID check is
 * skipped rather than rejecting every name, because a queue can be reviewed before the
 * taxonomy has loaded.
 */
export function validateFilename(
  value: string,
  knownCatIds: ReadonlySet<string> = new Set(),
): FilenameVerdict {
  const trimmed = value.trim();
  if (trimmed.length === 0) {
    return { ok: false, reason: "A file name cannot be empty." };
  }
  if (trimmed !== value) {
    return { ok: false, reason: "A file name cannot start or end with a space." };
  }
  if (/[\\/:*?"<>|]/.test(trimmed)) {
    return { ok: false, reason: 'A file name cannot contain \\ / : * ? " < > |.' };
  }
  const parts = parseFilename(trimmed);
  if (parts === null) {
    return {
      ok: false,
      reason: "Expected CATID_FxName_UserCategory_VendorCategory.",
    };
  }
  if (parts.catId.length === 0) {
    return { ok: false, reason: "The CatID is missing." };
  }
  if (parts.fxName.length === 0) {
    return { ok: false, reason: "The effect name is missing." };
  }
  if (parts.userCategory.length === 0 || parts.vendorCategory.length === 0) {
    return { ok: false, reason: "Use NONE for an empty user or vendor category." };
  }
  if (knownCatIds.size > 0 && !knownCatIds.has(parts.catId)) {
    return { ok: false, reason: `"${parts.catId}" is not a CatID in this taxonomy.` };
  }
  return { ok: true };
}

/** Every `{token}` in a template, in the order it appears. */
function templateTokens(template: string): readonly string[] {
  return template.match(/\{[^}]*\}/g) ?? [];
}

/**
 * Validate a filename template as the user types it.
 *
 * The token set is closed, so a template that names a field the builder does not have is
 * rejected rather than expanded to an empty string. A brace outside a token is reported as
 * unclosed, because it is a typo the user must see. The shape is fixed to the UCS field
 * order joined by `_`, so every accepted template expands to a name
 * {@link validateFilename} accepts. T025 widens the shape.
 */
export function validateTemplate(template: string): FilenameVerdict {
  const trimmed = template.trim();
  if (trimmed.length === 0) {
    return { ok: false, reason: "A filename template cannot be empty." };
  }
  if (trimmed !== template) {
    return { ok: false, reason: "A filename template cannot start or end with a space." };
  }
  if (/[\\/:*?"<>|]/.test(template)) {
    return { ok: false, reason: 'A filename template cannot contain \\ / : * ? " < > |.' };
  }
  const tokens = templateTokens(template);
  const literal = template.replace(/\{[^}]*\}/g, "");
  if (literal.includes("{") || literal.includes("}")) {
    return { ok: false, reason: "A filename template has an unclosed brace." };
  }
  if (tokens.length === 0) {
    return { ok: false, reason: "A filename template needs at least one token." };
  }
  const names = tokens.map((token) => token.slice(1, -1));
  for (const name of names) {
    if (!isFilenameToken(name)) {
      return { ok: false, reason: `"${name}" is not a filename token.` };
    }
    if (name === "userData") {
      return { ok: false, reason: USER_DATA_TOKEN_REASON };
    }
  }
  const matchesShape =
    names.length === UCS_TEMPLATE_TOKENS.length &&
    names.every((name, index) => name === UCS_TEMPLATE_TOKENS[index]);
  if (!matchesShape || template !== tokens.join("_")) {
    return { ok: false, reason: TEMPLATE_SHAPE_REASON };
  }
  return { ok: true };
}

/**
 * Expand a template with `values`.
 *
 * A token outside the set, or a brace that is not part of a token, is left as written so a
 * caller that skipped {@link validateTemplate} sees the mistake in the name rather than a
 * silently empty field. A missing `userData` expands to nothing.
 */
export function expandTemplate(template: string, values: TemplateValues): string {
  return template.replace(/\{([^}]*)\}/g, (whole, name: string) =>
    isFilenameToken(name) ? (values[name] ?? "") : whole,
  );
}

/**
 * Build a filename from a prediction and the user's defaults.
 *
 * An empty creator or source becomes {@link NONE}, which is the UCS placeholder, so the name
 * keeps its four fields. The template decides which fields appear.
 */
export function filenameFromSettings(input: FilenameInput, defaults: FilenameDefaults): string {
  return expandTemplate(defaults.template, {
    catId: input.catId,
    fxName: input.fxName,
    creator: defaults.creator.trim() || NONE,
    source: defaults.source.trim() || NONE,
    userData: input.userData,
  });
}

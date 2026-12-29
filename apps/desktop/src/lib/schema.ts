/**
 * zod schemas mirroring `packages/contract/openapi.yaml`.
 *
 * Every response the UI receives is parsed through one of these before it reaches a
 * component, so a shape mismatch surfaces as a visible error instead of a blank cell. The
 * schemas are deliberately strict about required fields and lenient about optional ones:
 * the contract marks a field optional only when an older server may omit it.
 */
import { z } from "zod";

/** The contract version this client implements. */
export const SCHEMA_VERSION = 1;

/** The three decisions the classifier can return. */
export const DecisionSchema = z.enum(["confident", "category_fallback", "unknown"]);

/** A decision as a TypeScript union. */
export type Decision = z.infer<typeof DecisionSchema>;

/** One ranked alternative CatID. */
export const AlternativeSchema = z.object({
  cat_id: z.string(),
  category: z.string(),
  subcategory: z.string(),
  cat_short: z.string(),
  confidence: z.number(),
});

/** A category-level score, used by the inspector's category bar. */
export const CategoryScoreSchema = z.object({
  category: z.string(),
  confidence: z.number(),
});

/** Slate fields parsed from a description without running the classifier. */
export const SlateFieldsSchema = z.object({
  raw_text: z.string(),
  description: z.string(),
  project: z.string().nullable().optional(),
  location: z.string().nullable().optional(),
  microphones: z.array(z.string()).optional(),
  mic_types: z.array(z.string()).optional(),
  mic_setup: z.array(z.string()).optional(),
  recorder: z.string().nullable().optional(),
  sample_rate: z.number().int().nonnegative().nullable().optional(),
  bit_depth: z.string().nullable().optional(),
  take: z.string().nullable().optional(),
  scene: z.string().nullable().optional(),
  slate: z.string().nullable().optional(),
  perspective: z.array(z.string()).optional(),
  date: z.string().nullable().optional(),
  creator: z.string().nullable().optional(),
  notes: z.string().nullable().optional(),
  unparsed: z.array(z.string()).optional(),
});

/** One prediction, as returned by `POST /predict`. */
export const PredictionSchema = z.object({
  text: z.string().optional(),
  description: z.string().optional(),
  cat_id: z.string(),
  category: z.string(),
  subcategory: z.string(),
  cat_short: z.string(),
  category_full: z.string(),
  confidence: z.number(),
  category_confidence: z.number().optional(),
  decision: DecisionSchema,
  alternatives: z.array(AlternativeSchema).optional(),
  categories: z.array(CategoryScoreSchema).optional(),
  fx_name: z.string().optional(),
  keywords: z.array(z.string()).optional(),
  filename: z.string(),
  is_unknown: z.boolean().optional(),
  slate: SlateFieldsSchema.optional(),
});

/** The `/predict` envelope. */
export const PredictResponseSchema = z.object({
  schema_version: z.number().int(),
  predictions: z.array(PredictionSchema),
});

/** The `/parse` envelope. */
export const ParseResponseSchema = z.object({
  schema_version: z.number().int(),
  slates: z.array(SlateFieldsSchema),
});

/** One UCS entry, as returned by the taxonomy routes. */
export const TaxonomyEntrySchema = z.object({
  cat_id: z.string(),
  category: z.string(),
  subcategory: z.string(),
  cat_short: z.string(),
  explanation: z.string().optional(),
});

/** The `/taxonomy/search` envelope. */
export const TaxonomySearchResponseSchema = z.object({
  schema_version: z.number().int(),
  entries: z.array(TaxonomyEntrySchema),
});

/** The `/taxonomy/{cat_id}` envelope. */
export const TaxonomyEntryResponseSchema = z.object({
  schema_version: z.number().int(),
  entry: TaxonomyEntrySchema,
});

/** The `/shutdown` envelope. */
export const ShutdownResponseSchema = z.object({
  schema_version: z.number().int(),
  ok: z.boolean(),
});

/** One audio file a folder scan found. */
export const ScannedFileSchema = z.object({
  path: z.string(),
  name: z.string(),
});

/** A path the scan skipped, with a stable reason identifier. */
export const SkippedPathSchema = z.object({
  path: z.string(),
  reason: z.string(),
});

/** A directory the scan could not list. */
export const UnreadablePathSchema = z.object({
  path: z.string(),
  message: z.string(),
});

/** The `scan_folder` reply. */
export const ScanReplySchema = z.object({
  root: z.string(),
  files: z.array(ScannedFileSchema),
  skipped: z.array(SkippedPathSchema),
  unreadable: z.array(UnreadablePathSchema),
});

/** The stream parameters a header probe reports. */
export const ProbeSourceSchema = z.object({
  format: z.string(),
  sample_rate: z.number().int(),
  channels: z.number().int(),
  layout: z.string(),
  bits_per_sample: z.number().int().nullable(),
  duration_seconds: z.number().nullable(),
});

/** The `probe_file` reply. */
export const ProbeReplySchema = z.object({
  path: z.string(),
  source: ProbeSourceSchema,
});

/** The `pick_folder` and `pick_file` reply: the chosen path, or `null` when cancelled. */
export const PickReplySchema = z.object({
  path: z.string().nullable(),
});

/** One timed span of speech in a transcript. */
export const TranscriptSegmentSchema = z.object({
  start_ms: z.number().int().nonnegative(),
  end_ms: z.number().int().nonnegative(),
  text: z.string(),
});

/** The `transcribe` reply. */
export const TranscriptSchema = z.object({
  segments: z.array(TranscriptSegmentSchema),
});

/** One planned rename, carrying the skip identifier and reason only when the row is blocked. */
export const RenamePlanEntrySchema = z.object({
  from: z.string(),
  to: z.string(),
  skip: z.string().min(1).nullable().optional(),
  reason: z.string().nullable().optional(),
});

/** The `rename_plan` reply. */
export const RenamePlanReplySchema = z.object({
  directory: z.string(),
  entries: z.array(RenamePlanEntrySchema),
  actionable: z.number().int().nonnegative(),
  blocked: z.number().int().nonnegative(),
});

/** The `rename_apply` reply. */
export const RenameApplyReplySchema = z.object({
  renamed: z.number().int().nonnegative(),
  blocked: z.number().int().nonnegative(),
  journal: z.string(),
});

/** The `rename_undo` reply. */
export const RenameUndoReplySchema = z.object({
  restored: z.number().int().nonnegative(),
  already_restored: z.number().int().nonnegative(),
});

/** The `export_write` reply: the byte count, which crosses IPC as a number. */
export const ExportReplySchema = z.number().int().nonnegative();

/** Model identity, shown in the About panel. */
export const ModelInfoSchema = z.object({
  name: z.string(),
  version: z.string(),
  source: z.string().optional(),
  manifest_verified: z.boolean().optional(),
  manifest_error: z.string().nullable().optional(),
  path: z.string().nullable().optional(),
});

/** Request caps the server advertises. */
export const LimitsSchema = z.object({
  max_texts: z.number().int().optional(),
  max_body_bytes: z.number().int().optional(),
  max_top_k: z.number().int().optional(),
});

/** The `/health` payload. */
export const HealthSchema = z.object({
  schema_version: z.number().int(),
  status: z.literal("ok"),
  warm: z.boolean(),
  ttucs_version: z.string(),
  ucs_version: z.string(),
  model: ModelInfoSchema,
  offline: z.boolean(),
  device: z.string().optional(),
  unknown_threshold: z.number(),
  category_threshold: z.number(),
  top_k: z.number().int().optional(),
  limits: LimitsSchema.optional(),
});

/** A parsed prediction. */
export type Prediction = z.infer<typeof PredictionSchema>;
/** A parsed health payload. */
export type Health = z.infer<typeof HealthSchema>;
/** A parsed taxonomy entry. */
export type TaxonomyEntry = z.infer<typeof TaxonomyEntrySchema>;
/** Parsed slate fields. */
export type SlateFields = z.infer<typeof SlateFieldsSchema>;
/** One audio file a folder scan found. */
export type ScannedFile = z.infer<typeof ScannedFileSchema>;
/** A path the scan skipped. */
export type SkippedPath = z.infer<typeof SkippedPathSchema>;
/** A directory the scan could not list. */
export type UnreadablePath = z.infer<typeof UnreadablePathSchema>;
/** A parsed folder scan. */
export type ScanReply = z.infer<typeof ScanReplySchema>;
/** The stream parameters a header probe reports. */
export type ProbeSource = z.infer<typeof ProbeSourceSchema>;
/** A parsed header probe. */
export type ProbeReply = z.infer<typeof ProbeReplySchema>;
/** A parsed picker reply. */
export type PickReply = z.infer<typeof PickReplySchema>;
/** One timed span of speech. */
export type TranscriptSegment = z.infer<typeof TranscriptSegmentSchema>;
/** A parsed transcription. */
export type Transcript = z.infer<typeof TranscriptSchema>;
/** One planned rename. */
export type RenamePlanEntry = z.infer<typeof RenamePlanEntrySchema>;
/** A parsed rename plan. */
export type RenamePlanReply = z.infer<typeof RenamePlanReplySchema>;
/** A parsed rename apply. */
export type RenameApplyReply = z.infer<typeof RenameApplyReplySchema>;
/** A parsed rename undo. */
export type RenameUndoReply = z.infer<typeof RenameUndoReplySchema>;
/** The byte count an export wrote. */
export type ExportReply = z.infer<typeof ExportReplySchema>;

/**
 * Whether the server's contract version is one this client implements.
 *
 * The runtime gate is the integer, not the OpenAPI document: a server that speaks a newer
 * version may have changed a field's meaning without changing its name.
 */
export function isSupportedSchemaVersion(version: number): boolean {
  return version === SCHEMA_VERSION;
}

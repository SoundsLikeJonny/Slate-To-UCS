---
type: fixed
---

`apps/desktop/src/lib/schema.ts` now matches `packages/contract/openapi.yaml`. `SlateFieldsSchema`
carries the contract's fields with `raw_text` and `description` required, and `TaxonomyEntrySchema`
carries `cat_id`, `category`, `subcategory` and `cat_short` with an optional `explanation`. Before
this, `EngineClient.parse`, `searchTaxonomy` and `taxonomyEntry` rejected every real reply, and a
prediction carrying a slate failed too.

`ipcFetch` answers 400 instead of throwing for a malformed `%` escape in `GET /taxonomy/{cat_id}`,
and for a `POST /parse` body whose `texts` is absent, empty or not a list of strings. An empty
`limit` on `GET /taxonomy/search` now takes the default of 20 instead of becoming 0. The picker
routes validate their reply through `PickReplySchema`, so a reply that is not a path reaches the UI
as a `schema` failure rather than as a cancelled dialog.

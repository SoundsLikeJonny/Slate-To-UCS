---
type: added
---

`POST /shutdown` now routes over IPC. The contract declares six engine routes and `ipcFetch`
answered five, so `EngineClient.shutdown()` received a 404 from the shim. `slate-shell` gains a
`shutdown` wrapper that calls the client and reports the contract reply, the Tauri shell exposes it
as a command, and `ipcFetch` routes `POST /shutdown` through the same reply validation the other
routes use. The client returns only after a 200 and discards the body, so `ok` reports that the
engine accepted the stop rather than echoing a field the client never parsed.

The inspector now loads the taxonomy at startup. `loadTaxonomy` asks `/taxonomy/search` for the
list form once health reports the engine healthy, and reports whether the reply was truncated,
because the contract caps that route at 100 entries and the taxonomy holds 753 CatIDs. A truncated
list is not fed into the filename CatID check, so a correct CatID that sorts past the first 100 is
no longer reported as unknown. A failed load leaves the window usable with an empty taxonomy and
does not take the status bar down.

An unknown `schema_version` now shows as its own status instead of as an unreachable engine. The
status bar names the version the engine speaks and the version this client supports, and says to
update Slate-To-UCS or point it at a matching `ttucs`. The refusal is recognised from both the
HTTP client's wording and the shell's `schema_mismatch` kind, so it reaches the UI on the shipping
IPC path rather than only over plain HTTP. A shape mismatch is still reported as a schema failure
and is not read as a version refusal.

`GET /taxonomy/search` now accepts an empty `q` as the list form the contract documents, and
answers 400 when `q` is absent, which the contract marks required. The `limit` parameter is
enforced against the contract's range of 1 to 100 instead of only rejecting a negative value.

# Driving the desktop UI in a browser

How an agent clicks the real interface instead of reasoning about it from tests. The UI is a
plain Vite app, and `apps/desktop/src/main.tsx` builds its `EngineClient` from the `endpoint` and
`token` query parameters whenever the page is not inside Tauri. A browser tab therefore exercises
the real components against a real HTTP server, with no Tauri build, no GTK or WebKit headers and
no window.

## Start the two servers

```bash
export PATH="/tmp/node/bin:$HOME/.cargo/bin:$PATH"
cd apps/desktop
pnpm dev
```

```bash
python3 tools/ui_harness/engine.py --port 8799 --token stub-token
```

`pnpm dev` binds 5173 with `strictPort`, so a second run fails loudly instead of moving. The stub
answers the routes `apps/desktop/src/lib/engine.ts` calls, with the envelopes
`packages/contract/openapi.yaml` declares, so every zod schema in `schema.ts` parses.

## Open the page

```bash
agent-browser --session <name> open \
  "http://127.0.0.1:5173/?endpoint=http%3A%2F%2F127.0.0.1%3A8799&token=stub-token"
agent-browser --session <name> snapshot -i
agent-browser --session <name> click @eN
```

Take a fresh snapshot after every click: refs do not survive a re-render.

## Three things that must be true

| requirement | why |
|---|---|
| a Linux browser | `agent-browser install` puts Chrome in `~/.agent-browser/browsers`. Windows Chrome binds CDP to Windows loopback, which WSL cannot reach |
| CORS on the stub | the engine sends no CORS headers by design, so a page on another origin gets `TypeError: Failed to fetch`. The stub answers `OPTIONS` and sends `access-control-allow-*`; the product must not |
| `/pick/folder` and `/scan` in the stub | `Scan folder` asks the engine for the dialog and the listing, so a stub without them leaves the queue empty |

## What a full pass looks like

| action | expected |
|---|---|
| `Scan folder` | three rows, `1 skipped · 0 unreadable`, durations from `/probe` |
| `Transcribe` | `3 / 3 transcribed`, then Predict runs on its own: `3 / 3 predicted` |
| badges | Confident 2, Category only 1, Unknown 0 |
| a filter button | the list narrows to the matching rows |
| `Cancel` with `--transcribe-delay 3` | `2 / 3 transcribed`, the third row back to `pending`, Predict on the two done rows |

The stub returns one sentence for every file, so every row classifies the same way. That is the
stub, not the product.

## Stop

```bash
agent-browser --session <name> close
```

Stop the Vite and stub processes too. Neither exits on its own, and a leftover listener on 5173
makes the next `pnpm dev` fail on `strictPort`.

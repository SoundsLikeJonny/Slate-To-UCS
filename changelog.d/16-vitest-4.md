---
type: changed
---

Bump `vitest` from 3.2.7 to 4.1.11. Vitest 4 no longer accepts the `test` key on Vite's
`UserConfigExport`, so `apps/desktop/vite.config.ts` now takes `defineConfig` from
`vitest/config`; without that the typecheck and build fail with TS2769.

---
type: added
---

`cargo xtask contract-check` and `cargo xtask contract-gen`, plus a `check-contract` recipe in
`just check` and a `contract drift` job in CI. The check asserts three things: the digest of
`packages/contract/openapi.yaml` matches the pin in `packages/contract/gen/contract.sha256`, every
schema property has a field in the struct of the same name in
`crates/slate-engine/src/types.rs`, and the generator reproduces `packages/contract/gen/ts/` byte
for byte. `--no-gen` runs the first two, so `check-contract` holds on a host without `pnpm`;
`check-contract-gen` runs the generator.

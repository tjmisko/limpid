# 12 limpid-platform: dirs

Phase 3. Depends on: 11.

Create `crates/limpid-platform` (`unix.rs` now, `windows.rs` in 16). It is
the only crate with `cfg(target_os)`. `limpid-core` stays OS-free and takes
paths and streams from callers.

Move every `XDG_*` / `HOME` lookup (`settings.rs`, `grammars.rs`,
`math/cache.rs`, `render.rs`, `limpid`, `limpid-view`, `limpid-host`) behind
`dirs::{config, cache, data, runtime}`. Core functions take a `&Path`.

## Evals
- E-test, E-smoke; `rg 'XDG_|var_os\("HOME"' crates` matches only
  `limpid-platform`.

## Done
One place decides where config, cache, data and runtime live.

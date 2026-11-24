# 15 Portable core

Phase 3. Depends on: 13, 14.

- Move `bridge*.rs` into a new Unix-only `limpid-bridge` crate.
- Make `limpid-host` a Linux-only build.
- `choose_viewer` errors clearly on HTML-only pages when there is no host.
- Remove `libc` from `limpid-core`.

## Evals
- E-test, E-smoke; `limpid bridge serve` still works on Linux;
  `rg 'os::unix|libc::|cfg\(unix\)' crates/limpid-core/src` matches only tests.
- `cargo check -p limpid-core --target x86_64-pc-windows-gnu` passes.

## Done
`limpid-core` builds for Windows.

# 14 limpid-platform: local sockets

Phase 3. Depends on: 12.

Replace `UnixStream`/`UnixListener` in `transport.rs`, `limpid-view/serve.rs`
and `limpid` with `ipc::{bind, connect, address}` on the `interprocess`
crate. Framing in `transport.rs` takes any `Read + Write`. The same-user
check (three `SO_PEERCRED` copies) moves into `ipc::bind`.

## Evals
- E-test, E-smoke; a unit test round-trips a handoff over in-memory streams.

## Done
`transport.rs` has no OS types.

# 16 Windows backend

Phase 3. Depends on: 15.

Add `limpid-platform/src/windows.rs`: `%APPDATA%`/`%LOCALAPPDATA%` dirs,
named pipes (owner-only by default), `DETACHED_PROCESS |
CREATE_NEW_PROCESS_GROUP`, `cmd /C`, Win32 clipboard. Agent integrations
that listen for wake signals (`integrations/pi/read.ts`, Claude Code
`register.ts`) use a pipe name on Windows. `find_binary` tries `PATHEXT`.

## Evals
- `cargo check -p limpid -p limpid-view -p limpid-core --target
  x86_64-pc-windows-gnu` passes.
- On Windows: `limpid page.md` opens a window; a second call reuses it.

## Done
`limpid` and `limpid-view` build and run on Windows.

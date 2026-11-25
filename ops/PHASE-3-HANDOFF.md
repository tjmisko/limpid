# Phase 3 handoff

Paused after task 15, with task 16 partially done. Phase 2 is complete and
committed. `main` is clean; the partial task 16 work is in a stash.

## Commits

```
3c7bf9a feat(ops-15): Portable core
e8339a1 feat(ops-14): limpid-platform: local sockets
896462b feat(ops-13): limpid-platform launch, shell, clipboard, files
ed03692 feat(ops-12): limpid-platform dirs
5665874 feat(ops-11): Tests use temp dirs
52cb4b4 chore(ops): serialise timing tests, gate 15+ on the windows check, track phase 3 follow-ups
6249e52 fix(feedback): hide the mode label on native boxes
1b8fcb9 feat(ops-10): Typing in page history   (end of Phase 2)
```

## State

`.pi/ops/state.json` (git-ignored) has 11–15 `done`, 16 `pending` with
`attempts: 0`, 17–20 `pending`. Task 16 was reset because its implementer was
cancelled mid-run; the edits it had made are stashed.

## Task 16 partial work

`stash@{0}` — "wip(ops-16): partial Windows backend, compiles on linux and
windows target".

Contents: `crates/limpid-platform/src/windows.rs` (named pipes with an
owner-only security descriptor, clipboard, `PATHEXT`, detached spawn),
`limpid-platform` manifest/lib/unix, `limpid-core` `transport.rs` and
`math/mod.rs`, and the Windows pipe path in `integrations/pi/read.ts`,
`integrations/claude-code/hooks/register.ts` and its test.

It compiles: `cargo check --workspace` and
`cargo check -p limpid-platform --target x86_64-pc-windows-gnu` both pass.
It has not been evaluated. Either resume it or start clean:

```bash
git stash pop      # continue the partial work
git stash drop     # discard it and let task 16 run from scratch
```

## Preflight tooling (already committed)

`scripts/ops-eval` now:
- runs tests with `RUST_TEST_THREADS=1` (timing tests flaked under parallel
  load in Phase 2);
- runs `cargo check -p limpid-core -p limpid -p limpid-view --target
  x86_64-pc-windows-gnu` for tasks 15–20.

`ops/PHASE-3-FOLLOWUPS.md` tracks the checks that cannot pass on this Linux
machine (Windows runtime, CI green, herdr, Phase 2 manual smoke).

## Resuming

The harness is `.pi/ops/next-task.js`, one task per call:

```js
// @options: {"timeout_ms": 3600000, "max_output_tokens": 8000}
const src = await tools.read({ path: "/home/tjmisko/Projects/limpid/.pi/ops/next-task.js" });
return await eval(src);
```

Order: 16 → 17 → 18 → 19 → 20. Inspect each result, retry once on `pending`,
stop on `blocked`. After 19 run `scripts/ops-redeploy --restart-host`.

## Gotchas

- **Author comments.** The task 12 and 13 implementers reworded author
  comments to satisfy `rg` checks; the evaluator rejected both. Fix by
  restoring the exact wording from `git show HEAD:<file>` and keep the code
  change. The `rg` eval is allowed to match pre-existing author comments.
- **Flaky tests.** `codex_integration` hits an `ETXTBSY` race under
  parallelism; serialized tests pass. A leaked `target/debug/limpid-view` can
  hold the runtime socket and fail `limpid` CLI tests — check
  `pgrep -a -f limpid-view` before blaming a change.
- **Blocked tasks** must be reset by hand (`status: pending`, `attempts: 0`)
  before `next-task.js` will pick them up again.
- **Config** is `mode = "nvim"` in
  `~/linux-config/common/.config/limpid/config.toml` (symlinked from
  `~/.config/limpid/config.toml`). Native boxes no longer draw the mode label.
- **Windows cross-checks** need the installed `x86_64-pc-windows-gnu` target,
  `x86_64-w64-mingw32-gcc` and the linker config in `~/.cargo/config.toml`.

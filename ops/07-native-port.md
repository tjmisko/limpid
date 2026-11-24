# 07 Native editor port

Phase 2. Depends on: 06.

## Behaviour
- `[editor] mode = "native"` (default) or `"nvim"` (Linux only, current
  behaviour).
- Replies, comments and block edits work with no nvim installed.

## Design
- `NativePort` implements `EditorPort` (`feedback/boxes.rs`) over a
  `TextBox`, draws into the same `Grid`, emits the same `EditorEvent`s.
- Keys come from winit directly, not nvim key notation.
- `<C-s>` emits `Save`. Leaving the box emits `Quit { discard: false }`.

## Evals
- E-test: the existing feedback tests pass with `NativePort`.
- Manual: with nvim removed from `PATH`, E-smoke.

## Done
The default editor needs no nvim.

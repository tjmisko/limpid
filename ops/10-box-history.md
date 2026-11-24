# 10 Typing in page history

Phase 2. Depends on: 01, 07.

## Behaviour
- Typing in a native box records into the page history from 01, one step
  per word or pause.
- Undo and redo work inside a box and across closing and reopening it.
- `<C-z>` / `<C-S-z>` inside a box use the same history.

## Evals
- E-test, with tests: undo inside a box; undo after reopening; redo.

## Done
One history covers typing and every page edit.

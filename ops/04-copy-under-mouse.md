# 04 Copy under the mouse

Phase 1. Depends on: none.

## Behaviour
- `<C-c>` on the page copies the block under the mouse pointer. If the
  pointer is over no block, it copies the focused block.
- With a selection, `<C-c>` copies the selection.

## Evals
- E-test, with a test that `<C-c>` picks the block under a given position.

## Done
`<C-c>` copies what the pointer is over.

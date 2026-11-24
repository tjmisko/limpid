# 01 Page-wide undo/redo

Phase 1. Depends on: none.

There is no undo today. Add one history for the whole page.

## Behaviour
- `u` / `<C-z>` undo; `U` / `<C-r>` / `<C-S-z>` redo. New actions `undo`
  and `redo` in `nav/keymap.rs`, remappable like the rest.
- Covers creating, editing and deleting replies and comments, and block
  edits (`e`), on any block including the agent's.
- Undoing a block edit removes it completely: its diff is no longer sent.
- A saved nvim box counts as one step.
- History lasts while the page is open; it is not kept after close.

## Design
- `History` in `Feedback`: two stacks of `Edit { before, after }`.
- Reply/comment edits snapshot the affected `Pending` entry.
- Block edits record the source range with old and new text; undo writes the
  old text back through the same path `e` uses, so the diff disappears.
- A new edit clears the redo stack.

## Evals
- E-test, with unit tests: undo/redo for create, edit, delete of a reply, a
  comment, and a block edit; redo cleared by a new edit.
- Manual: edit an agent block, undo, close; the agent gets no diff.

## Done
Every edit on the page can be undone and redone with the keys above.

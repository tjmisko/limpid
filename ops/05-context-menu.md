# 05 Right-click menu

Phase 1. Depends on: 01, 03, 04.

## Behaviour
- Over a block: Copy, Copy as Markdown, Comment, Edit block (any block,
  including the agent's).
- Over a question: Answer.
- Over a reply or comment: Edit, Delete.
- Over a selection: Copy, Comment on selection.
- Click an item or use arrows and `Enter`; `Esc` or a click outside closes
  it.

## Design
- A small menu drawn by `paint.rs`, opened from `MouseButton::Right` in
  `page/mouse.rs`. Each item runs an existing action.

## Evals
- E-test, with tests that each item runs the same action as its key.
- Manual check of each menu.

## Done
Every listed item works.

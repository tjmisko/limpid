# 06 TextBox

Phase 2. Depends on: none.

A pure text buffer for the native editor. No I/O, no drawing.

## Behaviour
- Typing, `Backspace`, `Delete`, `Enter`, arrows, `Home`/`End`.
- `<C-Left>`/`<C-Right>` move by word, `<Shift>` plus a move extends the
  selection, `<C-Backspace>` deletes a word, `<C-a>` selects all.
- Cut, copy, paste with a given clipboard string.
- `Esc` leaves the box and keeps the text; `q` is a letter.

## Design
- `String` plus cursor and selection anchor as byte offsets, moved on
  grapheme boundaries.
- Hit-test helpers (offset from row/column) for task 08.

## Evals
- E-test, with a unit test for each key above, including multi-byte text.

## Done
`TextBox` covers every listed key, with tests.

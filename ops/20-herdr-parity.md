# 20 Herdr parity

Depends on: 05, 05b, 13.

Herdr keeps its own interaction model in `main.js`. Bring it level with
`limpid-view`.

## Behaviour
- Undo/redo of replies and comments, over herdr's pending state.
- `x`/`dd` cut, `p`/`P` paste, as in 03.
- Block edit (`e`) through a core `page edit-block`, using
  `replace_block_with_feedback`. Undo writes the old text back through it.
- Right-click menu with the items from 05.
- Clipboard images through `limpid-core clipboard image` (after 13); drop
  `PASTE_IMAGE`.

## Not planned
- Math, mermaid, highlighting and HTML pages. Herdr renders with
  `TextView.markdown`.

## Evals
- E-test, with tests for `page edit-block`.
- Manual check of each item in herdr.

## Done
Every item above works in herdr.

# 03 Cut and paste comments

Phase 1. Depends on: 01.

## Behaviour
- `x` and `dd` on a reply or comment delete it and put its text on the
  system clipboard. On an agent block they do nothing (status message).
- `p` / `P` paste the clipboard as a fresh comment below / above the
  focused block. On a question, `p` / `P` set its answer.
- `x`, move, `p` moves a comment.
- Each cut and paste is one history step.

## Design
- New actions `delete_line` (`d d`), `paste_below` (`p`), `paste_above`
  (`shift+p`); `delete_comment` also copies.
- Clipboard read and write go through one small module, moved into
  `limpid-platform` in task 13.

## Evals
- E-test, with tests: cut then paste moves a comment; paste on a question
  sets the answer; agent blocks refuse `x`/`dd`; undo restores a cut.

## Done
`x`, navigate, `p` moves a comment, and the text is on the clipboard.

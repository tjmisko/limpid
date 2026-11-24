# 05b Page contract

Phase 1. Depends on: 02.

Herdr is a separate front end over `limpid-core page`. The parts that lose or
duplicate feedback live in core, once, with tests.

## Behaviour
- Send once: core records a hash of the last delivered feedback in the page
  meta. `page close` saves, then delivers only if the feedback changed.
  Herdr's `sent` flag goes away.
- Remote pages: `page close` takes the `send_remote` path and waits until the
  session accepts. Herdr shows "sending" and closes the pane after.
- `page save` prints the saved comment keys, old and new. Herdr stops
  matching new comments by text.
- `page blocks` gives the stop list and each comment's anchor stop.
  `model.js` keeps UTF-16 offsets and row building only.
- Input comes from a file argument, not stdin.

## Design
- `limpid-view` `Feedback::close()` and `page close` call the same core
  function.
- Herdr keeps the detached send only for when herdr closes the pane itself.

## Evals
- E-test, with tests for `page_cmd`: save returns keys; close wakes a test
  listener once; a second close without changes does not; close with no
  feedback does not; remote close waits for acceptance.
- Manual: herdr, comment, `q`, reopen, `q`; the agent hears once.

## Done
Saving and sending behave the same from `limpid-view` and herdr.

# 09 Autosave

Phase 2. Depends on: 02, 05b, 07.

## Behaviour
- No save step. The draft is written about 500 ms after typing stops, when
  the box loses focus, and on close. `<C-s>` writes now.
- Autosave never wakes the agent (see 02).

## Design
- A debounce deadline in `Feedback`, checked on the existing tick. Writes go
  through `save_locally`; unchanged text skips the write.

## Evals
- E-test, with tests: one write after a burst of typing; no write without
  changes; no wake.

## Done
Text in an open box survives a `kill -9` a second after typing.

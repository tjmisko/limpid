# 02 Send on close

Phase 1. Depends on: none.

Today feedback is sent by `write_and_send`; closing the window drops the
page without sending.

## Behaviour
- Saving is local only and never wakes the agent.
- Closing the page normally sends: `q`, the window close button, `SIGTERM`
  or `SIGINT`. Sends once, and only if there is feedback.
- A crash or kill sends nothing; the saved draft is on disk and nothing is
  lost.
- An open box is saved before sending.

## Design
- One `Feedback::close()`: save locally, then `send()` / `send_remote()`.
- Call it from `Quit`, `WindowEvent::CloseRequested`, and a signal handler
  that asks the event loop to close every window.
- Keep `:wq`-style commands working as aliases for close.

## Evals
- E-test, with tests: saving does not wake a test listener; closing wakes it
  once; closing with no feedback does not.
- Manual: `kill -9` the viewer mid-edit; reopen; the draft is there.

## Done
The agent hears exactly once per page, when it closes normally.

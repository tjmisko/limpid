> Since 2026-12-01 the picker is `/read ?`; the `/fread` command this spec
> describes is gone.

# 21 — Several reads per session: reliable feedback, a delivery log, and `/fread`

Branch: `feat/multi-read` (worktree `~/.worktrees/limpid/feat/multi-read`).
Status: spec, decisions settled (see the end of this file). Ready for implementers.

## Problem

1. A user opens `/read 3` and `/read 8` from the same Claude Code session. Both
   windows share the session's `feedback_sock`, and the user wants to send
   feedback from each window separately. Some feedback seems to get lost.
2. When the user is looking for one particular response, they type `/read 1`,
   `/read 2`, `/read 3` and so on until they find it. They want a single picker
   over the whole conversation, with a preview.
3. There is no way to see which saved feedback never reached an agent.

## How it works today (read this first)

- `integrations/claude-code/hooks/register.ts`: `/read SPEC` sends
  `{model, session_id, messages, feedback_sock}` on stdin to
  `limpid-core claude SPEC`, then runs `limpid --source-backed PAGE`.
  `ensureListener` binds one Python listener per session id at
  `$XDG_RUNTIME_DIR/limpid/claude-<session>.sock`. When a frame arrives, the
  listener prints it, the plugin calls `$.prompt.submit`, and then the plugin
  acks on a second connection. The listener waits **1.5 s** for that ack. If
  the ack does not come, it closes the connection without answering.
- `crates/limpid-core/src/main.rs` `write_agent_page`: the page is named
  `claude-<blake3(agent, session, spec, content_hash)[..16]>.html`, with `.md`
  and `.meta.json` beside it. The meta holds `turn_spec`, `feedback_sock`,
  `session_id` and `cwd`. Pages that have the same spec and the same content
  share one file.
- `crates/limpid-view/src/feedback/mod.rs` sends feedback through
  `close` → `finish_close` → `send` → `limpid_core::replies::deliver_changed_with`
  → `deliver_or_wake_with` (`crates/limpid-core/src/replies.rs:1333`). That
  function tries the socket first and falls back to the reply command (typing
  into `$LIMPID_PANE`). After a successful send, `record_delivered` writes
  `delivered_hash` into the meta.
- `prune_agent_pages` never removes a page that has feedback. Recents
  (`crates/limpid-core/src/recent.rs`) holds 50 paths and drops any that no
  longer exist.
- `crates/limpid-view/src/window.rs` `open` (line 387) always opens a new
  window. Nothing checks whether that page is already open.

## Ways feedback gets lost today

| # | Path | What happens |
|---|------|--------------|
| D1 | The listener's 1.5 s ack wait runs out: `$.prompt.submit` is slow or blocks while the agent is mid-turn, or two submits race | `send_feedback` gets no answer, so it falls back to the pane. With no pane, the send fails. |
| D2 | The listener answers `{"ok":false}` | It falls back to the pane, the same as D1. |
| D3 | The fallback fails too | `finish_close` turns `Failed` into `Done(error)` (`feedback/mod.rs:1516-1520`), so **the window closes**. The feedback is on disk, but nothing tells the user that the agent never got it. This is the most likely cause of what the user saw. |
| D4 | A `/clear` happens, or the session id changes, after a page was opened | `ensureListener` stops the old listener, so the page's socket is dead. D3 follows. |
| D5 | `/read 0` is run twice with no new response in between | The same `.html` opens in **two windows**. Both write one replies sidecar, and each window keeps its own `pending` state. Check whether `replies::save_pending` merges with what is on disk or overwrites it. |
| D6 | The message says `turn 3`, but by the time it arrives, turn 3 means a different response | The agent cannot tell which response the feedback is about. |
| D7 | `send` runs on the event loop with a 2 s timeout | The UI freezes while it waits. |

The user's rule for this work: **losing feedback is worse than a duplicate
prompt.** Do not build retries now. Leave the current socket → pane fallback
chain as it is. Never let feedback disappear without a trace: keep the window
open when delivery fails, and log every attempt so that missed feedback is
easy to find afterwards.

## Feature A — reliable feedback from several windows

### A1. Each page opens in only one window (D5)

- In `App::open` (`window.rs`), canonicalize `request.path`. If a window
  already shows that path as its current buffer, focus that window and return.
  If the path is a buffer of some window but not its current one, switch that
  window to it and focus it.

### A2. Name each response unambiguously, and link the page (D6, D4)

- `write_agent_page` writes three more fields into the meta:
  - `turn_ordinal`: the response's position counted from the start of the
    session, starting at 1. A range stores `turn_ordinals` instead.
  - `turn_excerpt`: the first non-empty line of the response, at most 80
    characters, with Markdown markers removed.
  - `turn_at`: the response's timestamp, when it is known (see B1).
- `compose_for_page` starts the message with a link to the page:
  `[turn 3 · response #12 · "First line of it…"](file:///…/claude-xxxx.html)`.
  This line is how feedback sent after a `/clear` into the current
  conversation still points back to its original response (the user's answer
  to Q3).
  - If `feat/copy-feedback` has been merged by then, reuse its link helper,
    which builds the `[path](file://…)` link used by `Y`/`F`.
  - Meta files that predate these fields produce a link labelled `turn N`.
- Add the new fields to `PageMeta` (`crates/limpid-core/src/page_meta.rs`)
  with `#[serde(default)]`.

### A3. Send on a worker, never close on failure, log every attempt (D3, D7)

- Move `send` onto a worker thread, the way `push_remote` already works
  (`feedback/mod.rs:983`). It reuses `pushes.inflight` and `pushes.close`.
  While a send is in flight, the status line says `sending…`, and a second
  `:wq` answers "already sending".
- The local path switches to `transport::send_feedback_checked`, so that
  the outcome reaches the log. Keep the current fallback chain:

  | Socket outcome | Next step |
  |---|---|
  | `Accepted` | Done (`via: socket`) |
  | `NotDelivered`, `Refused`, `Uncertain` | Try the reply command, as today. If it works, done (`via: pane`). If it fails, delivery failed. |

  A new
  `replies::deliver_changed_checked(request, title, command, wait) -> DeliveryReport`
  returns `{ via: Socket|Pane|None, socket_outcome, error }`. Keep
  `deliver_changed_with` as a thin wrapper for the CLI callers.
- **When delivery is done**, call `record_delivered`, append to the log (A4),
  and close the window.
- **When delivery fails**, the window **stays open**. A small error in the
  bottom bar reads `disconnected from agent session` (muted red, persistent,
  not a flash), and the full error goes in the log. `:q` closes the window and
  leaves the feedback on disk. A later `:wq` tries again. Do not raise a
  desktop notification.
- The send-side wait goes up to 10 s, because it no longer blocks the UI.

### A4. Delivery log

- Every send attempt appends one JSON line to
  `<data_dir>/deliveries.jsonl` (`Paths::data_dir`, next to `recent`):
  ```json
  {"at":"2026-11-28T21:04:11Z","page":"/…/claude-ab12.html","agent":"claude",
   "session_id":"…","turn_ordinal":12,"feedback_hash":"…",
   "via":"socket|pane|none","socket":"accepted|refused|uncertain|not_delivered|absent",
   "error":null}
  ```
  Append with `O_APPEND` and one `write` per line, so that two viewer
  processes cannot interleave lines. Keep about the last 5,000 lines: on
  startup, trim the file only when it is larger than 2 MB.
- The meta also stores the last attempt, as
  `last_delivery: {at, via, error}`, so the picker can show it without reading
  the log.
- A new command, `limpid-core unsent [--json]`, scans the agent-page cache
  and prints every page whose saved feedback hash is not its `delivered_hash`:
  the time of the newest feedback, the title, the session, the last error and
  the path. This works without the log, because pages with feedback are never
  pruned. The log adds the history of attempts.

### A5. Listener side (D1, D4) — `register.ts`

- Submit frames through one queue (a promise chain), so that frames from
  several windows are submitted one after another. Each frame is acked after
  its own `submit` settles.
- The ack wait goes from 1.5 s to 9 s, so it stays under the new 10 s
  send-side wait.
- **Find this out before coding:** what `$.prompt.submit` does while the
  agent is mid-turn. It might queue the prompt, reject it, or block until the
  turn ends. Write the answer in a comment above `submitAndAcknowledge`. If it
  blocks until the turn ends, the listener should answer
  `{"ok":true,"queued":true}` as soon as the plugin has *taken* the frame.
- After a `/clear`, keep the old session's listener running, so that pages
  opened before the `/clear` still deliver into the current conversation (the
  user's answer to Q3). `ensureListener` keeps a map of session id →
  listener, and every listener submits into whatever the current
  conversation is. The listeners die with the Claude Code process.

### Feature A tests (write them alongside the code)

Rust (use the fake-listener helpers in the `replies.rs` tests and
`feedback/tests.rs`):

- `should focus the existing window when the same page path is opened twice`
- `should switch to the buffer when the page is open in another window but not current`
- `should keep both windows' feedback when two pages of one session are sent in turn`
- `should lead the composed message with a file link naming the ordinal and excerpt`
- `should label the link turn N when the meta lacks turn_ordinal`
- `should fall back to the reply command when the socket outcome is not accepted`
- `should keep the page open with disconnected from agent session when socket and pane both fail`
- `should close the page and record delivery when the pane fallback succeeds`
- `should not block the event loop while a send waits for the agent`
- `should answer already sending to a second :wq while one is in flight`
- `should append one log line per attempt with via and socket outcome`
- `should keep log lines whole when two processes append at once`
- `should trim the log to the newest lines when it passes 2 MB`
- `should list a page in unsent when its feedback hash differs from delivered_hash`
- `should not list a page in unsent after a successful delivery`
- `should list a page in unsent when feedback changed after it was delivered`

TypeScript (`integrations/claude-code/tests/`):

- `should submit frames from two windows one after another, never concurrently`
- `should ack each frame only after its own submit settles`
- `should keep delivering to a page opened before /clear`

Manual check on the live desktop, with the results recorded in the PR:

1. Open `/read 1` and `/read 3`, and comment in both. Send the first with
   `:wq` while the agent is still answering, then send the second. Each
   message must arrive once and name its own response.
2. Then kill the listener and send from a third page. The window must stay
   open and show `disconnected from agent session`. After `:q`, the page must
   appear in `limpid-core unsent`.

## Feature B — `/fread`: a picker over the whole conversation

### B1. The index

- `/fread` takes no arguments and lists the whole conversation (the user's
  answer to Q1). `register.ts` sends the same stdin as `/read`, plus `cwd`, to
  `limpid-core claude-index`.
- **Source of turns:** when
  `page_meta::find_claude_transcript(home, session)` finds the session's JSONL,
  parse it, because only the transcript has timestamps. Otherwise, fall back
  to the `messages` on stdin, which have no times.
  - Extend `claude::parse_transcript` so that each `Turn` carries
    `at: Option<String>`, the timestamp of the last assistant record in the
    turn.
  - Add `at` to `codex::Turn` with `#[serde(default)]`/`None`, and set it to
    `None` everywhere else.
- Write `<cache>/claude-<session-hash>-index.json`:
  ```json
  { "agent":"claude","session_id":"…","model":"…","feedback_sock":"…",
    "cwd":"…","created_at":"…",
    "turns":[{"rel":0,"ordinal":12,"at":"…","prompt":"…","response":"…",
              "title":"…","chars":4210}] }
  ```
  Newest first. Print the path. Pages are not rendered up front.
- **Cost:** this is JSON parsing plus one serialization. Measure it on the
  largest local transcript (`ls -S ~/.claude/projects/*/*.jsonl | head -1`)
  and put the number in the PR. The target is under 300 ms. If parsing the
  transcript is the slow part, skip lines that do not contain
  `"type":"user"` or `"type":"assistant"` before running serde on them.
- The prune step ignores `*-index.json` files. Each new index for a session
  overwrites the previous one.

### B2. Opening the picker

- `register.ts` runs `limpid --turns INDEX`. The launcher sends
  `{"pick":true,"turns":"/path/index.json"}`.
  - Add `turns: Option<PathBuf>` to `Pick` (`crates/limpid-core/src/transport.rs`).
  - Extend `serve::parse_request` and its tests.
- Move `write_agent_page` out of `main.rs` into
  `limpid_core::agent_page::write_page(...)`, so that the viewer can call it
  in-process. Picking a row writes that turn's page from the index
  **snapshot**, with spec = `rel`, so the numbers never shift under the user.
  The page's meta carries the index's `feedback_sock` and `session_id`, plus
  the A2 fields. Feature A then covers the page exactly as it covers a
  `/read` page.
- Record the chosen page in recents (`recent::record`). Opening in-process
  skips the host's `record_recent` call, so this step has to be added.

### B3. Picker UI (`crates/limpid-view/src/picker.rs` + new `picker/turns.rs`)

- Reuse `PickerPage::list` (`FixedList`) for the rows, search and keys. Add
  `preview: Option<Box<dyn Fn(usize) -> PreviewDoc>>`, used only for the turn
  list.
- **Layout:** rows on the left at 38% of the width, preview on the right.
  Below 900 logical px, the preview goes under the rows.
- **Rows:** a muted `#ordinal`, then the response title. The detail column
  shows the relative time (`4m ago`, `yesterday`), the first line of the
  prompt (muted), and the length (`4.2k`). A turn without a time leaves the
  time out.
- **Search** matches the title, the prompt and the response body. A body hit
  ranks below a title hit. The preview highlights matches in the body and
  scrolls to the first one.
- **Preview**, easy pass for now (the user's answer to Q4): the prompt (muted,
  at most 3 lines), a rule, then the response as plain text in reading order.
  Headings are bold, code blocks use the monospace face on a tinted
  background, and list markers are kept. No math or syntax highlighting.
  Lay out only the selected turn, and cache the last 8 previews.
- **Keys:**
  - `j`/`k` and the arrows move the selection, and the preview follows.
  - `Ctrl-d`/`Ctrl-u` scroll the preview.
  - `Enter` opens the response in this window and the picker closes.
  - `Ctrl-Enter` opens the response in a new window and the picker stays
    open (see the questions below).
  - `Esc`/`q` close the picker.

### Feature B tests

- `should index every turn newest first when claude-index runs`
- `should take timestamps from the transcript when the session's JSONL is found`
- `should fall back to stdin messages without times when no transcript is found`
- `should index a 2000-turn transcript in under a second` (an `#[ignore]` bench
  test is fine; the PR reports the real number)
- `should parse a pick frame that names a turns index`
- `should reject a turns value that is not a string`
- `should write the chosen turn's page from the index snapshot, not the live transcript`
- `should carry the index's feedback_sock, ordinal and time into the chosen page's meta`
- `should record the chosen page in recents`
- `should match a query in the response body and rank it below a title match`
- `should update the preview when the selection moves`
- `should scroll the preview to the first body match of the query`
- `should replace the picker with the page when Enter is pressed`
- `should keep the picker open when Ctrl-Enter opens a response in a new window`
- `should show relative times and omit them for turns without one`
- `should stack the preview under the rows when the window is narrower than 900 px`
- `should fail with a plain message when the index file is missing or malformed`

## Feature C — recents that show delivery state

- **Status in recents rows.** In the recents picker, agent page rows show a
  status mark next to the title:
  - `unsent`: saved feedback that was never delivered. Accent colour.
  - `failed`: `last_delivery.via == none`. Error colour.
  - `sent 4m ago`: muted.
  - Pages without feedback show nothing.
  Compute the mark from the meta and the replies sidecar. `page_meta::page_info`
  gains `delivery: Option<DeliveryState>`.
- **`:unsent` on the picker's `:` line** narrows the list to the pages
  `limpid-core unsent` would print. It reads the cache, not recents, so pages
  older than the newest 50 still show up. Choosing a row opens the page with
  its feedback, ready for `:wq`.
- **Recents holds every page you read.** Pages opened through `/fread` must be
  recorded (see B2). Pages with unsent feedback are never dropped from the
  `:unsent` view, however old they are.

### C2. Recents loses files (the user reported this on 2026-11-28)

The user edited a file, closed it, and then could not find it in recents. The
state of `~/.local/share/limpid/recent` on 2026-11-28:

- 50 of 50 lines in use. **44 are agent pages** in `~/.cache/limpid/`.
- 12 of those pages are listed **twice**, once as `claude-x.html` and once as
  `claude-x.md`.
- The oldest entry is from 2026-11-26, so the list reaches back only about
  two days. A real file falls off after about 25 `/read`s.

The causes in `crates/limpid-core/src/recent.rs` and its callers:

| # | Cause | Where |
|---|-------|-------|
| R1 | Agent pages and real files share one list of 50, so each `/read` uses up one or two slots | `recent::LIMIT`, `record` |
| R2 | One agent page takes two slots: the launcher records the `.html` (`limpid/src/main.rs:471`), and the viewer records what it actually opens, the `.md` (`limpid-view/src/main.rs:272`) | both callers |
| R3 | A file's place in the list is set only when it is opened. Editing it, saving feedback, switching back to its buffer, or closing it never moves it up | callers only call `record` from the open path |
| R4 | `record` writes back what `load` returned, and `load` drops every path for which `is_file()` is false *at that moment*. A file that an editor is replacing with a rename, a file on an unmounted disk, or one in a worktree being recreated is **dropped for good** | `load` used inside `record` |
| R5 | The read-modify-write has no lock. The launcher, the viewer, and `limpid-host` all write, and the launcher and the viewer record on every open, at nearly the same time. When two writes overlap, the last one wins and the other's entry is lost | `record` |
| R6 | The temp file is `.recent-<pid>`, so two writes from one process collide | `record` |

Fixes, all in `recent.rs` unless noted:

- **Two lists.**
  - `recent`: real files, limit 200.
  - `recent-pages`: agent pages in the cache dir, limit 500. This matches
    `KEEP_AGENT_PAGES`, which prunes those pages anyway.
  - `record` sends each path to one list or the other by checking whether it
    is under `cache_dir`.
  - The picker merges the two lists by time. It shows files first in
    `RecentFirst` mode only if that is what it does today; check and keep the
    current behaviour.
- **One key per agent page.** Normalize `claude-x.md`, `claude-x.html` and
  `claude-x.meta.json` to a single key, the `.html` path. When opening that
  key, use whichever file the viewer needs (`handoff_for` already resolves a
  page); check that it does. Remove the second record call, so that only the
  viewer's factory records an open, and drop `record_opened` from the
  launcher. `limpid-host` keeps its own call only while it still opens pages.
- **Timestamps.**
  - Each line becomes `<unix_ms>\t<path>`. Lines that are a bare path still
    load, with a time of 0.
  - Add `recent::touch(paths, path)` for "used just now". Call it when the
    page saves feedback or edits its source (`feedback/mod.rs` `save_locally`),
    when a buffer becomes current (`buffers.rs`), and when a window or buffer
    closes.
  - Order the list by the time of last use, not the time of opening.
- **Never drop a path because it is missing for a moment.** `load` still hides
  missing paths from the *display*. `record` and `touch` read the raw file and
  keep missing entries. They drop a missing entry only when it is beyond the
  limit, or when it has been missing for 30 days by its own timestamp.
- **Lock.** Wrap the read-modify-write in an exclusive lock on
  `<data_dir>/recent.lock` using std `File::lock` (stable since Rust 1.89;
  rustc here is 1.98). The temp file name becomes
  `.recent-<pid>-<counter>`, and the rename stays atomic. If the lock cannot be
  taken within 2 s, log it and skip the write. Never block the event loop
  longer than that.
- **Migration.** On first load of the old format, split the entries into the
  two lists and merge each `.md`/`.html` pair. A test covers this.

### Feature C tests

- `should mark a recents row unsent when its feedback was never delivered`
- `should mark a recents row failed when the last delivery reached no agent`
- `should show sent with a relative time after a successful delivery`
- `should list unsent pages older than the recents limit under :unsent`
- `should keep a real file in recents when 100 agent pages are recorded after it`
- `should record an agent page once when its md and html are both recorded`
- `should move a file to the top when its feedback is saved`
- `should move a file to the top when its buffer becomes current again`
- `should move a file to the top when its window closes`
- `should keep an entry whose file is briefly missing during a record`
- `should hide a missing file from the picker but show it again once it returns`
- `should drop a missing entry after 30 days`
- `should keep both entries when two processes record different files at once`
  (spawn two child processes, or threads with separate `Paths`, that each
  record 50 different files; afterwards all 100 are present)
- `should not collide temp files when one process records twice concurrently`
- `should load the old bare-path format and migrate it into two lists`
- `should skip the write and log when the lock is held past the timeout`

## Work units (for Sonnet implementers; each one owns only its own files)

| WU | Scope | Files | Depends on |
|----|-------|-------|-----------|
| WU-1 | A2 meta fields, the leading link in `compose_for_page` | `limpid-core/src/page_meta.rs`, `replies.rs` (compose only), `main.rs` (meta in `write_agent_page`) | — |
| WU-2 | A3 `deliver_changed_checked`, A4 log + `last_delivery` + `limpid-core unsent` | `limpid-core/src/replies.rs` (delivery), new `limpid-core/src/delivery_log.rs`, `main.rs` (`unsent` subcommand) | — |
| WU-3 | A3 viewer: send on a worker, stay open on failure, bottom-bar error | `limpid-view/src/feedback/mod.rs`, `feedback/tests.rs` | WU-2 |
| WU-4 | A1 one window per page | `limpid-view/src/window.rs`, `buffers.rs` (lookup helper) | — |
| WU-5 | A5 listener: queue, ack wait, per-session listener map, the finding about `submit` | `integrations/claude-code/hooks/register.ts`, `tests/` | — |
| WU-6 | B1 `Turn.at`, transcript timestamps, `write_page` moved into the lib, `claude-index` | `limpid-core/src/claude.rs`, `codex.rs` (Turn), `agent_page.rs`, new `turn_index.rs`, `main.rs` | WU-1 |
| WU-7 | B2 `Pick.turns` frame + `limpid --turns` | `limpid-core/src/transport.rs`, `limpid-view/src/serve.rs`, `limpid/src/main.rs`, `limpid-view/src/main.rs` | WU-6 |
| WU-8 | B3 turn picker + preview | `limpid-view/src/picker.rs`, new `picker/turns.rs`, `window.rs` (only the `UserEvent::Pick` branch; coordinate with WU-4) | WU-6, WU-7 |
| WU-9 | C: status marks in recents + `:unsent` | `limpid-core/src/page_meta.rs` (`DeliveryState`), `limpid-view/src/picker.rs` (rows, `:unsent`) | WU-2, WU-8 (both touch `picker.rs`, so run this one after WU-8) |
| WU-10 | `/fread` command | `register.ts` | WU-5, WU-7 |
| WU-11 | C2: recents robustness (two lists, one key per page, timestamps + `touch`, lock, migration) | `limpid-core/src/recent.rs`, `limpid/src/main.rs` (drop `record_opened`), the `touch` call sites in `limpid-view` (`feedback/mod.rs` `save_locally`, `buffers.rs` current-buffer change, `window.rs` close) | — (land it before WU-3 and WU-4, which touch the same view files, or keep its edits to one-line calls) |

Run them in this order. Units in the same wave run in parallel.

1. WU-1, WU-2, WU-5, WU-11
2. WU-3, WU-4, WU-6
3. WU-7
4. WU-8, WU-10
5. WU-9

`main.rs` in limpid-core is touched by WU-1, WU-2 and WU-6. They must land
one after another, or each must keep its edits to its own function.

Every WU runs `cargo test -p <crate>` and `cargo clippy --all-targets`, and
commits with conventional commit messages.

## Out of scope

- Retries.
- A richer preview with math and syntax highlighting. Revisit this after the
  easy pass.
- `/fread` for Codex, pi and herdr Alt-R. Keep `agent` as a parameter in
  `claude-index` so they can be added later.
- Selecting several turns at once in the picker.

## Decisions

The user decided these on 2026-11-28:

- `/fread` takes no arguments and lists the whole conversation, with times
  taken from the transcript.
- No retries. Losing feedback is worse than a duplicate prompt.
- When delivery fails, the window stays open and shows `disconnected from
  agent session` in the bottom bar. Closing it keeps the feedback on disk.
  There is no desktop notification.
- Feedback sent after a `/clear` goes into the current conversation, with a
  link to the original page.
- The preview starts as plain text, the easy pass.
- `Enter` opens the response in the same window and closes the picker.
  `Ctrl-Enter` opens it in a new window and keeps the picker open.
- Recents must be made robust (see C2).

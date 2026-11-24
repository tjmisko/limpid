# limpid ops

One file per task. Work them in order; each leaves `cargo test` passing and
nvim mode working.

Shared evals:
- **E-test**: `cargo build && cargo test` at the workspace root.
- **E-smoke**: a pi agent page opens in `limpid-view`; a reply, a comment and
  a block edit reach the agent when the page closes.

## Phase 1: page behaviour (works with nvim)
1. [01-page-history](01-page-history.md): page-wide undo/redo
2. [02-send-on-close](02-send-on-close.md): closing sends, crashes keep drafts
3. [03-cut-paste](03-cut-paste.md): `x`/`dd` cut, `p`/`P` paste
4. [04-copy-under-mouse](04-copy-under-mouse.md): `<C-c>` on the page
5. [05-context-menu](05-context-menu.md): right-click menu
5b. [05b-page-contract](05b-page-contract.md): one save/send path for herdr

## Phase 2: native editor
6. [06-textbox](06-textbox.md): the text buffer
7. [07-native-port](07-native-port.md): plug it in, `[editor] mode`
8. [08-box-mouse](08-box-mouse.md): click, drag, double-click
9. [09-autosave](09-autosave.md): drafts without `:w`
10. [10-box-history](10-box-history.md): typing joins page history

## Phase 3: Windows
11. [11-test-temp-dirs](11-test-temp-dirs.md)
12. [12-platform-dirs](12-platform-dirs.md)
13. [13-platform-launch](13-platform-launch.md)
14. [14-platform-ipc](14-platform-ipc.md)
15. [15-portable-core](15-portable-core.md)
16. [16-windows-backend](16-windows-backend.md)
17. [17-builtin-grammars](17-builtin-grammars.md)
18. [18-windows-dist](18-windows-dist.md)
19. [19-ci](19-ci.md)

## Herdr
20. [20-herdr-parity](20-herdr-parity.md)

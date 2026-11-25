# Phase 3 follow-ups

Checks that cannot pass in the Linux dev environment. Tick each one where it
can actually be run.

## 16 Windows backend
- [ ] `limpid page.md` opens a window on Windows.
- [ ] A second `limpid` call reuses the open window.
- [ ] A pi wake signal arrives over the Windows pipe.

## 18 Windows zip
- [ ] Unzip on Windows and open a pi page.
- [ ] Reply with the native editor and close; the agent gets the feedback.

## 19 CI
- [ ] `ubuntu-latest` job is green.
- [ ] `windows-latest` job is green.
- [ ] A tagged build attaches the Windows zip.

## 20 Herdr parity
- [ ] Undo/redo of replies and comments.
- [ ] `x`/`dd` cut, `p`/`P` paste.
- [ ] Block edit with `e` and undo.
- [ ] Right-click menu.
- [ ] Clipboard image paste.
- [ ] Option picks `1`–`9` undo.
- [ ] Block edit after non-ASCII text lands on the right bytes.

## Phase 2 manual smoke
- [ ] 07: reply, comment and block edit with nvim off `PATH`.
- [ ] 08: click, drag, double-click in the box.
- [ ] 09: draft survives `kill -9` about a second after typing.
- [ ] 10: undo/redo inside a box, after reopening, and with `<C-z>`.

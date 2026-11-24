# 13 limpid-platform: launch, shell, clipboard, files

Phase 3. Depends on: 12.

Move behind `limpid-platform`:
- `process_group(0)` spawns: `detached(program)`.
- `sh -c` (`replies.rs`): `shell(script)`.
- `wl-copy`/`xclip` (`limpid-core` main, `nav/yank.rs`, task 03):
  `copy_to_clipboard` / `read_clipboard`.
- `PermissionsExt`/`OpenOptionsExt`: `create_private(path)`.

## Evals
- E-test, E-smoke; yank and paste work under Wayland.

## Done
No `Command::new("sh"|"wl-copy"|"xclip")` outside `limpid-platform`.

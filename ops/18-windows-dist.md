# 18 Windows zip

Phase 3. Depends on: 16, 17.

`scripts/dist-windows` cross-builds from Linux (`x86_64-pc-windows-gnu`,
static CRT; linker set in `~/.cargo/config.toml`) and zips `limpid.exe`,
`limpid-core.exe`, `limpid-view.exe` with a short README. `limpid-view`
uses `windows_subsystem = "windows"`.

## Evals
- The script succeeds; `x86_64-w64-mingw32-objdump -p` lists only system
  DLLs.
- On Windows: unzip, open a pi page, reply with the native editor, close;
  the agent gets the feedback.

## Done
One zip a Windows user runs with no installs.

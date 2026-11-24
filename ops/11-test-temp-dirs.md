# 11 Tests use temp dirs

Phase 3. Depends on: none.

Replace hard-coded `/tmp/...` paths that tests write to with scratch dirs
under `std::env::temp_dir()`. Mark tests about permissions, symlinks or
Unix sockets `#[cfg(unix)]`.

## Evals
- E-test; `rg '"/tmp/' crates` matches only strings never touched on disk.

## Done
No test writes to a fixed `/tmp` path.

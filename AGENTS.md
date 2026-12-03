Put questions that need the user's answer under a `## Questions` heading as a numbered list; give suggested answers as nested `- ` items.

## Redeploy

`./install.sh` rebuilds and installs `limpid`, `limpid-core`, and
`limpid-view` into `${PREFIX:-$HOME/.local}/bin`. Needs Cargo, Git and a C
compiler.

A running viewer keeps the old binary. Save open pages (`:wq`), then
`pkill -x limpid-view`; the next `limpid` open starts a fresh viewer.

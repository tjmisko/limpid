Put questions that need the user's answer under a `## Questions` heading as a numbered list; give suggested answers as nested `- ` items.

## Redeploy

`./install.sh` rebuilds and installs `limpid`, `limpid-core`, and
`limpid-host` into `${PREFIX:-$HOME/.local}/bin`. Needs Cargo, `pkg-config`,
and the GTK4/WebKitGTK 6.0 development packages.

A running host keeps the old binary. Save open pages (`:wq`), then
`pkill -x limpid-host`; the next `limpid` open starts a fresh host.

## Pull requests

Every pull request body has a `## Review focus` section in the format of
`.github/pull_request_template.md`. `gh pr create --body` skips the template,
so add it yourself: `### Core` and `### Peripheral`, one repo-relative path
per bullet, in backticks, with an optional reason after " — ". Core is the
files whose logic must be right, usually 1 to 5.

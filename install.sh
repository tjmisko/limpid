#!/usr/bin/env bash
# Install limpid into $PREFIX/bin (default ~/.local/bin).
#
#   ./install.sh                  native viewer, command and helpers
#   ./install.sh --dry-run        print what would run, change nothing
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
dry_run=0

for argument in "$@"; do
  case "$argument" in
    --dry-run) dry_run=1 ;;
    -h | --help)
      sed -n '2,5p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "install: unknown option: $argument" >&2
      exit 2
      ;;
  esac
done

run() {
  if [ "$dry_run" = 1 ]; then
    printf '+'
    printf ' %q' "$@"
    printf '\n'
    return 0
  fi
  "$@"
}

if [ "$dry_run" = 0 ]; then
  command -v cargo >/dev/null || { echo "install: Rust/Cargo is required" >&2; exit 1; }
fi

for crate in limpid-core limpid-view limpid; do
  run cargo install --path "$root/crates/$crate" --root "$prefix" --locked --force
done

run "$prefix/bin/limpid-core" grammars sync
if [ "$dry_run" = 1 ]; then
  echo "Dry run: nothing was installed"
else
  echo "Installed limpid in $prefix/bin"
fi

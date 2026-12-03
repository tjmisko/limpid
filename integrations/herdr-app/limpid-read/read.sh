#!/bin/sh
# read.sh TERMINAL AGENT CWD: render the agent's latest reply, print the page.
terminal=$1 agent=$2 cwd=$3
bin=${LIMPID_BIN:-$HOME/.local/bin}
cache=$HOME/.cache/limpid/herdr
runtime=${XDG_RUNTIME_DIR:+$XDG_RUNTIME_DIR/limpid}
runtime=${runtime:-$HOME/.cache/limpid/run}

fail() { echo "$1" >&2; exit 1; }
newest() { ls -t "$@" 2>/dev/null | head -1; }

# The pi and Claude integrations record their session per terminal.
path= id=
if [ -f "$cache/$terminal.session" ] && [ "$(jq -r .agent "$cache/$terminal.session")" = "$agent" ]; then
	path=$(jq -r '.transcript // empty' "$cache/$terminal.session")
	id=$(jq -r '.session_id // empty' "$cache/$terminal.session")
fi

sock=
case $agent in
pi)
	[ -n "$path" ] || path=$(newest "$HOME/.pi/agent/sessions/--$(printf '%s' "${cwd#/}" | tr / -)--"/*.jsonl)
	[ -n "$id" ] || id=$(basename "$path" .jsonl | sed 's/.*_//')
	sock=$runtime/$(printf '%s' "$id" | sha256sum | cut -c1-16).sock
	;;
claude)
	dir=$HOME/.claude/projects/$(printf '%s' "$cwd" | tr /. --)
	if [ -z "$path" ]; then
		if [ -n "$id" ]; then path=$dir/$id.jsonl; else path=$(newest "$dir"/*.jsonl); fi
	fi
	[ -n "$id" ] || id=$(basename "$path" .jsonl)
	sock=$runtime/claude-$id.sock
	;;
codex)
	cd "$cwd" && exec env -u CODEX_THREAD_ID -u CODEX_SESSION_ID "$bin/limpid-core" codex 0
	;;
opencode)
	oc=$(command -v opencode || echo "$HOME/.opencode/bin/opencode")
	cd "$cwd" || exit 1
	id=$("$oc" session list 2>/dev/null | awk 'NR==1 {print $1}')
	[ -n "$id" ] || fail "no opencode session in $cwd"
	"$oc" session export "$id" 2>/dev/null | "$bin/limpid-core" transcript opencode -
	exit
	;;
*) fail "limpid cannot read $agent yet" ;;
esac

[ -f "$path" ] || fail "no $agent transcript found for $cwd"
[ -S "$sock" ] || sock=
exec "$bin/limpid-core" transcript "$agent" "$path" 0 ${sock:+--feedback-sock "$sock"}

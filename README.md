---
name: limpid
canonical: Limpid
---

# limpid

Limpid renders Markdown as clean, clear, keyboard-navigable pages in a small
native window.

You can also comment on any rendered block and send a compact
reply back to your agent.

Limpid is built for working with coding agent artifacts and transcripts, but it's
also a snappy markdown reader.


## Use Case
* You want to use coding agents from a harness in the terminal, but sometimes you
want a nicer reading environment for long agent responses that include tables, 
codeblocks, latex, and diagrams.
* You want to navigate agent responses quickly using a keyboard-first, vim-inspired
workflow.
* Leave comments to steer the agent and ask questions *in situ* in the agent's 
response as you read it.

## Install

The default build is the native viewer, the `limpid` command and the helpers.
It needs a Rust toolchain, Git and a C compiler (for the tree-sitter grammars).

```sh
./install.sh                   # native viewer
LIMPID_WEBKIT=1 ./install.sh   # also the WebKit host
./install.sh --dry-run         # print what would run, change nothing
```

The script installs the binaries into `${PREFIX:-$HOME/.local}/bin` and
compiles the configured tree-sitter grammars. Cargo builds never invoke Node
or npm.

### Runtime requirements

Native viewer (default):

| Needed | For |
|---|---|
| Wayland or X11 session | the window |
| `nvim` | reply and comment editing; `editor.command` names another binary |
| `codex`, `wezterm`, or a clipboard tool | the default reply helper queues Codex feedback, types into a known terminal pane for other pages, or copies to the clipboard |
| a clipboard tool | copying: `wl-clipboard` on Wayland, `xclip` or `xsel` on X11; macOS and Windows need nothing. `[clipboard]` names another |
| a TeX install (with `dvisvgm` or `pdftocairo`) or `typst` | optional: better math typesetting. `math.backend = "auto"` tries them in that order and falls back to the built-in MathJax, so math works with none installed |

With `LIMPID_WEBKIT=1` the build also produces `limpid-host`, which shows
HTML pages and renders Mermaid diagrams. It needs the GTK4 and WebKitGTK 6.0
development packages and `pkg-config` to build, and GTK4 and WebKitGTK 6.0 at
runtime. Without it, `.html` files cannot be opened and Mermaid fences show
their source.

## Open a page

```sh
limpid notes.md
limpid                         # pick a recent page in a new window
limpid .                       # pick a page under this directory, and only there
limpid a.md b.md c.md          # open a.md; :n and :N step through the rest
cat response.md | limpid -
limpid page.html               # needs limpid-host
limpid --out response.html response.md
limpid --separate notes.md
limpid --viewer host notes.md  # force the WebKit host
```

Markdown files, standard input and agent pages open in the native viewer.
Plain `.html` files open in the WebKit host. An HTML page that sits beside the
`.md` and `.meta.json` that `limpid-core <agent>` writes is an agent page and
opens in the native viewer. `--viewer view|host` or `LIMPID_VIEWER` overrides
the choice.

Open files are watched: save the file and the page reloads in place, keeping
your place by the block at the top of the window.

A window keeps every page you open in it, as Vim keeps buffers. `:open`,
`:recent` and `:e PATH` add a page; the one you left stays open, hidden, with
its scroll, search, zoom and unsaved replies. `:ls` lists them, `:b N`, `:bn`,
`:bp` and `:b NAME` switch, `F6`, `Ctrl-^` or `:b#` flip back to the last one,
and `:bd` closes one (refused while it has unsaved changes; `:bd!` drops them).
`Ctrl-o` and `Ctrl-i` walk back and forward through the places you jumped from
(searches, `gg`, `G`, `{`, `}`, the outline and buffer switches), across pages;
`:jumps` lists them. Several files on the command line form the argument list:
`:args` lists it, `:n`, `:N`, `:first` and `:last` move through it, and the
status bar shows `[2/5]`.

Each window has a working directory, as Vim does: the directory `limpid` ran
in, or the one `limpid DIR` named. `:e PATH` and `:!cmd` start there and
`:open` searches under it. `:e DIR` (`:e .`, `:e ~/Projects`) opens the
picker over that directory alone. `:cd DIR` moves the window (`:cd` alone goes home,
`:cd -` back), and `:pwd` shows where it is. On the `:` line, `Tab` completes
command names and the paths of `:e`, `:argadd`, `:argdelete` and `:cd`: first as
far as the matches agree, then through each in turn (`Shift-Tab` backwards). `/`
after a completed directory accepts it, so the next `Tab` looks inside.
`--out` writes a
self-contained HTML page without opening a window. A running viewer shares one
process among its windows; `--separate` opens a dedicated process. `--dark`
and `--light` select separate viewers. The native viewer listens on
`limpid-view-<scheme>.sock` and the host on `limpid-<scheme>.sock` in
`$XDG_RUNTIME_DIR`.

Math is `$x^2$` (inline) and `$$…$$` (display). A dollar sign followed by a
digit is treated as currency, so prices such as `~$0.12` need no escaping. For
numeric formulas, use `$$5$$` or start inline math with a LaTeX command, such
as `$\mathrm{5}$`. Single tildes stay literal; use `~~removed~~` for
strikethrough. Code spans and fences keep their contents.

Formulas and Mermaid fences show their source at first. After the page opens,
the viewer runs `limpid-core math FILE` for formulas and
`limpid-host --render-mermaid FILE` for diagrams as child processes, and the
page redraws when the results are cached in `~/.cache/limpid/`. Neither blocks
the window, and a helper that fails or is not installed leaves the source in
place.

Nothing opens automatically. The pi extension adds `/read` and `Ctrl-R`, and
the Claude Code plugin adds `/read`; both render the current turn with
`limpid-core` and then open it with `limpid`, so the window takes focus like
any other.

To read a response from a Claude Code session on another machine in a local
window, forward the local hub with one `RemoteForward` line in `~/.ssh/config`
and log in with plain `ssh`; see [SSH-BRIDGE.md](SSH-BRIDGE.md).

For a Codex session, run `limpid codex` or `limpid codex 0..2`. The core reader
also has a [Codex integration](integrations/codex/README.md): `$read` in the
CLI, or the read skill in the app, with `:wq` feedback delivered to the
originating thread. Plain-text `limpid-read` also works with the hook.
Install it with `python3 integrations/codex/install.py` after updating
`limpid-core`, then review the handler in Codex's `/hooks` interface.
The core reader also accepts `limpid-core claude [spec]` and `limpid-core pi [spec]`, with their
transcript data as JSON on stdin. Each prints a cached page path that can be
passed to `limpid`, and writes the Markdown it rendered from beside it as
`<page>.md`.

Turn specs include `0`, `3`, `0..2`, `1..=3`, `2..`, `..4`, and `..`. Ranges are
limited to ten turns.

In Claude Code, `0` is the latest nonempty assistant response and `1` is the
previous one. Each visible assistant message counts, including progress text
before tool calls and follow-ups after background agents finish. Several
responses to the same prompt stay separately readable. Tool output, empty
messages, and `/read` commands do not consume an index. `/read ?` opens a
picker over every response in the conversation, with a preview.

## Answer from the keyboard

A block cursor selects one block at a time: a paragraph, code block, diagram,
table, blockquote, list item or question. `j` / `k` and the arrow keys move it;
PageUp, PageDown, `Ctrl-u` and `Ctrl-d` scroll; `{` / `}` or `Ctrl-Up` /
`Ctrl-Down` jump sections; `gg` / `G` go to the ends; `zt`, `zz` and `zb` put
the focused block at the top, center or bottom. On a focused question, `1`–`9`
choose an option and `Enter` or `i` edits a reply. `c` comments on the focused
block, or reopens a focused comment for editing, and `x` deletes it; `c` on a
question is an answer to it.

`e` opens the focused block's Markdown in the embedded editor for rewriting.
Inside that editor, `:w`, `:wq` or `Ctrl-Enter` replaces the block in its
Markdown file and returns to the page; `:q!` cancels. List items retain their
markers and indentation. On an agent page or standard-input page, this edits
the local cached Markdown. Saved replacements are flagged `EDITED` and kept
as edits in the feedback sidecar. Review (`S`), export and submission include
unified diffs showing the original and revised wording, even if there are no
replies or comments. Consecutive revisions of the same block are combined;
remaining edits are presented in save order. The edit history survives reopening.
The binding can be remapped with `edit_block` under `[view.keys]`.

Replies and comments are written in your own Neovim, embedded in the box
(`editor.init = "user"` loads your config, `"clean"` loads limpid's small
one). Inside a box, `:w` saves, `:q` cancels, and `Ctrl-Enter` saves directly.
`Ctrl-V` and `Ctrl-Shift-V` paste from the system clipboard in normal, insert,
visual and command-line modes, using Neovim's clipboard provider (`wl-paste`
on Wayland, `xclip` on X11). Clipboard images are saved in a private temporary
file and pasted as a Markdown link; the file survives closing the editor.
`S` opens the composed message for review;
`Ctrl-Enter` there runs the configured reply command.

Multiple windows can keep editors open at the same time. Each active editor
has its own Neovim process, reused after the box closes. The box grows with
the text, including wrapped lines, up to the viewport limit; longer text
scrolls inside the editor.

Edits stay on the page until you save. `:` on the page opens limpid's command
line: `:w` saves, `:q` (and `q`, `Ctrl-q`, `Ctrl-w`) closes the window and
refuses while this page or a hidden one has unsaved changes, `:wq` saves this
page and closes, and `:q!` closes and discards what is unsaved. Closing sends
the saved answers of every page in the window; with no live agent session the
window closes anyway, keeps them on disk for `limpid recover`, and says they
were not sent. `:wa` saves every page, and `:qa`, `:qa!` and `:wqa` close every
limpid window. On the `:` line, Up and Down (or `Ctrl-p` / `Ctrl-n`) step
through earlier commands that start with what you typed, as in Vim; the
history is shared by every window and kept in
`~/.local/share/limpid/command-history`. `/` searches; `n` and `N` center the current
match like Vim's `nzz`. `v` and `y` select and copy, `Y` (or `:copy`) copies
the page led by a link to its file, `F` (or `:feedback`, `:fb`) copies the feedback,
`t` or `F1` toggles the contents rail, `F8` the bar along the top that shows the file's full path (after the title and project, for an agent page), `r` reloads, and `+`, `-` and `0` zoom.
`gf` opens the file a block (or the visual selection) names: Markdown opens as a buffer, anything else runs `[view] open_command`, and several matches show a picker.
`h` / `l` (or Left / Right) scroll the focused table or code block sideways, or
the first wide one in view when the focus is elsewhere. With the mouse, a
sideways trackpad swipe or Shift plus the wheel over a wide block scrolls it;
the edge that hides text fades. Every key can be remapped under `[view.keys]`.

Copies go to the system clipboard. `yy` copies a block, `yG` copies from the
cursor to the end, and `yas` / `yis` copy the section with / without its
heading. Copies include your replies and
comments in their document positions, including changes you have not saved to
the page yet. A response copied on its own yields its text; a larger selection
keeps responses as `<!-- limpid … -->` annotations alongside the Markdown.

The native viewer also accepts mouse input. Click a block to focus it, or
click and drag across blocks to select a range; `y` copies that selection.
Double-click a block to copy it to the system clipboard, using the same
Markdown and code-block text as a keyboard copy. Click a heading in the contents sidebar to jump to it, and
drag the sidebar's right edge to resize it for that window.

The latest keyboard or mouse input sets the input mode. Mouse motion changes
the mode without moving block focus; clicking chooses focus. Keyboard input
resumes from that block or selection and interrupts any mouse drag. The focus
highlight is stronger in keyboard mode and quieter in mouse mode.
The status bar shows a keyboard or a mouse icon at its right edge for the input
mode. To its left is where the window is in the document, as in vim: `Top` at
the very top, `Bottom` once the end is in view, `All` when the whole document
fits, and 1% to 99% in between. Narrow windows drop that label, then the icon.

`F11` toggles fullscreen from any page, list or editor. It cannot be remapped.

Agent pages save replies beside their cached page. Replies to a markdown file
are stored as HTML comments in that file. limpid refuses to write an annotation
if the file changed since it was rendered.

`:export` saves pending feedback and writes the composed message to
`<source>.feedback.md` (for example, `plan.md.feedback.md`), keeping the window
open. The message includes quotes truncated at 100 characters, full responses,
the original file path, and instructions to apply the feedback and read the
original only if needed. Repeating it atomically replaces that export. Agent pages export beside
the cached page. This works without an AI session and preserves the usual
in-file annotations. An empty review produces an error and leaves any previous
export untouched.

Optionally run a shell hook after the file is written:

```toml
[feedback]
export_hook = "wl-copy"
```

The hook receives the exported text on stdin and the original file path in
`LIMPID_SOURCE`. It is disabled by default. A hook failure is reported while
keeping the exported file, so you can still pass it to an AI session.

`:feedback` or `:fb` (`F`) saves pending feedback and puts the same composed message on
the system clipboard instead, led by a Markdown link to the original file
(`[/path/plan.md](file:///path/plan.md)`). It writes no file and does not run
the export hook. An empty review produces an error and leaves the clipboard
untouched. `:copy` (`Y`) copies the whole page, with your replies and comments
in place, behind the same link.

## Send answers back

Saved answers live beside the page. `limpid-core feedback <page>` prints them
in the compact reply form, `--json` dumps the sidecar, and `limpid-core
feedback --session <id>` finds the newest page for a session (with `--spec` to
narrow it). The compact form is self-contained: an agent answers from it and
only pulls the page when something is unclear, so it never has to load the
whole document.

The pi extension and the Claude Code plugin each bind a per-session socket.
`/read` leaves a note with the page path and a fallback pull command, without
starting a turn. `:wq` writes the answers and wakes that session. Without a socket the viewer falls back to the
configured `reply.command`.

The default `reply.command = "limpid-core send"` queues Codex feedback to the
thread recorded in the page and requests that it resume. A page opened before
forking a conversation still targets the original thread. Explicit reply
commands override this behavior; use `"wl-copy"` for clipboard-only delivery.

## Configure

All keys are optional in `~/.config/limpid/config.toml`; an unknown key is an
error that names it.

```toml
[highlight]
grammars = ["rust", "python", "typescript", "bash", "json", "toml"]
theme = "default"            # page palette; code tokens use Catppuccin Mocha

[questions]
headings = ["Questions", "Open questions", "Questions for you"]

[reply]
command = "limpid-core send" # or "wl-copy" for clipboard-only delivery

[clipboard]                  # empty detects the platform's tool
copy = ""                    # reads stdin, e.g. "pbcopy" or "xsel --clipboard --input"
paste = ""                   # prints the clipboard, e.g. "wl-paste --no-newline"

[view]
font = "sans-serif"          # family name, or sans-serif / serif / monospace
mono_font = "monospace"
font_size = 20               # CSS px at scale 1; wins over [style] font_size
line_height = 1.65
content_width = 860          # px, the page column
rail_width = 220             # px
rail = "auto"                # auto | on | off
path_bar = false             # show the open file's path on a bar along the top; F8 toggles it per window
code_wrap = false            # wrap long code lines instead of scrolling
theme = "auto"               # auto | dark | light
scroll_fraction = 0.5        # Ctrl-d / Ctrl-u move this fraction of the window
watch_interval_ms = 300      # how often an open file is checked; 0 turns watching off
zoom = "remember"            # "remember" reopens each file at its own last zoom (else the last zoom used); or a number, 0.5 to 3, for a fixed start
# open_command = "wezterm start -- nvim +{line} {path}"  # what gf runs for non-Markdown files; split on spaces, no shell; {path} {line} {col}; default xdg-open / open

[view.keys]                  # optional remaps, e.g. next_block = "n", half_page_down = "ctrl+f"

[editor]
command = "nvim"             # binary; may be a path
init = "user"                # user | clean
idle_seconds = 300           # stop the idle nvim after this long with no box open

[math]
backend = "auto"             # auto | latex | typst | mathjax | none
latex = "auto"               # auto | pdflatex | latex
svg = "auto"                 # auto | dvisvgm | pdftocairo
typst = "typst"              # binary; may be a path

[mermaid]
enabled = true               # false: diagrams always show their source
timeout_seconds = 20         # per page, for the helper
helper_window = "auto"       # auto | never | always: a 1x1 window when layout needs one

[events]
sockets = []                 # paths that get window lifecycle events
```

The format of those events is in [EVENTS.md](EVENTS.md).

Run `limpid-core grammars list` to see the catalog and installed grammars, or
`limpid-core grammars sync` after changing the grammar list. Missing grammars
render as plain escaped code. `limpid-core instructions` prints the one-line
question convention for agent instruction files.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# with the WebKit host
cargo test --workspace --features webkit
```

The Rust workspace is in `crates/`: `limpid-core` (parsing, the document
model, math, replies), `limpid-view` (the native viewer), `limpid` (the
command) and `limpid-host` (WebKit, behind the `webkit` feature). Tests that
open a window set `LIMPID_WINDOW_CLASS=limpid-test`, so a compositor rule can
keep them off your desktop, and skip themselves without a display.
`limpid-view --snapshot WxH --out FILE.png FILE.md` paints a page to a PNG
without a display. `catalog.toml` pins grammar sources, and `vendor/` holds the
MathJax, Mermaid and CodeMirror bundles, with license notices. The only JavaScript left is the thin pi and Claude Code integration
wrappers, which run inside those agents and shell out to the binaries.

## License

MIT

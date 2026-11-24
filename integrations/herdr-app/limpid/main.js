// A Limpid page in a pane. Props: { page } (an agent page's .md or any .md
// file), { agent } (a terminal id: follow its /read requests), { core }.
import { View, div } from "gpui-kit";
import { v_flex, h_flex, ScrollHandle, TextView, TextareaState, Textarea, InputState, Input } from "gpui-base";
import { exec, watchFolder, nextCommand, checking, props, theme, run, home, settings } from "herdr";
import { build, rows } from "./model.js";

const KEYMAP = [
  ["j / k, ↓ / ↑", "Next / previous block (e.g. 3j)"],
  ["v", "Visual selection"],
  ["y", "Yank: yy block, yis / yas section, yj / yk / yG blocks"],
  ["Y", "Yank the whole page"],
  ["PageDown / PageUp, Ctrl-d / Ctrl-u", "Move half a page"],
  ["{ / }, Ctrl-↑ / Ctrl-↓", "Previous / next section (e.g. 2})"],
  ["gg / G", "First / last block"],
  ["zt / zz / zb", "Block to top / center / bottom"],
  ["Q", "First unanswered question"],
  ["1–9", "Pick a question option"],
  ["Enter / i", "Edit the focused reply"],
  ["i / I / A", "Comment, cursor at the start / start / end"],
  ["c / o", "Comment, or edit the focused comment"],
  ["x", "Delete the focused comment"],
  ["S", "Review the composed reply (Ctrl-Enter sends)"],
  ["/", "Search"],
  ["n / N", "Next / previous match"],
  ["t / F1", "Toggle the rail"],
  ["q  :w  :export  :q!", "Close and send / save now (also Ctrl-s) / export / close without sending"],
  ["r", "Reload"],
  ["+ / - / 0", "Zoom in / out / reset"],
  ["[ / ]", "Previous / next page"],
  ["?", "Toggle this keymap"],
];

// Native Limpid's dark palette (limpid-view/src/theme.rs); herdr's theme when light.
function palette() {
  const t = theme();
  if (settings().dark === false) {
    return { ...t, focus: t.hover, edge: t.accent, rule: t.border, code: t.raised };
  }
  return {
    ...t,
    background: "#0c1015", chrome: "#12181f", raised: "#18212a", border: "#27313d", rule: "#27313d",
    foreground: "#e8eeed", muted: "#95a4b1", dim: "#627484", accent: "#7cdec7", blocked: "#f0bc72",
    selection: "#7cdec71f", focus: "#7cdec70f", edge: "#7cdec780", hover: "#7cdec70a", code: "#0e1419",
  };
}

const PASTE_IMAGE = `
if [ -n "$WAYLAND_DISPLAY" ] && command -v wl-paste >/dev/null; then
  types=$(wl-paste --list-types) || exit 1; get() { wl-paste --no-newline --type "$1"; }
elif [ -n "$DISPLAY" ] && command -v xclip >/dev/null; then
  types=$(xclip -selection clipboard -o -t TARGETS) || exit 1; get() { xclip -selection clipboard -o -t "$1"; }
else exit 1; fi
for pair in image/png:png image/jpeg:jpg image/webp:webp image/gif:gif image/bmp:bmp image/tiff:tiff; do
  mime=\${pair%%:*}
  printf '%s\\n' "$types" | grep -qx "$mime" || continue
  dir=$(mktemp -d "\${TMPDIR:-/tmp}/limpid-clipboard-XXXXXX") || exit 1
  file="$dir/screenshot.\${pair##*:}"
  (umask 077; get "$mime" > "$file") && [ -s "$file" ] && { echo "$file"; exit 0; }
  rm -rf "$dir"; exit 1
done
exit 1`;

const quoted = (text) => text.trim().replace(/\s+/g, " ").slice(0, 200);

export default class Limpid extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    this.scroll = ScrollHandle.new();
    this.heights = [];
    this.page = null;
    this.error = null;
    this.at = 0;
    this.count = "";
    this.pending = null; // "g" | "z" | "y" | "yi" | "ya"
    this.visual = null;
    this.pick = null;
    this.edit = null;
    this.bar = null; // { kind: "search" | "command", state }
    this.review = null;
    this.help = false;
    this.rail = false;
    this.zoom = 1;
    this.search = "";
    this.match = null;
    this.flash = "";
    this.history = [];
    this.back = 0;
    this.gen = 0;
    this.tick = 0;
    this.sent = true; // Nothing new to send until the reader changes something.
    this.clear();
    if (checking()) return;
    cx.spawn(async (cx) => {
      for (;;) {
        const command = await nextCommand();
        if (command === "focus") this.focusSelf();
        cx.notify();
      }
    });
    const page = props()?.page;
    if (page) this.open(page, cx);
    // A new pane takes the keyboard once it has drawn.
    cx.timer.after(50, (cx) => {
      this.focusSelf();
      cx.notify();
    });
    if (props()?.agent) this.follow(cx);
  }

  // Closing the pane sends the page's feedback once (ops/02).
  async close() {
    const work = [];
    if (this.alive) work.push(exec("rm", ["-f", this.alive]));
    const send = this.sendLater();
    if (send) work.push(exec(...send));
    await Promise.all(work);
  }

  // Save what is pending, then deliver, in one process that outlives the pane.
  sendLater() {
    this.commitEdit();
    if (this.sent || !this.file) return null;
    this.sent = true;
    const script = 'printf %s "$1" | "$0" page save "$2" && "$0" page deliver "$2" 2>/dev/null; true';
    return ["sh", ["-c", script, this.core(), JSON.stringify(this.payload()), this.file], { timeout: 60000 }];
  }

  core() {
    return props()?.core ?? "limpid-core";
  }

  clear() {
    this.replies = new Map();
    this.comments = new Map();
    this.deletions = new Set();
  }

  dirty() {
    return this.replies.size + this.comments.size + this.deletions.size > 0;
  }

  focusSelf() {
    if (this.edit) this.edit.state.focus();
    else if (this.bar) this.bar.state.focus();
    else if (this.review) this.review.state.focus();
    else this.handle.focus();
  }

  say(text, cx) {
    this.flash = text;
    cx.timer.after(4000, (cx) => {
      if (this.flash === text) this.flash = "";
      cx.notify();
    });
  }

  // /read from the agent in props.agent: it writes the page to open here and
  // checks that this pane is still alive.
  follow(cx) {
    const dir = `${home()}/.cache/limpid/herdr`;
    const agent = props().agent;
    this.alive = `${dir}/${agent}.alive`;
    const request = `${dir}/${agent}.json`;
    cx.timer.every(10000, () => {
      exec("touch", [this.alive]);
    });
    cx.spawn(async (cx) => {
      await exec("mkdir", ["-p", dir]);
      await exec("touch", [this.alive]);
      for (;;) {
        const r = await exec("cat", [request]);
        try {
          const page = JSON.parse(r.stdout || "{}").page;
          if (page && page !== this.file) {
            this.open(page, cx);
            this.handle.focus();
          }
        } catch {}
        cx.notify();
        const changed = await watchFolder(dir);
        if (!changed.length) return;
      }
    });
  }

  open(file, cx, fromHistory) {
    const send = this.sendLater();
    if (send) exec(...send);
    this.sent = true;
    if (!fromHistory) {
      this.history = this.history.slice(0, this.history.length - this.back);
      this.history.push(file);
      this.back = 0;
    }
    this.file = file;
    this.page = null;
    this.at = 0;
    this.clear();
    this.match = null;
    this.visual = null;
    const gen = ++this.gen;
    const dir = file.slice(0, file.lastIndexOf("/")) || "/";
    cx.spawn(async (cx) => {
      while (gen === this.gen) {
        await this.load();
        cx.notify();
        const changed = await watchFolder(dir);
        if (!changed.length) return;
      }
    });
  }

  async load() {
    const file = this.file;
    const r = await exec(this.core(), ["page", "blocks", file]);
    if (file !== this.file) return;
    if (r.code !== 0) {
      this.error = r.stderr.trim() || `limpid-core exited ${r.code}`;
      return;
    }
    this.page = build(JSON.parse(r.stdout));
    this.error = null;
    this.at = Math.min(this.at, Math.max(0, this.list().length - 1));
  }

  // Saved comments and replies with the pending ones applied.
  allComments() {
    const all = new Map(this.page.comments);
    for (const key of this.deletions) all.delete(key);
    for (const [key, c] of this.comments) all.set(key, c);
    return all;
  }

  reply(field) {
    return this.replies.get(field) ?? this.page.replies.get(field) ?? "";
  }

  list() {
    return this.page ? rows(this.page, this.allComments()) : [];
  }

  row() {
    return this.list()[this.at];
  }

  payload() {
    return {
      replies: Object.fromEntries(this.replies),
      comments: [...this.comments.values()],
      deletions: [...this.deletions],
    };
  }

  async call(op, input) {
    const args = input === undefined
      ? [this.core(), ["page", op, this.file]]
      : ["sh", ["-c", 'printf %s "$1" | "$0" page "$2" "$3"', this.core(), input, op, this.file]];
    const r = await exec(...args, { timeout: 60000 });
    if (r.code !== 0) throw new Error(r.stderr.trim() || `${op} failed`);
    return r.stdout;
  }

  // The open box's text, into the pending replies and comments.
  commitEdit() {
    const edit = this.edit;
    if (!edit) return;
    const text = edit.state.value().trim();
    if (text === edit.last) return;
    edit.last = text;
    this.sent = false;
    if (edit.kind === "reply") this.replies.set(edit.field, text);
    else if (text) {
      edit.record = { ...edit.record, text };
      this.deletions.delete(edit.record.key);
      this.comments.set(edit.record.key, edit.record);
    } else if (!edit.fresh) {
      this.comments.delete(edit.record.key);
      if (this.page.comments.has(edit.record.key)) this.deletions.add(edit.record.key);
    }
  }

  // Autosave (ops/09): about 500 ms after the last change. Never wakes the agent.
  changed(cx, ms = 500) {
    this.sent = false;
    const tick = ++this.tick;
    cx.timer.after(ms, (cx) => {
      if (tick !== this.tick) return;
      cx.spawn(async (cx) => {
        try {
          await this.save();
        } catch (error) {
          this.say(`Could not save: ${error.message ?? error}`, cx);
        }
        cx.notify();
      });
    });
  }

  async save() {
    this.commitEdit();
    if (!this.dirty()) return;
    const payload = this.payload();
    const before = new Set(this.page.comments.keys());
    const pending = [this.replies, this.comments, this.deletions];
    this.clear();
    try {
      await this.call("save", JSON.stringify(payload));
    } catch (error) {
      // Keep what failed, under anything typed since.
      for (const [k, v] of pending[0]) if (!this.replies.has(k)) this.replies.set(k, v);
      for (const [k, v] of pending[1]) if (!this.comments.has(k)) this.comments.set(k, v);
      for (const k of pending[2]) this.deletions.add(k);
      throw error;
    }
    await this.load();
    // A new comment in a Markdown file gets its key from where it was written.
    const edit = this.edit;
    if (edit?.fresh && !this.page.agent && edit.last) {
      const saved = [...this.page.comments.values()].find((c) => !before.has(c.key) && c.text === edit.last);
      if (saved) {
        edit.record = saved;
        edit.fresh = false;
      }
    } else if (edit?.fresh && this.page.comments.has(edit.record.key)) edit.fresh = false;
  }

  command(name, cx) {
    name = name.replace(/^:+/, "").trim();
    const close = () => run("pane.close", {});
    const task = (work) => cx.spawn(async (cx) => {
      try {
        await work(cx);
      } catch (error) {
        this.say(String(error.message ?? error), cx);
      }
      cx.notify();
    });
    if (name === "q" || name === "wq" || name === "x" || name === "qa") {
      task(async () => {
        await this.save();
        if (!this.sent && (this.page.replies.size || this.page.comments.size)) await this.call("deliver");
        this.sent = true;
        close();
      });
    } else if (name === "q!") {
      this.sent = true;
      close();
    } else if (name === "w") task(async (cx) => { await this.save(); this.say("Saved", cx); });
    else if (name === "export") {
      task(async (cx) => {
        await this.save();
        this.say(`Exported to ${(await this.call("export")).trim()}`, cx);
      });
    } else if (name) this.say(`Not a command: :${name}`, cx);
  }

  // Scroll so `y` (content px) is at the top, using measured row heights.
  scrollTo(y) {
    const tops = [];
    let top = 8;
    for (let i = 0; i < this.list().length; i++) {
      tops.push(top);
      top += this.heights[i] ?? 0;
    }
    const now = this.scroll.offset().y;
    const vh = this.scroll.viewport_size().height;
    if (!vh) return;
    if (y > now) {
      let j = 0;
      tops.forEach((t, i) => { if (t + (this.heights[i] ?? 0) <= y + vh) j = i; });
      this.scroll.scroll_to_item(j);
    } else {
      const j = tops.findIndex((t) => t >= y);
      this.scroll.scroll_to_item(j < 0 ? 0 : j);
    }
  }

  topOf(i) {
    let top = 8;
    for (let k = 0; k < i; k++) top += this.heights[k] ?? 0;
    return top;
  }

  go(i) {
    const n = this.list().length;
    if (!n) return;
    this.at = Math.max(0, Math.min(n - 1, i));
    this.pick = null;
    this.scroll.scroll_to_item(this.at);
  }

  align(where) {
    const vh = this.scroll.viewport_size().height;
    const top = this.topOf(this.at);
    const h = this.heights[this.at] ?? 0;
    this.scrollTo(where === "t" ? top - 8 : where === "b" ? top + h - vh + 8 : top - (vh - h) / 2);
  }

  halfPage(dir, n) {
    const vh = this.scroll.viewport_size().height;
    const now = this.scroll.offset().y;
    const y = Math.max(0, now + (dir * n * vh) / 2);
    const center = y + vh / 2;
    let target = this.at;
    this.list().forEach((_r, i) => {
      const top = this.topOf(i);
      if (top <= center && top + (this.heights[i] ?? 0) >= center) target = i;
    });
    this.at = target;
    this.scrollTo(y);
  }

  stopIndex() {
    return this.row()?.stop ?? 0;
  }

  rowOfStop(stop) {
    return this.list().findIndex((r) => r.kind === "block" && r.stop === stop);
  }

  section(dir, n) {
    const heads = this.page.headings.map((h) => this.page.stops.indexOf(h));
    if (!heads.length) return;
    const stop = this.stopIndex();
    const current = heads.findLastIndex((h) => h <= stop);
    const next = current + dir * n;
    if (next < 0) return this.go(0);
    if (next >= heads.length) return this.go(1e9);
    this.go(this.rowOfStop(heads[next]));
    this.align("t");
  }

  // Inner: the section's blocks under its heading. Around: with the heading.
  sectionRange(inner) {
    const stops = this.page.stops;
    const stop = this.stopIndex();
    let head = -1;
    for (let i = stop; i >= 0; i--) if (stops[i].kind === "heading") { head = i; break; }
    if (head < 0) return [0, stops.length];
    let end = stops.length;
    for (let i = head + 1; i < stops.length; i++) {
      if (stops[i].kind === "heading" && stops[i].level <= stops[head].level) { end = i; break; }
    }
    return [inner ? head + 1 : head, end];
  }

  yankStops(from, to, cx) {
    const stops = this.page.stops.slice(Math.max(0, from), to);
    if (!stops.length) return;
    const s = this.page.source;
    cx.write_to_clipboard(`${stops.map((b) => s.slice(b.from, b.to).trim()).join("\n\n")}\n`);
    this.say(`Yanked ${stops.length} block${stops.length === 1 ? "" : "s"}`, cx);
  }

  yankRows(a, b, cx) {
    const list = this.list();
    const [lo, hi] = a < b ? [a, b] : [b, a];
    const stops = list.slice(lo, hi + 1).filter((r) => r.kind === "block").map((r) => r.stop);
    if (stops.length) this.yankStops(stops[0], stops.at(-1) + 1, cx);
  }

  startEdit(kind, cursor, cx) {
    const r = this.row();
    if (!r) return;
    let edit;
    const field = r.kind === "block" && r.block.kind === "field";
    if (kind === "reply" && !field) return;
    if (field) {
      edit = { kind: "reply", field: r.block.field, value: this.reply(r.block.field) };
    } else if (r.kind === "comment") {
      edit = { kind: "comment", record: r.comment, value: r.comment.text };
    } else {
      const b = r.block;
      const quote = this.pick?.quote ?? quoted(this.page.source.slice(b.from, b.to));
      const turn = "";
      const key = turn ? `${turn}:${b.src}` : b.src;
      const existing = this.allComments().get(key);
      const record = existing ?? { key, src: b.src, turn, lineStart: b.lineStart, lineEnd: b.lineEnd, quote, text: "" };
      edit = { kind: "comment", record, value: record.text, fresh: !existing };
    }
    const state = TextareaState.new({ value: edit.value, placeholder: edit.kind === "reply" ? "Answer" : "Comment" });
    state.set_auto_grow(2, 14);
    // The box takes Ctrl-Enter itself, as submit.
    state.on("change", (_e, cx) => this.changed(cx));
    state.on("submit", (_e, cx) => this.finishEdit(cx));
    state.on("paste_other", (_e, cx) => this.pasteImage(state, cx));
    state.on("blur", (_e, cx) => {
      if (this.edit?.state === state) this.finishEdit(cx);
    });
    edit.last = edit.value.trim();
    const end = edit.value.length;
    if (cursor === "I") state.set_selected_range({ start: 0, end: 0 });
    else if (cursor === "A") state.set_selected_range({ start: end, end });
    this.edit = { ...edit, state, row: this.at };
    state.focus();
    cx.notify();
  }

  // A clipboard image becomes a private file the comment links to, as in
  // limpid-view's editor (init.lua).
  pasteImage(state, cx) {
    cx.spawn(async (cx) => {
      const r = await exec("sh", ["-c", PASTE_IMAGE]);
      const path = r.stdout.trim();
      if (r.code !== 0 || !path) {
        this.say("could not read clipboard image", cx);
      } else if (this.edit?.state === state) {
        state.replace(`[Screenshot](<${path}>)`);
        this.changed(cx);
      }
      cx.notify();
    });
  }

  // Leaving the box keeps its text (ops/06) and saves it now.
  finishEdit(cx) {
    const edit = this.edit;
    if (!edit) return;
    this.commitEdit();
    this.edit = null;
    if (edit.kind === "comment") {
      const i = this.list().findIndex((r) => r.kind === "comment" && r.comment.key === edit.record.key);
      if (i >= 0) this.at = i;
    }
    cx.timer.after(0, () => edit.state.release());
    this.handle.focus();
    this.changed(cx, 0);
    cx.notify();
  }

  remove(cx) {
    const r = this.row();
    if (r?.kind !== "comment") return;
    const key = r.comment.key;
    this.comments.delete(key);
    if (this.page.comments.has(key)) this.deletions.add(key);
    this.go(this.at - 1);
    this.changed(cx, 0);
    cx.notify();
  }

  openBar(kind, cx) {
    const state = InputState.new({ placeholder: kind === "search" ? "Search" : "q    w    wq    export    q!    qa", value: kind === "search" ? this.search : "" });
    state.on("submit", (e, cx) => {
      const value = state.value();
      this.closeBar(cx);
      if (kind === "search") {
        this.search = value;
        this.find(!!e.shift, cx);
      } else this.command(value, cx);
      cx.notify();
    });
    this.bar = { kind, state };
    state.focus();
    cx.notify();
  }

  closeBar(cx) {
    this.bar?.state.release();
    this.bar = null;
    this.handle.focus();
    cx.notify();
  }

  find(backwards, cx) {
    if (!this.search) return;
    const smart = /[A-Z]/.test(this.search);
    const needle = smart ? this.search : this.search.toLowerCase();
    const list = this.list();
    const hits = [];
    list.forEach((r, i) => {
      const text = r.kind === "block" ? r.block.md : r.comment.text;
      const hay = smart ? text : text.toLowerCase();
      for (let at = hay.indexOf(needle); at >= 0; at = hay.indexOf(needle, at + 1)) hits.push({ row: i, from: at, to: at + needle.length });
    });
    if (!hits.length) return this.say(`Not found: ${this.search}`, cx);
    const cur = this.match ?? { row: this.at, from: -1 };
    const after = (h) => h.row > cur.row || (h.row === cur.row && h.from > cur.from);
    const hit = backwards
      ? hits.findLast((h) => !after(h) && !(h.row === cur.row && h.from === cur.from)) ?? hits.at(-1)
      : hits.find(after) ?? hits[0];
    this.match = hit;
    this.go(hit.row);
  }

  startReview(cx) {
    cx.spawn(async (cx) => {
      try {
        await this.save();
        const message = await this.call("review");
        const state = TextareaState.new({ value: message.trimEnd() });
        state.set_rows(18);
        state.on("submit", (_e, cx) => this.closeReview(true, cx));
        this.review = { state };
        state.focus();
      } catch (error) {
        this.say(String(error.message ?? error), cx);
      }
      cx.notify();
    });
  }

  closeReview(send, cx) {
    const review = this.review;
    if (!review) return;
    const text = review.state.value();
    this.review = null;
    cx.timer.after(0, () => review.state.release());
    this.handle.focus();
    if (send) {
      cx.spawn(async (cx) => {
        try {
          await this.call("send", text);
          this.sent = true;
          this.say("Sent", cx);
        } catch (error) {
          this.say(String(error.message ?? error), cx);
        }
        cx.notify();
      });
    }
    cx.notify();
  }

  keys(e, cx) {
    if (this.edit || this.bar || this.review) return;
    const ctrl = e.modifiers.control;
    if (e.modifiers.alt || e.modifiers.platform) return;
    const key = e.key_char && !ctrl ? e.key_char : e.key;
    const handled = this.key(key, ctrl, cx);
    if (handled === false) return;
    cx.stop_propagation();
    cx.notify();
  }

  key(key, ctrl, cx) {
    if (this.help) {
      if (key === "escape" || key === "?") this.help = false;
      return;
    }
    if (key === "f1") { this.rail = !this.rail; return; }
    if (!this.page) return key === "q" ? run("pane.close", {}) : false;
    const pending = this.pending;
    this.pending = null;
    if (/^[0-9]$/.test(key) && !ctrl && (this.count || key !== "0") && (pending || this.row()?.block?.kind !== "field")) {
      this.count += key;
      this.pending = pending;
      return;
    }
    const n = Number(this.count || 1);
    this.count = "";
    const down = key === "j" || key === "down";
    const up = key === "k" || key === "up";
    if (pending === "y" || pending === "yi" || pending === "ya") {
      if (pending !== "y") {
        if (key === "s") this.yankStops(...this.sectionRange(pending === "yi"), cx);
      } else if (key === "i" || key === "a") this.pending = `y${key}`;
      else if (key === "y") this.yankRows(this.at, this.at, cx);
      else if (down || up) this.yankRows(this.at, this.at + (down ? n : -n), cx);
      else if (key === "G") this.yankStops(this.stopIndex(), this.page.stops.length, cx);
      return;
    }
    if (this.visual !== null) {
      if (key === "v" || key === "escape") { this.visual = null; return; }
      if (key === "y") { this.yankRows(this.visual, this.at, cx); this.visual = null; return; }
    }
    if (ctrl && (key === "down" || key === "up")) return this.section(key === "down" ? 1 : -1, n);
    if (ctrl && (key === "d" || key === "u")) return this.halfPage(key === "d" ? 1 : -1, n);
    if (ctrl && key === "s") {
      this.changed(cx, 0);
      return;
    }
    if (ctrl) return false;
    if (key === "g") {
      if (pending === "g") this.go(0);
      else this.pending = "g";
      return;
    }
    if (key === "z") { this.pending = "z"; return; }
    if (pending === "z" && (key === "t" || key === "b")) return this.align(key);
    if (pending === "z" && key === "z") return this.align("z");
    if (down || up) return this.go(this.at + (down ? n : -n));
    if (key === "?") { this.help = true; return; }
    if (key === "Q") {
      const i = this.list().findIndex((r) => r.kind === "block" && r.block.kind === "field" && !this.reply(r.block.field).trim());
      if (i >= 0) this.go(i);
      else this.say("No unanswered questions", cx);
      return;
    }
    const r = this.row();
    const field = r?.kind === "block" && r.block.kind === "field" ? r.block : null;
    if (field && /^[1-9]$/.test(key)) {
      const option = field.options[Number(key) - 1];
      if (option !== undefined) {
        this.replies.set(field.field, option);
        this.changed(cx, 0);
      }
      return;
    }
    if (field && (key === "enter" || key === "i")) return this.startEdit("reply", null, cx);
    if (key === "enter" && r?.kind === "comment") return this.startEdit("comment", null, cx);
    if (!field && (key === "i" || key === "I" || key === "A")) return this.startEdit("comment", key, cx);
    if (key === "c" || key === "o") return this.startEdit("comment", null, cx);
    if (key === "x") return this.remove(cx);
    if (key === "v") { this.visual = this.at; return; }
    if (key === "y") { this.pending = "y"; return; }
    if (key === "Y") return this.yankStops(0, this.page.stops.length, cx);
    if (key === "S") return this.startReview(cx);
    if (key === "t") { this.rail = !this.rail; return; }
    if (key === "{" || key === "}") return this.section(key === "}" ? 1 : -1, n);
    if (key === "pagedown" || key === "pageup") return this.halfPage(key === "pagedown" ? 1 : -1, n);
    if (key === "G") return this.go(1e9);
    if (key === "q") return this.command("q", cx);
    if (key === ":") return this.openBar("command", cx);
    if (key === "/") return this.openBar("search", cx);
    if (key === "n" || key === "N") return this.find(key === "N", cx);
    if (key === "r") {
      cx.spawn(async (cx) => { await this.load(); cx.notify(); });
      return;
    }
    if (key === "[" || key === "]") {
      const back = this.back + (key === "[" ? 1 : -1);
      if (back < 0 || back >= this.history.length) return;
      this.back = back;
      return this.open(this.history[this.history.length - 1 - back], cx, true);
    }
    if (key === "+" || key === "=" || key === "-" || key === "0") {
      this.zoom = key === "0" ? 1 : Math.max(0.5, Math.min(2, this.zoom + (key === "-" ? -0.1 : 0.1)));
      return;
    }
    if (key === "escape") { this.pick = null; this.match = null; return; }
    return false;
  }

  renderEditor(t) {
    const edit = this.edit;
    return v_flex().px(12).py(10).gap(6).rounded(12).bg(t.code).border_2().border_color(t.accent)
      .on_key_down((e, cx) => {
        if (e.key === "escape" || (e.key === "enter" && e.modifiers.control)) this.finishEdit(cx);
        else if (e.key === "s" && e.modifiers.control) this.changed(cx, 0);
        else return;
        cx.stop_propagation();
      })
      .child(h_flex().justify_between().text_size(12).text_color(t.muted)
        .child(edit.kind === "reply" ? `answer ${edit.field.replace(/^q/, "")}` : "comment")
        .child("INSERT"))
      .child(Textarea.new(edit.state))
      .child(div().text_size(12).text_color(t.dim).child("Saved as you type · Esc to leave · paste an image to attach it"));
  }

  renderField(b, t) {
    const answer = this.reply(b.field);
    const pending = this.replies.has(b.field);
    return v_flex().gap(4)
      .child(div().font_semibold().child(`${b.field.replace(/^q/, "")}. ${b.prompt}`))
      .children(b.options.map((o, i) =>
        h_flex().pl(16).gap(10).text_color(o === answer ? t.accent : t.muted)
          .child(div().flex_none().text_color(o === answer ? t.accent : t.dim).child(`${i + 1}`))
          .child(div().flex_1().child(o))))
      .child(div().ml(16).mt(4).px(12).py(8).rounded(10).bg(t.raised)
        .text_color(answer ? t.foreground : t.dim)
        .child(answer ? `${answer}${pending ? "  •" : ""}` : "No answer yet (1–9, Enter)"));
  }

  renderRow(r, i, t) {
    const active = i === this.at;
    const [lo, hi] = this.visual === null ? [-1, -1] : [Math.min(this.visual, this.at), Math.max(this.visual, this.at)];
    const keyboard = !this.edit && !this.bar;
    let frame = div().id(`r-${i}`).mx(8).px(16).py(6).rounded(10).border_1()
      .border_color(active && keyboard ? t.edge : "#00000000")
      .when(active, (el) => el.bg(t.focus))
      .when(i >= lo && i <= hi, (el) => el.bg(t.selection))
      .on_size_change((size, cx) => { this.heights[i] = size.height / (settings().zoom ?? 1); })
      .on_click((_e, cx) => {
        if (this.at !== i) this.pick = null;
        this.at = i;
        this.handle.focus();
        cx.notify();
      });
    const editing = this.edit?.kind === "comment" ? this.edit.record.key : null;
    if (r.kind === "comment" && r.comment.key === editing) return frame.child(this.renderEditor(t));
    if (r.kind === "comment") {
      const c = r.comment;
      const pending = this.comments.has(c.key);
      return frame.child(
        v_flex().px(12).py(10).rounded(12).bg(t.raised).border_1().border_color(t.rule).gap(4)
          .child(div().text_size(12).text_color(t.accent).child(pending ? "comment •" : "comment"))
          .child(TextView.markdown(`c-${i}`, c.text).selectable(true)),
      );
    }
    const b = r.block;
    frame = frame.pl(16 + Math.max(0, b.depth - 1) * 24);
    if (b.kind === "field") frame = frame.child(this.renderField(b, t));
    else {
      let view = TextView.markdown(`md-${i}-${b.start}`, b.md).selectable(true).raw_html(false);
      if (this.match?.row === i) view = view.highlight_range(this.match.from, this.match.to, t.selection);
      view = view.on_selection_change((sel, cx) => {
        if (!sel) return;
        this.at = i;
        this.pick = { quote: quoted(sel.text) };
        cx.notify();
      });
      frame = frame.child(view);
    }
    const boxHere = this.edit?.row === i && (this.edit.kind === "reply" || !this.list().some((x) => x.kind === "comment" && x.comment.key === editing));
    if (boxHere) frame = frame.child(div().mt(4).child(this.renderEditor(t)));
    return frame;
  }

  renderRail(t) {
    const stop = this.stopIndex();
    const heads = this.page.headings;
    const current = heads.findLast((h) => this.page.stops.indexOf(h) <= stop);
    return v_flex().id("rail").w(220).flex_none().min_h(0).py(8).gap(2).bg(t.chrome).border_r(1).border_color(t.border)
      .overflow_y_scrollbar().text_size(12)
      .children(heads.map((h, k) =>
        div().id(`h-${k}`).pl(8 + (h.level - 1) * 12).pr(8).py(2).truncate()
          .text_color(h === current ? t.foreground : t.muted)
          .hover((s) => s.bg(t.hover))
          .on_click((_e, cx) => {
            this.go(this.rowOfStop(this.page.stops.indexOf(h)));
            this.handle.focus();
            cx.notify();
          })
          .child(h.text)));
  }

  renderHelp(t) {
    return v_flex().id("help").flex_1().min_h(0).p(16).gap(4).overflow_y_scrollbar()
      .child(div().font_semibold().mb(8).child("Keys"))
      .children(KEYMAP.map(([keys, action]) =>
        h_flex().gap(12).child(div().w(240).flex_none().text_color(t.accent).child(keys)).child(div().child(action))))
      .child(div().mt(8).text_color(t.dim).child("? or Esc to close"));
  }

  renderReview(t) {
    return v_flex().flex_1().min_h(0).p(16).gap(8)
      .on_key_down((e, cx) => {
        if (e.key === "escape") this.closeReview(false, cx);
        else if (e.key === "enter" && e.modifiers.control) this.closeReview(true, cx);
        else return;
        cx.stop_propagation();
      })
      .child(div().font_semibold().child("Review"))
      .child(Textarea.new(this.review.state))
      .child(div().text_size(12).text_color(t.dim).child("Ctrl-Enter to send · Esc to close"));
  }

  render(cx) {
    const t = palette();
    const page = this.page;
    const list = page ? this.list() : [];
    const r = list[this.at];
    let status = r?.kind === "block" ? `L${r.block.lineStart}-${r.block.lineEnd} ${r.block.kind}` : r ? "comment" : "";
    const mode = this.edit ? "EDITOR" : this.review ? "REVIEW" : this.visual !== null ? "VISUAL" : this.bar ? "COMMAND" : "NORMAL";
    if (this.count || this.pending) status = `${this.count}${this.pending ?? ""}  ${status}`;
    let body;
    if (this.error) body = div().p(16).text_color(t.blocked).child(this.error);
    else if (!page) body = div().p(16).text_color(t.muted).child(this.file ? "Loading…" : "Waiting for /read");
    else if (this.help) body = this.renderHelp(t);
    else if (this.review) body = this.renderReview(t);
    else {
      body = h_flex().flex_1().min_h(0).items_start()
        .when(this.rail, (el) => el.child(this.renderRail(t)))
        .child(div().id("rows").flex_1().h_full().min_h(0).py(8).overflow_y_scrollbar().track_scroll(this.scroll)
          .children(list.map((row, i) => this.renderRow(row, i, t))));
    }
    const bar = this.bar
      ? h_flex().px(12).py(4).gap(6).items_center().bg(t.chrome).border_t(1).border_color(t.border)
          .on_key_down((e, cx) => {
            if (e.key !== "escape") return;
            this.closeBar(cx);
            cx.stop_propagation();
          })
          .child(div().text_color(t.accent).child(this.bar.kind === "search" ? "/" : ":"))
          .child(div().flex_1().child(Input.new(this.bar.state)))
      : null;
    return v_flex()
      .id("limpid")
      .size_full()
      .bg(t.background)
      .text_color(t.foreground)
      .text_size(18 * this.zoom)
      .track_focus(this.handle)
      .on_key_down((e, cx) => this.keys(e, cx))
      .child(body)
      .when(!!bar, (el) => el.child(bar))
      .child(
        h_flex().px(16).h(30).flex_none().gap(12).items_center().bg(t.chrome).border_t(1).border_color(t.rule).text_size(13)
          .child(div().flex_none().font_semibold().text_color(t.accent).child(mode))
          .child(div().flex_1().truncate().text_color(t.muted).child(`${page?.title ?? "Limpid"}${this.dirty() ? " •" : ""}`))
          .child(div().flex_none().text_color(this.flash ? t.accent : t.dim).child(this.flash || status)),
      );
  }
}

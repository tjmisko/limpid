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
  ["O", "Comment above the focused block"],
  ["e", "Edit the focused block's Markdown"],
  ["x / dd", "Cut the focused comment or reply"],
  ["p / P", "Paste as a comment below / above (on a question: its answer)"],
  ["u / Ctrl-r", "Undo / redo"],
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

// UTF-8 length, for limpid-core's byte offsets.
function bytes(text) {
  let n = 0;
  for (const ch of text) {
    const code = ch.codePointAt(0);
    n += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
  }
  return n;
}

// Rough plain text of a block's Markdown, for Copy.
const plain = (md) => md.replace(/^\s*(#+|>|[-*+]|\d+\.)\s+/gm, "").replace(/[*_`~]/g, "").replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1").trim();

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
    this.undo = [];
    this.redo = [];
    this.menu = null; // { x, y, row, items, at }
    this.gen = 0;
    this.tick = 0;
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
    if (!this.file) return null;
    const script = 'tmp=$(mktemp "${TMPDIR:-/tmp}/limpid-page-XXXXXX") || exit 1; printf %s "$1" > "$tmp"; "$0" page close "$2" "$tmp" 2>/dev/null; code=$?; rm -f "$tmp"; exit $code';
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
    if (!fromHistory) {
      this.history = this.history.slice(0, this.history.length - this.back);
      this.history.push(file);
      this.back = 0;
    }
    this.file = file;
    this.page = null;
    this.at = 0;
    this.clear();
    this.undo = [];
    this.redo = [];
    this.menu = null;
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
    try {
      this.page = build(JSON.parse(r.stdout));
    } catch (error) {
      this.error = `Could not read the page from ${this.core()}: ${error}`;
      return;
    }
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
      : ["sh", ["-c", 'tmp=$(mktemp "${TMPDIR:-/tmp}/limpid-page-XXXXXX") || exit 1; printf %s "$1" > "$tmp"; "$0" page "$2" "$3" "$tmp"; code=$?; rm -f "$tmp"; exit $code', this.core(), input, op, this.file]];
    const r = await exec(...args, { timeout: 60000 });
    if (r.code !== 0) throw new Error(r.stderr.trim() || `${op} failed`);
    return r.stdout;
  }

  // The open box's text, into the pending replies and comments.
  commitEdit() {
    const edit = this.edit;
    if (!edit || edit.kind === "block") return;
    const text = edit.state.value().trim();
    if (text === edit.last) return;
    edit.last = text;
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
    const pending = [this.replies, this.comments, this.deletions];
    this.clear();
    let result;
    try {
      result = JSON.parse(await this.call("save", JSON.stringify(payload)));
    } catch (error) {
      // Keep what failed, under anything typed since.
      for (const [k, v] of pending[0]) if (!this.replies.has(k)) this.replies.set(k, v);
      for (const [k, v] of pending[1]) if (!this.comments.has(k)) this.comments.set(k, v);
      for (const k of pending[2]) this.deletions.add(k);
      throw error;
    }
    await this.load();
    const moved = result.comments ?? {};
    const remap = (c) => (c && moved[c.key] && moved[c.key] !== c.key ? { ...(this.page.comments.get(moved[c.key]) ?? c), key: moved[c.key] } : c);
    for (const e of [...this.undo, ...this.redo]) {
      if (e.kind !== "comment") continue;
      if (moved[e.key]) e.key = moved[e.key];
      e.before = remap(e.before);
      e.after = remap(e.after);
    }
    // A new comment in a Markdown file gets its key from where it was written.
    const edit = this.edit;
    if (edit?.kind === "comment") {
      const key = result.comments?.[edit.record.key];
      const saved = key ? this.page.comments.get(key) : null;
      if (saved) {
        edit.record = saved;
        edit.fresh = false;
      }
    }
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
      task(async (cx) => {
        this.commitEdit();
        this.say("Sending…", cx);
        await this.call("close", JSON.stringify(this.payload()));
        close();
      });
    } else if (name === "q!") {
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

  startEdit(kind, cursor, cx, above = false) {
    const r = this.row();
    if (!r) return;
    let edit;
    const field = r.kind === "block" && r.block.kind === "field";
    if (kind === "reply" && !field) return;
    if (kind === "block") {
      if (r.kind !== "block") return;
      const b = r.block;
      const old = this.page.source.slice(b.from, b.to);
      const body = old.trimEnd();
      edit = { kind: "block", start: b.start, old, tail: old.slice(body.length), value: body };
    } else if (field) {
      edit = { kind: "reply", field: r.block.field, value: this.reply(r.block.field) };
    } else if (r.kind === "comment" && !above) {
      edit = { kind: "comment", record: r.comment, value: r.comment.text };
    } else {
      // Above: on the block before, as limpid-view's P and O do.
      const b = above ? this.page.stops[Math.max(0, r.stop - 1)] : r.block;
      const quote = (!above && this.pick?.quote) || quoted(this.page.source.slice(b.from, b.to));
      const turn = "";
      const key = turn ? `${turn}:${b.src}` : b.src;
      const existing = this.allComments().get(key);
      const anchor = this.page.stops.indexOf(b);
      const record = existing ?? { key, src: b.src, turn, anchor, lineStart: b.lineStart, lineEnd: b.lineEnd, quote, text: "" };
      edit = { kind: "comment", record, value: record.text, fresh: !existing };
    }
    const state = TextareaState.new({ value: edit.value });
    state.set_auto_grow(2, 14);
    // The box takes Ctrl-Enter itself, as submit.
    if (edit.kind !== "block") state.on("change", (_e, cx) => this.changed(cx));
    state.on("submit", (_e, cx) => this.finishEdit(cx));
    state.on("paste_other", (_e, cx) => this.pasteImage(state, cx));
    state.on("blur", (_e, cx) => {
      if (this.edit?.state === state) this.finishEdit(cx);
    });
    edit.last = edit.value.trim();
    edit.before = edit.kind === "reply" ? this.reply(edit.field) : edit.kind === "comment" && !edit.fresh ? edit.record : null;
    const end = edit.value.length;
    if (cursor === "I") state.set_selected_range({ start: 0, end: 0 });
    else if (cursor === "A") state.set_selected_range({ start: end, end });
    const row = above && !field ? this.rowOfStop(Math.max(0, r.stop - 1)) : this.at;
    this.edit = { ...edit, state, row };
    state.focus();
    cx.notify();
  }

  // A clipboard image becomes a private file the comment links to, as in
  // limpid-view's editor (init.lua).
  pasteImage(state, cx) {
    cx.spawn(async (cx) => {
      const r = await exec(this.core(), ["clipboard", "image"]);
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
    if (edit.kind === "block") {
      const text = edit.state.value().trimEnd() + edit.tail;
      cx.timer.after(0, () => edit.state.release());
      this.handle.focus();
      if (text !== edit.old) {
        const entry = { kind: "block", start: edit.start, before: edit.old, after: text };
        this.task(cx, async () => {
          await this.editBlock(entry.start, edit.old, text);
          this.record(entry);
        });
      }
      cx.notify();
      return;
    }
    if (edit.kind === "reply" && edit.before !== this.reply(edit.field)) {
      this.record({ kind: "reply", field: edit.field, before: edit.before, after: this.reply(edit.field) });
    } else if (edit.kind === "comment") {
      const after = this.allComments().get(edit.record.key) ?? null;
      if (after?.text !== edit.before?.text) this.record({ kind: "comment", key: edit.record.key, before: edit.before, after });
    }
    if (edit.kind === "comment") {
      const i = this.list().findIndex((r) => r.kind === "comment" && r.comment.key === edit.record.key);
      if (i >= 0) this.at = i;
    }
    cx.timer.after(0, () => edit.state.release());
    this.handle.focus();
    this.changed(cx, 0);
    cx.notify();
  }

  task(cx, work) {
    cx.spawn(async (cx) => {
      try {
        await work(cx);
      } catch (error) {
        this.say(String(error.message ?? error), cx);
      }
      cx.notify();
    });
  }

  record(entry) {
    this.undo.push(entry);
    this.redo = [];
  }

  setComment(key, record) {
    if (record) {
      this.deletions.delete(record.key);
      this.comments.set(record.key, record);
    } else {
      this.comments.delete(key);
      if (this.page.comments.has(key)) this.deletions.add(key);
    }
  }

  async editBlock(start, old, text) {
    await this.call("edit-block", JSON.stringify({ start, end: start + bytes(old), old, text }));
    await this.load();
    const i = this.list().findIndex((r) => r.kind === "block" && r.block.start === start);
    if (i >= 0) this.at = i;
  }

  // Undo (back) or redo one step of this pane's history.
  travel(back, cx) {
    const from = back ? this.undo : this.redo;
    const entry = from.pop();
    if (!entry) return this.say(back ? "Already at oldest change" : "Already at newest change", cx);
    const to = back ? entry.before : entry.after;
    const other = () => (back ? this.redo : this.undo).push(entry);
    if (entry.kind === "block") {
      this.task(cx, async () => {
        try {
          await this.editBlock(entry.start, back ? entry.after : entry.before, to);
          other();
        } catch (error) {
          from.push(entry);
          throw error;
        }
      });
      return;
    }
    if (entry.kind === "reply") this.replies.set(entry.field, to ?? "");
    else this.setComment(entry.key, to);
    other();
    this.changed(cx, 0);
  }

  // x / dd: a comment or reply leaves the page and lands on the clipboard.
  remove(cx) {
    const r = this.row();
    const field = r?.kind === "block" && r.block.kind === "field" ? r.block.field : null;
    if (field) {
      const before = this.reply(field);
      if (!before) return this.say("No answer to cut", cx);
      cx.write_to_clipboard(before);
      this.replies.set(field, "");
      this.record({ kind: "reply", field, before, after: "" });
    } else if (r?.kind === "comment") {
      const key = r.comment.key;
      cx.write_to_clipboard(r.comment.text);
      this.setComment(key, null);
      this.record({ kind: "comment", key, before: r.comment, after: null });
      this.go(this.at - 1);
    } else return this.say("Only comments and replies can be cut", cx);
    this.changed(cx, 0);
    cx.notify();
  }

  // p / P: the clipboard as a fresh comment below / above, or a question's answer.
  paste(above, cx) {
    const text = cx.read_from_clipboard()?.trim();
    if (!text) return this.say("Clipboard is empty", cx);
    const r = this.row();
    if (!r) return;
    if (r.kind === "block" && r.block.kind === "field") {
      const field = r.block.field;
      const before = this.reply(field);
      this.replies.set(field, text);
      this.record({ kind: "reply", field, before, after: text });
    } else {
      const stop = above ? Math.max(0, r.stop - 1) : r.stop;
      const b = this.page.stops[stop];
      if (this.allComments().has(b.src)) return this.say("That block already has a comment", cx);
      const record = { key: b.src, src: b.src, turn: "", anchor: stop, lineStart: b.lineStart, lineEnd: b.lineEnd, quote: quoted(this.page.source.slice(b.from, b.to)), text };
      this.setComment(record.key, record);
      this.record({ kind: "comment", key: record.key, before: null, after: record });
      const i = this.list().findIndex((x) => x.kind === "comment" && x.comment.key === record.key);
      if (i >= 0) this.at = i;
    }
    this.changed(cx, 0);
  }

  // The right-click menu's items for row i, as in limpid-view (ops/05).
  menuItems(i, cx, answer) {
    const r = this.list()[i];
    if (!r) return [];
    if (r.kind === "comment" || (answer && r.block?.kind === "field")) {
      return [["Edit", () => this.startEdit(r.kind === "comment" ? "comment" : "reply", null, cx)], ["Delete", () => this.remove(cx)]];
    }
    const pick = this.at === i ? this.pick : null;
    if (pick?.text) {
      return [["Copy", () => cx.write_to_clipboard(pick.text)], ["Comment on selection", () => this.startEdit("comment", null, cx)]];
    }
    const b = r.block;
    const items = [
      ["Copy", () => cx.write_to_clipboard(plain(b.md))],
      ["Copy as Markdown", () => cx.write_to_clipboard(`${this.page.source.slice(b.from, b.to).trim()}\n`)],
    ];
    if (b.kind === "field") items.push(["Answer", () => this.startEdit("reply", null, cx)]);
    items.push(["Comment", () => this.startEdit("comment", null, cx)]);
    items.push(["Edit block", () => this.startEdit("block", null, cx)]);
    return items;
  }

  runMenu(k, cx) {
    const menu = this.menu;
    this.menu = null;
    const item = menu?.items[k];
    if (!item) return;
    this.at = menu.row;
    item[1]();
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
    if (this.menu) {
      const n = this.menu.items.length;
      if (key === "escape") this.menu = null;
      else if (key === "down" || key === "j") this.menu.at = (this.menu.at + 1) % n;
      else if (key === "up" || key === "k") this.menu.at = (this.menu.at + n - 1) % n;
      else if (key === "enter") this.runMenu(this.menu.at, cx);
      return;
    }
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
    if (ctrl && key === "r") return this.travel(false, cx);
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
        const before = this.reply(field.field);
        if (before !== option) {
          this.replies.set(field.field, option);
          this.record({ kind: "reply", field: field.field, before, after: option });
          this.changed(cx, 0);
        }
      }
      return;
    }
    if (field && (key === "enter" || key === "i")) return this.startEdit("reply", null, cx);
    if (key === "enter" && r?.kind === "comment") return this.startEdit("comment", null, cx);
    if (!field && (key === "i" || key === "I" || key === "A")) return this.startEdit("comment", key, cx);
    if (key === "c" || key === "o") return this.startEdit("comment", null, cx);
    if (key === "O") return this.startEdit("comment", null, cx, true);
    if (key === "x") return this.remove(cx);
    if (key === "d") {
      if (pending === "d") this.remove(cx);
      else this.pending = "d";
      return;
    }
    if (key === "p" || key === "P") return this.paste(key === "P", cx);
    if (key === "u") return this.travel(true, cx);
    if (key === "e") return this.startEdit("block", null, cx);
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
    return v_flex().px(12).py(8).rounded(12).bg(t.code).border_2().border_color(t.accent)
      .on_key_down((e, cx) => {
        if (e.key === "escape" || (e.key === "enter" && e.modifiers.control)) this.finishEdit(cx);
        else if (e.key === "s" && e.modifiers.control) this.changed(cx, 0);
        else return;
        cx.stop_propagation();
      })
      .child(Textarea.new(edit.state));
  }

  card(id, text, t) {
    return v_flex().px(12).py(10).rounded(12).bg(t.raised).border_1().border_color(t.rule)
      .child(TextView.markdown(id, text).selectable(true));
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
      .on_mouse_down("right", () => { this.menuRow = i; })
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
      return frame.child(this.card(`c-${i}`, c.text, t));
    }
    const b = r.block;
    frame = frame.pl(16 + Math.max(0, b.depth - 1) * 24);
    {
      let view = TextView.markdown(`md-${i}-${b.start}`, b.md).selectable(true).raw_html(false);
      if (this.match?.row === i) view = view.highlight_range(this.match.from, this.match.to, t.selection);
      view = view.on_selection_change((sel, cx) => {
        if (!sel) return;
        this.at = i;
        this.pick = { quote: quoted(sel.text), text: sel.text };
        cx.notify();
      });
      frame = frame.child(view);
    }
    // An answer reads like a comment under its question.
    const answer = b.kind === "field" ? this.reply(b.field) : "";
    const answering = this.edit?.kind === "reply" && this.edit.field === b.field;
    if (answer && !answering) frame = frame.child(div().mt(6).on_mouse_down("right", () => { this.menuAnswer = true; }).child(this.card(`a-${i}`, answer, t)));
    const boxHere = this.edit?.row === i && (this.edit.kind !== "comment" || !this.list().some((x) => x.kind === "comment" && x.comment.key === editing));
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
    const menu = this.menu
      ? v_flex().absolute().left(this.menu.x).top(this.menu.y).min_w(180).py(4).rounded(8).bg(t.raised).border_1().border_color(t.border).shadow_md()
          .on_mouse_down_out((_e, cx) => { this.menu = null; cx.notify(); })
          .children(this.menu.items.map(([label], k) =>
            div().id(`m-${k}`).px(12).py(4).cursor_pointer()
              .when(k === this.menu.at, (el) => el.bg(t.focus).text_color(t.accent))
              .hover((s) => s.bg(t.hover))
              .on_click((_e, cx) => { cx.stop_propagation(); this.runMenu(k, cx); })
              .child(label)))
      : null;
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
      .relative()
      .on_key_down((e, cx) => this.keys(e, cx))
      .on_mouse_down("right", (e, cx) => {
        const i = this.menuRow;
        const answer = this.menuAnswer;
        this.menuRow = null;
        this.menuAnswer = false;
        if (i === undefined || i === null || this.edit || this.bar || this.review) return;
        const items = this.menuItems(i, cx, answer);
        if (!items.length) return;
        const p = e.local_position ?? e.position;
        this.menu = { x: p.x, y: p.y, row: i, items, at: 0 };
        this.handle.focus();
        cx.notify();
      })
      .child(body)
      .when(!!menu, (el) => el.child(menu))
      .when(!!bar, (el) => el.child(bar))
      .child(
        h_flex().px(16).h(30).flex_none().gap(12).items_center().bg(t.chrome).border_t(1).border_color(t.rule).text_size(13)
          .child(div().flex_none().font_semibold().text_color(t.accent).child(mode))
          .child(div().flex_1().truncate().text_color(t.muted).child(`${page?.title ?? "Limpid"}${this.dirty() ? " •" : ""}`))
          .child(div().flex_none().text_color(this.flash ? t.accent : t.dim).child(this.flash || status)),
      );
  }
}

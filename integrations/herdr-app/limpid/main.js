// A Limpid page in a pane: props { page } is an agent page's .md or any .md file.
import { View, div } from "gpui-kit";
import { v_flex, h_flex, ScrollHandle, TextView } from "gpui-base";
import { exec, watchFolder, nextCommand, checking, props, theme, run } from "herdr";

// Byte offsets from limpid-core to UTF-16 offsets into the same string.
function utf16At(text, byte) {
  let bytes = 0;
  let i = 0;
  while (i < text.length && bytes < byte) {
    const code = text.codePointAt(i);
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    i += code > 0xffff ? 2 : 1;
  }
  return i;
}

export default class Limpid extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    this.scroll = ScrollHandle.new();
    this.page = null;
    this.error = null;
    this.at = 0;
    this.picked = null;
    if (checking()) return;
    cx.spawn(async (cx) => {
      for (;;) {
        const command = await nextCommand();
        if (command === "focus") this.handle.focus();
        cx.notify();
      }
    });
    this.watch(cx);
  }

  watch(cx) {
    const file = props()?.page;
    if (!file) return;
    const dir = file.slice(0, file.lastIndexOf("/")) || "/";
    cx.spawn(async (cx) => {
      for (;;) {
        await this.load();
        cx.notify();
        const changed = await watchFolder(dir);
        if (!changed.length) return;
      }
    });
  }

  async load() {
    const file = props()?.page;
    const r = await exec(props()?.core ?? "limpid-core", ["page", "blocks", file]);
    if (r.code !== 0) {
      this.error = r.stderr.trim() || `limpid-core exited ${r.code}`;
      return;
    }
    const data = JSON.parse(r.stdout);
    // Top-level blocks are what the pane steps through; nested ones resolve selections.
    const s = data.source;
    const blocks = data.blocks.map((b) => ({ ...b, from: utf16At(s, b.start), to: utf16At(s, b.end) }));
    this.page = { ...data, blocks, top: blocks.filter((b) => b.depth === 0) };
    this.at = Math.min(this.at, Math.max(0, this.page.top.length - 1));
    this.error = null;
  }

  // The innermost block holding [from, to) in the whole source.
  blockAt(from, to) {
    let best = null;
    for (const b of this.page.blocks) {
      if (b.kind === "annotation" || b.from > from || b.to < to) continue;
      if (!best || b.depth >= best.depth) best = b;
    }
    return best;
  }

  move(step) {
    const n = this.page?.top.length ?? 0;
    if (!n) return;
    this.at = Math.max(0, Math.min(n - 1, this.at + step));
    this.picked = null;
    this.scroll.scroll_to_item(this.at);
  }

  keys(e, cx) {
    const k = e.key;
    if (k === "j" || k === "down") this.move(1);
    else if (k === "k" || k === "up") this.move(-1);
    else if (k === "g") this.move(-1e9);
    else if (k === "G" || (k === "g" && e.modifiers.shift)) this.move(1e9);
    else if (k === "q") return run("pane.close", {});
    else return;
    cx.stop_propagation();
    cx.notify();
  }

  renderBlock(b, i, t) {
    const s = this.page.source;
    const active = i === this.at;
    const frame = div()
      .id(`b-${i}`)
      .px(16)
      .py(4)
      .border_l(3)
      .border_color(active ? t.accent : t.background)
      .on_click((_e, cx) => {
        this.at = i;
        this.picked = null;
        this.handle.focus();
        cx.notify();
      });
    if (b.kind === "annotation") {
      const label = b.field ? `reply ${b.field}` : "comment";
      return frame.child(
        v_flex().p(8).rounded(6).bg(t.raised).gap(2)
          .child(div().text_size(11).text_color(t.muted).child(label))
          .child(div().child(b.text)),
      );
    }
    let view = TextView.markdown(`md-${i}-${b.start}`, s.slice(b.from, b.to)).selectable(true).raw_html(false);
    const picked = this.picked;
    if (picked && picked.from >= b.from && picked.to <= b.to) {
      view = view.highlight_range(picked.from - b.from, picked.to - b.from, t.selection);
    }
    view = view.on_selection_change((sel, cx) => {
      if (!sel?.range) return;
      const from = b.from + sel.range.start;
      const to = b.from + sel.range.end;
      const block = this.blockAt(from, to) ?? b;
      this.at = i;
      this.picked = { ...block, quote: sel.text };
      cx.notify();
    });
    return frame.child(view);
  }

  render(cx) {
    const t = theme();
    const page = this.page;
    const picked = this.picked ?? page?.top[this.at];
    const status = picked ? `L${picked.lineStart}-${picked.lineEnd} ${picked.kind}` : "";
    const body = this.error
      ? div().p(16).text_color(t.blocked).child(this.error)
      : !page
        ? div().p(16).text_color(t.muted).child(props()?.page ? "Loading…" : "No page")
        : div()
            .id("blocks")
            .flex_1()
            .min_h(0)
            .py(8)
            .overflow_y_scrollbar()
            .track_scroll(this.scroll)
            .children(page.top.map((b, i) => this.renderBlock(b, i, t)));
    return v_flex()
      .id("limpid")
      .size_full()
      .bg(t.background)
      .text_color(t.foreground)
      .text_size(14)
      .track_focus(this.handle)
      .on_key_down((e, cx) => this.keys(e, cx))
      .child(
        h_flex().px(12).h(28).flex_none().gap(8).items_center().bg(t.chrome).border_b(1).border_color(t.border)
          .child(div().flex_1().truncate().text_size(12).child(page?.title ?? "Limpid"))
          .child(div().text_size(12).text_color(t.muted).child(status)),
      )
      .child(body);
  }
}

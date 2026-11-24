// The page as the pane shows it: stops to step through, plus the reader's
// pending replies and comments, in the shapes `limpid-core page save` takes.

export const CONTAINERS = new Set(["list", "quote", "footnote"]);

// Byte offsets from limpid-core to UTF-16 offsets into the same string.
export function utf16At(text, byte) {
  let bytes = 0;
  let i = 0;
  while (i < text.length && bytes < byte) {
    const code = text.codePointAt(i);
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    i += code > 0xffff ? 2 : 1;
  }
  return i;
}

// A nested block's Markdown, from the start of its line (keeps its list
// marker or quote prefix) with the shared indent removed.
function sliceOf(source, b) {
  const from = b.depth > 0 ? source.lastIndexOf("\n", b.from - 1) + 1 : b.from;
  const lines = source.slice(from, b.to).split("\n");
  const indents = lines.filter((l) => l.trim()).map((l) => l.match(/^ */)[0].length);
  const cut = indents.length ? Math.min(...indents) : 0;
  return { text: lines.map((l) => l.slice(cut)).join("\n"), from, cut };
}

export function build(data) {
  const s = data.source;
  const blocks = data.blocks.map((b) => ({ ...b, from: utf16At(s, b.start), to: utf16At(s, b.end), src: `${b.start}-${b.end}` }));
  const stops = [];
  const replies = new Map();
  const comments = new Map();
  for (const b of blocks) {
    if (b.kind === "annotation") {
      if (b.field) replies.set(b.field, b.text);
      else {
        const key = `file:${b.src}`;
        comments.set(key, { key, src: `${b.target[0]}-${b.target[1]}`, turn: "", lineStart: b.lineStart, lineEnd: b.lineEnd, quote: "", text: b.text });
      }
      continue;
    }
    if (CONTAINERS.has(b.kind)) continue;
    const slice = sliceOf(s, b);
    stops.push({ ...b, md: slice.text, mdFrom: slice.from, cut: slice.cut });
  }
  for (const [field, text] of Object.entries(data.saved?.replies ?? {})) replies.set(field, text);
  for (const [key, c] of Object.entries(data.saved?.comments ?? {})) {
    const [turn, src] = key.includes(":") ? key.split(":", 2) : ["", key];
    comments.set(key, { key, src, turn, lineStart: c.start_line, lineEnd: c.end_line, quote: c.quote, text: c.text });
  }
  const headings = stops.filter((b) => b.kind === "heading");
  return { ...data, blocks, stops, headings, replies, comments };
}

// The stop a comment hangs under: the last one inside its target range,
// else the last one starting before it.
export function anchorOf(page, src) {
  const [start, end] = src.split("-").map(Number);
  let inside = -1;
  let before = 0;
  page.stops.forEach((b, i) => {
    if (b.start >= start && b.end <= end) inside = i;
    if (b.start <= start) before = i;
  });
  return inside >= 0 ? inside : before;
}

// What the pane lists, in order: each stop, then the comments under it.
export function rows(page, comments) {
  const under = new Map();
  for (const c of comments.values()) {
    const i = anchorOf(page, c.src);
    if (!under.has(i)) under.set(i, []);
    under.get(i).push(c);
  }
  const out = [];
  page.stops.forEach((b, i) => {
    out.push({ kind: "block", block: b, stop: i });
    for (const c of under.get(i) ?? []) out.push({ kind: "comment", comment: c, stop: i });
  });
  return out;
}

(() => {
  if (window.__limpidReady) return;
  window.__limpidReady = true;
  function escapeHtml(text) {
    return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
  }
  function safeLink(url) {
    const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(url)?.[1];
    return !scheme || ['http', 'https', 'mailto', 'file'].includes(scheme.toLowerCase());
  }
  // Comments and answers show a small Markdown subset: code, links, bold,
  // italic, strikethrough and lists. Images and other block syntax stay literal.
  function renderInlineMarkdown(text) {
    const code = [];
    let html = escapeHtml(text).replace(/`([^`\n]+)`/g, (_, body) => {
      code.push(body);
      return `\uE000${code.length - 1}\uE001`;
    });
    html = html.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (match, label, url) =>
      safeLink(url) ? `<a href="${url}">${label}</a>` : match);
    html = html.replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>');
    html = html.replace(/\*([^*\n]+)\*/g, '<em>$1</em>');
    html = html.replace(/(^|[^A-Za-z0-9_])_([^_\n]+)_(?=[^A-Za-z0-9_]|$)/g, '$1<em>$2</em>');
    html = html.replace(/~~([^~\n]+)~~/g, '<del>$1</del>');
    return html.replace(/\uE000(\d+)\uE001/g, (_, index) => `<code>${code[index]}</code>`);
  }
  const UL = /^\s*[-*+]\s+(.*)$/;
  const OL = /^\s*\d+[.)]\s+(.*)$/;
  function renderCommentMarkdown(text) {
    const lines = text.split('\n');
    let html = '';
    for (let i = 0; i < lines.length;) {
      if (!lines[i].trim()) { i += 1; continue; }
      const ordered = OL.test(lines[i]);
      if (ordered || UL.test(lines[i])) {
        const pattern = ordered ? OL : UL;
        const items = [];
        while (i < lines.length && pattern.test(lines[i])) {
          items.push(renderInlineMarkdown(lines[i].replace(pattern, '$1')));
          i += 1;
        }
        html += `<${ordered ? 'ol' : 'ul'}>${items.map(item => `<li>${item}</li>`).join('')}</${ordered ? 'ol' : 'ul'}>`;
        continue;
      }
      const paragraph = [];
      while (i < lines.length && lines[i].trim() && !UL.test(lines[i]) && !OL.test(lines[i])) {
        paragraph.push(renderInlineMarkdown(lines[i]));
        i += 1;
      }
      html += `<p>${paragraph.join('<br>')}</p>`;
    }
    return html;
  }
  function setBody(container, text) {
    container.dataset.limpidText = text;
    container.innerHTML = renderCommentMarkdown(text);
  }
  const assets = window.limpidAssets || {};
  const editorUrl = document.currentScript?.dataset.editor || assets.editor;
  const mermaidUrl = document.currentScript?.dataset.mermaid || assets.mermaid;
  const diagrams = [...document.querySelectorAll('pre.mermaid')];
  if (mermaidUrl && diagrams.length) requestAnimationFrame(() => setTimeout(() => {
    const script = document.createElement('script');
    script.src = new URL(mermaidUrl, location.href).href;
    script.onload = async () => {
      for (const [index, pre] of diagrams.entries()) {
        const source = pre.textContent;
        try {
          const svg = await window.limpidRenderMermaid(`limpid-mermaid-${index}`, source);
          const rendered = document.createElement('div');
          rendered.className = 'mermaid-rendered';
          rendered.innerHTML = svg;
          pre.replaceWith(rendered);
          window.webkit?.messageHandlers?.['mermaid-svg']?.postMessage({hash: pre.dataset.hash, source, svg});
        } catch { /* Keep the readable source if a diagram is invalid. */ }
      }
    };
    document.head.append(script);
  }, 0));
  let editorPromise;
  function loadEditor() {
    if (!editorUrl) return Promise.resolve(false);
    if (!editorPromise) editorPromise = new Promise(resolve => {
      const script = document.createElement('script');
      script.src = new URL(editorUrl, location.href).href;
      script.onload = () => resolve(!!window.limpidCreateEditor);
      script.onerror = () => resolve(false);
      document.head.append(script);
    });
    return editorPromise;
  }
  const params = new URLSearchParams(location.search);
  const theme = params.get('theme');
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme;
  const sourceBacked = params.has('source-backed') && !!document.getElementById('limpid-sources');
  const guideMode = !sourceBacked;
  const KEY_ATTR = guideMode ? 'data-limpid-src' : 'data-src';
  const KEY_SELECTOR = `[${KEY_ATTR}]`;
  // Navigation may live inside the article on injected guide pages. It is
  // page chrome, never a document block or a section heading.
  const NAVIGATION_SELECTOR = 'nav,[role="navigation"],.toc,.toc-compact,.rail';
  const keyOf = element => element?.getAttribute(KEY_ATTR) || '';
  document.body.classList.toggle('limpid-guide', guideMode);
  const scrollSpace = document.createElement('div');
  scrollSpace.className = 'limpid-scroll-space';
  scrollSpace.setAttribute('aria-hidden', 'true');
  document.body.append(scrollSpace);
  // Markdown keyed by turn id, so a yank can slice the original source by
  // each block's data-src range.
  const sources = JSON.parse(document.getElementById('limpid-sources')?.textContent || '{}');
  const links = [...document.querySelectorAll('.toc a')];
  const byId = new Map();
  for (const link of links) {
    const id = link.getAttribute('href').slice(1);
    if (!byId.has(id)) byId.set(id, []);
    byId.get(id).push(link);
  }
  const fields = [...document.querySelectorAll('.question-field')];
  const currentReplies = new Map();
  const currentComments = new Map();
  const dirtyReplies = new Set();
  const dirtyComments = new Set();
  const deletedComments = new Set();
  window.limpidCaptureAnchor = () => {
    const blocks = [...document.querySelectorAll(`article ${KEY_SELECTOR}`)];
    const block = blocks.filter(item => item.getBoundingClientRect().top <= 25).at(-1) || blocks[0];
    return block ? {src: keyOf(block), turn: block.closest('.turn')?.id || '', offset: block.getBoundingClientRect().top} : null;
  };
  window.limpidRestoreAnchor = anchor => {
    if (!anchor) return;
    const block = [...document.querySelectorAll(`article ${KEY_SELECTOR}`)]
      .find(item => keyOf(item) === anchor.src && (item.closest('.turn')?.id || '') === anchor.turn);
    if (block) window.scrollTo({top: block.getBoundingClientRect().top + scrollY - anchor.offset});
    initFocus(true);
  };
  window.limpidRestoreReplies = replies => {
    for (const [id, text] of Object.entries(replies)) {
      const field = document.getElementById(id);
      if (!field?.classList.contains('question-field')) continue;
      const reply = field.querySelector('.question-reply');
      setBody(reply, text);
      currentReplies.set(id, text);
      for (const option of field.querySelectorAll('.question-option')) {
        option.classList.toggle('selected', option.textContent.trim() === text.trim());
      }
    }
  };
  for (const field of fields) {
    const reply = field.querySelector('.question-reply');
    const answer = reply?.dataset.limpidText || reply?.textContent?.trim();
    if (!answer) continue;
    setBody(reply, answer);
    currentReplies.set(field.dataset.field, answer);
    for (const option of field.querySelectorAll('.question-option')) {
      option.classList.toggle('selected', option.textContent.trim() === answer);
    }
  }
  window.limpidRestoreComments = comments => {
    for (const [key, comment] of Object.entries(comments)) {
      const [turn, range] = key.includes(':') ? key.split(':', 2) : ['', key];
      const target = [...document.querySelectorAll(`article ${KEY_SELECTOR}`)]
        .findLast(block => keyOf(block) === range && (block.closest('.turn')?.id || '') === turn);
      if (!target) continue;
      const note = document.createElement('aside');
      note.className = 'limpid-annotation limpid-comment';
      const text = document.createElement('div');
      text.className = 'limpid-body';
      setBody(text, comment.text);
      note.append(text);
      note.dataset.commentKey = key;
      placeCommentAt(note, target);
      currentComments.set(key, {key, src: range, turn, lineStart: comment.start_line || 0, lineEnd: comment.end_line || 0, quote: comment.quote || '', text: comment.text});
    }
    initFocus(true);
  };
  const headings = [...document.querySelectorAll('article h1[id],article h2[id],article h3[id],article h4[id],article h5[id],article h6[id]')]
    .filter(element => !element.closest(NAVIGATION_SELECTOR));
  let inputMode = 'keyboard';
  function applyActive(index) {
    while (index > 0 && !byId.has(headings[index].id)) index -= 1;
    const active = byId.get(headings[index].id) || [];
    links.forEach(link => link.classList.toggle('active', active.includes(link)));
  }
  // The section a block belongs to is the last heading at or above it.
  function blockSection(element) {
    const top = element.getBoundingClientRect().top;
    const index = headings.findLastIndex(head => head.getBoundingClientRect().top <= top + 1);
    applyActive(index < 0 ? 0 : index);
  }
  function setInputMode(mode) {
    if (inputMode === mode) return;
    inputMode = mode;
    document.body.classList.toggle('limpid-mouse', mode === 'mouse');
    updateScrollSpy();
  }
  // Highlight the section at the current scroll position. The page top and
  // bottom always select the first and last section. Keyboard focus is the
  // source of truth; the mouse keeps the scroll position.
  function updateScrollSpy() {
    if (!links.length || !headings.length) return;
    if (inputMode === 'keyboard' && focused) {
      blockSection(focused);
      return;
    }
    const atTop = window.scrollY <= 1;
    const atBottom = window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 1;
    const threshold = 90;
    const head = atTop ? headings[0]
      : atBottom ? headings.at(-1)
      : headings.filter(item => item.getBoundingClientRect().top <= threshold).at(-1) || headings[0];
    applyActive(headings.indexOf(head));
  }
  let spyQueued = false;
  const queueScrollSpy = () => {
    if (spyQueued) return;
    spyQueued = true;
    requestAnimationFrame(() => { spyQueued = false; updateScrollSpy(); if (visual) updateVisual(); });
  };
  window.addEventListener('scroll', queueScrollSpy, {passive: true});
  for (const type of ['mousemove', 'mousedown', 'wheel', 'touchstart']) {
    window.addEventListener(type, () => setInputMode('mouse'), {passive: true});
  }
  window.addEventListener('resize', () => { queueScrollSpy(); if (focused) applyFocusBand(focused); updateVisual(); });
  const STOP_SELECTOR = 'article h1,article h2,article h3,article h4,article h5,article h6,article p,article blockquote,article figure.code,article figure.diagram,article div.table-wrap,article li,article .limpid-annotation';
  const SPECIAL_SELECTOR = 'figure.code,figure.diagram,.table-wrap';
  const BLEED_INSET = 10;
  let focused = null;
  let visual = false;
  let visualAnchor = null;
  let visualCount = '';
  let selectionEl = null;
  let pendingY = false;
  let yankCount = '';
  let yankObject = '';
  // Only the outermost stop counts, except that every list item is its own
  // stop. Question options are part of their field, not stops.
  function focusStops() {
    return [...document.querySelectorAll(STOP_SELECTOR)].filter(element => {
      if (element.closest(NAVIGATION_SELECTOR) || !element.getClientRects().length) return false;
      // WebKit can retain client rects for the contents of closed details.
      if (element.closest('[hidden],details:not([open])')) return false;
      if (element.matches('.question-option')) return false;
      if (element.matches('.limpid-annotation')) return element.matches('.limpid-comment');
      // The callout is one focusable entity; its inner paragraph is not.
      if (element.closest('.limpid-annotation')) return false;
      if (!guideMode && element.matches('.meta')) return false;
      if (element.matches('li')) return true;
      return !element.parentElement?.closest('li,blockquote');
    });
  }
  // Pages limpid did not render have no embedded sources; key each block by
  // its text so comments can attach and yank can read the DOM.
  function blockHash(element) {
    const text = element.textContent.trim();
    let hash = 2166136261;
    for (let i = 0; i < text.length; i += 1) {
      hash ^= text.charCodeAt(i);
      hash = Math.imul(hash, 16777619);
    }
    return `g${(hash >>> 0).toString(16)}`;
  }
  function ensureGuideKeys() {
    if (!guideMode) return;
    const seen = new Set();
    for (const element of focusStops()) {
      if (element.classList.contains('limpid-annotation')) continue;
      const existing = keyOf(element);
      if (existing) { seen.add(existing); continue; }
      let key = blockHash(element);
      let nth = 2;
      while (seen.has(key)) key = `${blockHash(element)}-${nth++}`;
      seen.add(key);
      element.setAttribute(KEY_ATTR, key);
    }
  }
  function setFocus(element, reveal = false) {
    if (!element) return;
    if (focused !== element) {
      focused?.classList.remove('limpid-focused');
      element.classList.add('limpid-focused');
      focused = element;
      applyFocusBand(element);
      if (visual) updateVisual();
      updateScrollSpy();
    }
    if (reveal) revealStop(element);
  }
  function applyFocusBand(element) {
    const article = element.closest('article');
    if (!article) return;
    const rect = element.getBoundingClientRect();
    const column = article.getBoundingClientRect();
    element.style.setProperty('--band-left', `${column.left - rect.left + BLEED_INSET}px`);
    element.style.setProperty('--band-right', `${rect.right - column.right + BLEED_INSET}px`);
  }
  function revealStop(element) {
    const rect = element.getBoundingClientRect();
    const margin = 12;
    if (rect.top < margin) window.scrollBy({top: rect.top - margin, behavior: 'instant'});
    else if (rect.bottom > innerHeight - margin) window.scrollBy({top: rect.bottom - (innerHeight - margin), behavior: 'instant'});
  }
  function isSpecial(element) {
    return element.matches(SPECIAL_SELECTOR);
  }
  function isHeading(element) {
    return element.matches('h1,h2,h3,h4,h5,h6');
  }
  function stopRange(element) {
    const value = keyOf(element);
    if (!value) return null;
    const [start, end] = value.split('-').map(Number);
    return Number.isFinite(start) && Number.isFinite(end) ? [start, end] : null;
  }
  function visualRange() {
    if (!visual || !visualAnchor) return [];
    const stops = focusStops();
    let first = stops.indexOf(visualAnchor);
    let last = stops.indexOf(focused);
    if (first < 0 || last < 0) return [];
    if (first > last) [first, last] = [last, first];
    return stops.slice(first, last + 1);
  }
  function clearVisual() {
    selectionEl?.remove();
    selectionEl = null;
    for (const element of document.querySelectorAll('.limpid-selected-special')) {
      element.classList.remove('limpid-selected-special');
    }
  }
  // One continuous band behind the selection. Opaque blocks paint above it and
  // take an outline instead.
  function updateVisual() {
    if (!visual) { clearVisual(); return; }
    const blocks = visualRange();
    if (!blocks.length) { clearVisual(); return; }
    if (blocks.length === 1 && isHeading(blocks[0])) { clearVisual(); return; }
    const article = blocks[0].closest('article');
    const column = (article || document.body).getBoundingClientRect();
    const first = blocks[0].getBoundingClientRect();
    const last = blocks[blocks.length - 1].getBoundingClientRect();
    if (!selectionEl) {
      selectionEl = document.createElement('div');
      selectionEl.className = 'limpid-selection';
      (guideMode ? document.body : article).append(selectionEl);
    }
    if (guideMode) {
      selectionEl.style.left = `${column.left + BLEED_INSET}px`;
      selectionEl.style.width = `${column.width - BLEED_INSET * 2}px`;
      selectionEl.style.top = `${first.top}px`;
    } else {
      selectionEl.style.left = `${BLEED_INSET}px`;
      selectionEl.style.width = `${article.clientWidth - BLEED_INSET * 2}px`;
      selectionEl.style.top = `${first.top - column.top}px`;
    }
    selectionEl.style.height = `${last.bottom - first.top}px`;
    const special = new Set(blocks.filter(isSpecial));
    for (const element of document.querySelectorAll('.limpid-selected-special')) {
      if (!special.has(element)) element.classList.remove('limpid-selected-special');
    }
    for (const element of special) element.classList.add('limpid-selected-special');
  }
  function startVisual() {
    if (!focused) return;
    visual = true;
    visualAnchor = focused;
    visualCount = '';
    document.body.classList.add('limpid-visual');
    updateVisual();
  }
  function stopVisual() {
    visual = false;
    visualAnchor = null;
    visualCount = '';
    document.body.classList.remove('limpid-visual');
    clearVisual();
  }
  function flashStatus(message) {
    window.limpidShowError?.(message);
    clearTimeout(flashStatus.timer);
    flashStatus.timer = setTimeout(() => {
      const box = document.querySelector('.limpid-error');
      if (box) box.textContent = '';
    }, 1600);
  }
  function copyMarkdown(markdown, label) {
    if (!markdown.trim()) return;
    copyText(markdown).then(ok => flashStatus(ok ? `Yanked ${label}` : 'Yank failed'));
  }
  // Markdown from the DOM, for pages with no embedded source.
  function inlineMarkdown(node) {
    let out = '';
    for (const child of node.childNodes) {
      if (child.nodeType === 3) { out += child.textContent; continue; }
      if (child.nodeType !== 1) continue;
      if (child.classList?.contains('anchor') || child.classList?.contains('limpid-copy') || child.classList?.contains('limpid-annotation')) continue;
      const tag = child.tagName.toLowerCase();
      if (tag === 'strong' || tag === 'b') out += `**${inlineMarkdown(child)}**`;
      else if (tag === 'em' || tag === 'i') out += `*${inlineMarkdown(child)}*`;
      else if (tag === 'code') out += `\`${child.textContent}\``;
      else if (tag === 'a') out += `[${inlineMarkdown(child)}](${child.getAttribute('href') || ''})`;
      else if (tag === 'br') out += '\n';
      else out += inlineMarkdown(child);
    }
    return out;
  }
  function listMarkdown(list, depth) {
    const lines = [];
    let index = 1;
    for (const item of list.children) {
      if (item.tagName.toLowerCase() !== 'li') continue;
      const marker = list.tagName.toLowerCase() === 'ol' ? `${index}. ` : '- ';
      let content = '';
      let nested = '';
      for (const child of item.childNodes) {
        if (child.nodeType !== 1) { content += inlineMarkdown(child); continue; }
        const tag = child.tagName.toLowerCase();
        if (tag === 'ul' || tag === 'ol') nested += `\n${listMarkdown(child, depth + 1)}`;
        else if (tag === 'aside' && child.classList.contains('limpid-annotation')) continue;
        else content += inlineMarkdown(child);
      }
      lines.push(`${'  '.repeat(depth)}${marker}${content.trim()}${nested}`);
      index += 1;
    }
    return lines.join('\n');
  }
  function tableMarkdown(table) {
    const rows = [...table.querySelectorAll('tr')].map(row =>
      [...row.children].map(cell => inlineMarkdown(cell).replace(/\s*\n\s*/g, ' ').trim()));
    if (!rows.length) return '';
    const lines = [`| ${rows[0].join(' | ')} |`, `| ${rows[0].map(() => '---').join(' | ')} |`];
    for (const row of rows.slice(1)) lines.push(`| ${row.join(' | ')} |`);
    return lines.join('\n');
  }
  function codeContent(element) {
    const code = element.querySelector('pre code') || element.querySelector('pre');
    return (code?.textContent || '').replace(/\n$/, '');
  }
  function elementMarkdown(element) {
    if (element.matches('figure.code')) {
      const code = element.querySelector('pre code') || element.querySelector('pre');
      const match = (code?.className || '').match(/language-([\w-]+)/);
      return `\`\`\`${match ? match[1] : ''}\n${codeContent(element)}\n\`\`\``;
    }
    if (element.matches('div.table-wrap')) {
      const table = element.querySelector('table');
      return table ? tableMarkdown(table) : element.textContent.trim();
    }
    if (element.matches('ul,ol')) return listMarkdown(element, 0);
    if (element.matches('blockquote')) {
      return inlineMarkdown(element).trim().split('\n').map(line => `> ${line}`).join('\n');
    }
    if (isHeading(element)) return `${'#'.repeat(Number(element.tagName[1]))} ${inlineMarkdown(element).trim()}`;
    if (element.matches('li')) return `- ${inlineMarkdown(element).trim()}`;
    return inlineMarkdown(element).trim();
  }
  function yankBlocks(blocks) {
    if (!blocks.length) return;
    if (blocks.length === 1 && blocks[0].matches('figure.code')) {
      const code = codeContent(blocks[0]);
      if (!code.trim()) return;
      copyMarkdown(`${code}\n`, 'code');
      return;
    }
    if (guideMode) {
      const parts = blocks.map(elementMarkdown).filter(part => part.trim());
      copyMarkdown(`${parts.join('\n\n').trim()}\n`, `${blocks.length} block${blocks.length === 1 ? '' : 's'}`);
      return;
    }
    const groups = new Map();
    for (const element of blocks) {
      const range = stopRange(element);
      if (!range) continue;
      const turn = element.closest('.turn')?.id || '';
      const group = groups.get(turn);
      if (group) {
        group[0] = Math.min(group[0], range[0]);
        group[1] = Math.max(group[1], range[1]);
      } else {
        groups.set(turn, [range[0], range[1]]);
      }
    }
    if (!groups.size) return;
    const parts = [];
    for (const [turn, [start, end]] of groups) {
      const source = sources[turn] ?? sources[''] ?? '';
      parts.push(source.slice(start, end));
    }
    copyMarkdown(`${parts.join('\n\n').trim()}\n`, `${blocks.length} block${blocks.length === 1 ? '' : 's'}`);
  }
  function yankMotion(count, direction) {
    const stops = focusStops();
    const index = stops.indexOf(focused);
    if (index < 0) return;
    const target = Math.min(stops.length - 1, Math.max(0, index + direction * count));
    yankBlocks(stops.slice(Math.min(index, target), Math.max(index, target) + 1));
  }
  function yankSection(inner) {
    const focusTop = focused?.getBoundingClientRect().top ?? 0;
    let index = headings.findLastIndex(head => head.getBoundingClientRect().top <= focusTop);
    if (index < 0) index = 0;
    const head = headings[index];
    if (!head) return;
    const level = Number(head.tagName[1]);
    let boundary = null;
    for (let next = index + 1; next < headings.length; next += 1) {
      if (Number(headings[next].tagName[1]) <= level) { boundary = headings[next]; break; }
    }
    if (guideMode) {
      const headTop = head.getBoundingClientRect().top;
      const boundaryTop = boundary ? boundary.getBoundingClientRect().top : Infinity;
      const parts = focusStops()
        .filter(element => {
          if (element.classList.contains('limpid-annotation')) return false;
          if (element === head) return !inner;
          const top = element.getBoundingClientRect().top;
          return top >= headTop && top < boundaryTop;
        })
        .map(elementMarkdown)
        .filter(part => part.trim());
      copyMarkdown(`${parts.join('\n\n').trim()}\n`, 'section');
      return;
    }
    const turn = head.closest('.turn')?.id || '';
    const source = sources[turn] ?? sources[''] ?? '';
    const range = stopRange(head);
    if (!range) return;
    const start = inner ? range[1] : range[0];
    const end = boundary ? (stopRange(boundary)?.[0] ?? source.length) : source.length;
    copyMarkdown(`${source.slice(start, end).trim()}\n`, 'section');
  }
  function yankWholePage() {
    if (guideMode) {
      const parts = focusStops()
        .filter(element => !element.classList.contains('limpid-annotation'))
        .map(elementMarkdown)
        .filter(part => part.trim());
      copyMarkdown(`${parts.join('\n\n').trim()}\n`, 'page');
      return;
    }
    let markdown;
    if (sources[''] !== undefined) {
      markdown = sources[''];
    } else {
      markdown = Object.keys(sources)
        .filter(key => /^turn-\d+$/.test(key))
        .sort((a, b) => Number(a.slice(5)) - Number(b.slice(5)))
        .map(key => sources[key])
        .join('\n\n');
    }
    copyMarkdown(`${markdown.trim()}\n`, 'page');
  }
  function startYank() {
    clearTimeout(startYank.timer);
    pendingY = true;
    yankCount = '';
    yankObject = '';
    startYank.timer = setTimeout(clearYank, 2000);
  }
  function clearYank() {
    clearTimeout(startYank.timer);
    pendingY = false;
    yankCount = '';
    yankObject = '';
  }
  function handleYankKey(event) {
    event.preventDefault();
    const key = event.key;
    if (/^[0-9]$/.test(key) && (yankCount || key !== '0')) {
      yankCount += key;
      return;
    }
    const count = yankCount ? Number(yankCount) : 1;
    if (yankObject) {
      const inner = yankObject === 'i';
      clearYank();
      if (key === 's') yankSection(inner);
      return;
    }
    if (key === 'i' || key === 'a') { yankObject = key; return; }
    clearYank();
    if (key === 'y') { yankBlocks(focused ? [focused] : []); return; }
    if (key === 'j' || key === 'ArrowDown') { yankMotion(count, 1); return; }
    if (key === 'k' || key === 'ArrowUp') { yankMotion(count, -1); return; }
    if (key === 'G') {
      const stops = focusStops();
      const index = stops.indexOf(focused);
      if (index >= 0) yankBlocks(stops.slice(index));
    }
  }
  function handleVisualKey(event) {
    const key = event.key;
    if (/^[0-9]$/.test(key) && (visualCount || key !== '0')) {
      visualCount += key;
      return true;
    }
    const count = visualCount ? Number(visualCount) : 1;
    if (key === 'j' || key === 'ArrowDown' || key === 'k' || key === 'ArrowUp') {
      visualCount = '';
      moveFocus((key === 'j' || key === 'ArrowDown' ? 1 : -1) * count);
      return true;
    }
    visualCount = '';
    return false;
  }
  function moveFocus(delta) {
    const stops = focusStops();
    if (!stops.length) return;
    const index = stops.indexOf(focused);
    const next = index < 0
      ? (delta > 0 ? 0 : stops.length - 1)
      : Math.min(stops.length - 1, Math.max(0, index + delta));
    setFocus(stops[next], true);
  }
  function alignFocus(where) {
    if (!focused) return;
    const rect = focused.getBoundingClientRect();
    const top = where === 't' ? rect.top - 8
      : where === 'b' ? rect.bottom - innerHeight + 8
      : rect.top - (innerHeight - rect.height) / 2;
    window.scrollBy({top, behavior: 'instant'});
  }
  // PageDown/PageUp and Ctrl-d/Ctrl-u move half a page, then put the cursor on
  // the element at the new viewport center and center it. A tall element, one
  // we already sit in, or a center that is too far away just scrolls half a
  // page without re-centering.
  function halfPageMove(direction, steps = 1) {
    const vh = innerHeight;
    const delta = direction * steps * vh / 2;
    const maxScroll = Math.max(0, document.documentElement.scrollHeight - vh);
    const stops = focusStops();
    if (!stops.length) {
      window.scrollBy({top: delta, behavior: 'instant'});
      return;
    }
    const start = window.scrollY;
    const probe = Math.min(maxScroll, Math.max(0, start + delta));
    const probeCenter = probe + vh / 2;
    const boxes = stops.map(element => {
      const rect = element.getBoundingClientRect();
      return {element, top: rect.top + start, bottom: rect.bottom + start};
    });
    const containing = boxes.filter(box => box.top <= probeCenter && box.bottom >= probeCenter);
    const target = containing.length
      ? containing.reduce((best, box) => (box.bottom - box.top < best.bottom - best.top ? box : best))
      : boxes.reduce((best, box) => (
        Math.abs((box.top + box.bottom) / 2 - probeCenter) < Math.abs((best.top + best.bottom) / 2 - probeCenter) ? box : best
      ));
    const height = target.bottom - target.top;
    const centered = Math.min(maxScroll, Math.max(0, (target.top + target.bottom) / 2 - vh / 2));
    const jump = centered - start;
    if (target.element === focused || height > vh || Math.abs(jump) > vh) {
      window.scrollBy({top: delta, behavior: 'instant'});
      if (target.element !== focused) setFocus(target.element);
      return;
    }
    setFocus(target.element);
    window.scrollTo({top: centered, behavior: 'instant'});
  }
  // { / } and Ctrl-Up / Ctrl-Down step one section at a time. Focus lands on
  // the section's first stop, and the scroll puts the section title at the top
  // of the viewport.
  function sectionJump(direction, steps = 1) {
    const stops = focusStops();
    const scrollTop = window.scrollY;
    const heads = headings.map(head => ({
      head,
      top: Math.round(head.getBoundingClientRect().top + scrollTop),
    }));
    if (!heads.length) return;
    const focusTop = focused ? focused.getBoundingClientRect().top + scrollTop : scrollTop + 25;
    const current = heads.findLastIndex(item => item.top <= focusTop + 1);
    const nextIndex = current + direction * steps;
    if (nextIndex < 0) {
      window.scrollTo({top: 0, behavior: 'instant'});
      if (stops.length) setFocus(stops[0]);
      return;
    }
    if (nextIndex >= heads.length) {
      window.scrollTo({top: document.documentElement.scrollHeight, behavior: 'instant'});
      if (stops.length) setFocus(stops.at(-1));
      return;
    }
    const target = heads[nextIndex];
    const bound = nextIndex + 1 < heads.length ? heads[nextIndex + 1].top : Infinity;
    const stop = stops.find(element => {
      const top = element.getBoundingClientRect().top + scrollTop;
      return top >= target.top - 1 && top < bound;
    });
    const margin = parseFloat(getComputedStyle(target.head).scrollMarginTop) || 0;
    window.scrollTo({top: Math.max(0, target.top - margin), behavior: 'instant'});
    if (stop) setFocus(stop);
  }
  function initFocus(force = false) {
    if (!force && focused?.isConnected) return;
    const stops = focusStops();
    if (!stops.length) return;
    setFocus(stops.find(element => element.getBoundingClientRect().bottom > 0) || stops[0]);
  }
  let search = '';
  let searchBox;
  let commandBar;
  let commandBox;
  let keymapDialog;
  let zoom = 1;
  let pendingG = false;
  let editing = false;
  // A comment sits directly under its block. Inside a list it goes into the
  // item, so it never renders as a new list element.
  function placeCommentAt(node, block) {
    if (!block) return;
    if (block.matches('li')) block.append(node);
    else block.after(node);
    bleed(node, block);
  }
  function precedingStop(note) {
    for (let node = note.previousElementSibling; node; node = node.previousElementSibling) {
      if (node.matches('.limpid-annotation')) continue;
      if (node.matches(KEY_SELECTOR)) return node;
      const inner = node.querySelectorAll(KEY_SELECTOR);
      if (inner.length) return inner[inner.length - 1];
    }
    return null;
  }
  // Stretch a node to the article's reading edges, whatever its list indent.
  function bleed(node, block) {
    const article = node.closest('article');
    if (!article) return;
    const rect = (block || node).getBoundingClientRect();
    const column = article.getBoundingClientRect();
    node.style.marginLeft = `${column.left - rect.left + BLEED_INSET}px`;
    node.style.marginRight = `${rect.right - column.right + BLEED_INSET}px`;
  }
  function post(name, payload) {
    window.webkit?.messageHandlers?.[name]?.postMessage(payload ?? {});
  }
  function rememberReply(field, text) {
    currentReplies.set(field, text);
    dirtyReplies.add(field);
  }
  function rememberComment(record) {
    const key = record.key || (record.turn ? `${record.turn}:${record.src}` : record.src);
    record.key = key;
    deletedComments.delete(key);
    currentComments.set(key, record);
    dirtyComments.add(key);
    return key;
  }
  function currentPayload() {
    return {replies: Object.fromEntries(currentReplies), comments: [...currentComments.values()]};
  }
  function dirtyPayload() {
    return {
      replies: Object.fromEntries([...dirtyReplies].map(field => [field, currentReplies.get(field)])),
      comments: [...dirtyComments].map(key => currentComments.get(key)),
      deletions: [...deletedComments],
    };
  }
  function openCommand() {
    if (!commandBar) {
      commandBar = document.createElement('div');
      commandBar.className = 'limpid-command-bar';
      const sigil = document.createElement('span');
      sigil.className = 'limpid-command-sigil';
      sigil.textContent = ':';
      commandBox = document.createElement('input');
      commandBox.className = 'limpid-command';
      commandBox.type = 'text';
      commandBox.setAttribute('aria-label', 'Command');
      commandBox.placeholder = 'q    w    wq    export    q!    qa';
      commandBox.addEventListener('keydown', event => {
        if (event.key === 'Escape') {
          closeCommand();
          event.preventDefault();
        } else if (event.key === 'Enter') {
          const command = commandBox.value.trim();
          closeCommand();
          runCommand(command);
          event.preventDefault();
        }
      });
      commandBar.append(sigil, commandBox);
      document.body.append(commandBar);
    }
    commandBar.hidden = false;
    commandBox.value = '';
    commandBox.focus();
  }
  function closeCommand() {
    if (!commandBar) return;
    commandBar.hidden = true;
    commandBox.blur();
  }
  function runCommand(command) {
    const name = command.replace(/^:+/, '');
    if (name === 'q') {
      if (dirtyReplies.size || dirtyComments.size || deletedComments.size) {
        window.limpidShowError?.('unsaved changes — :wq to save and send, :q! to discard');
      } else {
        post('close', {});
      }
    } else if (name === 'w') {
      post('save', dirtyPayload());
    } else if (name === 'export') {
      post('export', dirtyPayload());
    } else if (name === 'wq') {
      post('deliver', dirtyPayload());
    } else if (name === 'q!') {
      post('close', {});
    } else if (name === 'qa') {
      post('close-all', {});
    } else if (name) {
      window.limpidShowError?.(`Not a command: :${name}`);
    }
  }
  const KEYMAP = [
    ['j / k, ↓ / ↑', 'Next / previous block (e.g. 3j)'],
    ['v', 'Visual selection'],
    ['y', 'Yank: yy block, yis section, y j / k blocks'],
    ['Y', 'Yank the whole page'],
    ['PageDown / PageUp, Ctrl-d / Ctrl-u', 'Move half a page and center the block'],
    ['{ / }, Ctrl-Up / Ctrl-Down', 'Previous / next section (e.g. 2})'],
    ['gg / G', 'First / last block'],
    ['zt / zz / zb', 'Block to top / center / bottom'],
    ['Q', 'First unanswered question'],
    ['1–9', 'Pick a question option'],
    ['Enter / i', 'Edit the focused reply'],
    ['i / I / A', 'Comment insert at the start / start / end'],
    ['c / o', 'Comment, or edit the focused comment'],
    ['O', 'Comment above the focused block'],
    ['x', 'Delete the focused comment'],
    ['S', 'Review the composed reply'],
    ['/', 'Search'],
    ['n / N', 'Next / previous match'],
    ['t / F1', 'Toggle the rail'],
    ['q  :w  :wq  :export  :q!  :qa', 'Quit / save / save and send / export / discard / close all'],
    ['r', 'Reload'],
    ['+ / - / 0', 'Zoom in / out / reset'],
    ['[ / ]', 'History back / forward'],
    ['?', 'Toggle this keymap'],
  ];
  function toggleKeymap() {
    if (!keymapDialog) {
      keymapDialog = document.createElement('dialog');
      keymapDialog.className = 'limpid-keymap';
      const heading = document.createElement('h2');
      heading.textContent = 'Keys';
      const list = document.createElement('dl');
      for (const [keys, action] of KEYMAP) {
        const dt = document.createElement('dt');
        dt.textContent = keys;
        const dd = document.createElement('dd');
        dd.textContent = action;
        list.append(dt, dd);
      }
      const hint = document.createElement('p');
      hint.textContent = '? or Esc to close';
      keymapDialog.append(heading, list, hint);
      document.body.append(keymapDialog);
    }
    if (keymapDialog.open) keymapDialog.close();
    else keymapDialog.showModal();
  }
  window.limpidSaved = () => {
    dirtyReplies.clear();
    dirtyComments.clear();
    deletedComments.clear();
  };
  for (const figure of document.querySelectorAll('figure.code,figure.diagram')) {
    const pre = figure.querySelector('pre');
    if (!pre) continue;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'limpid-copy';
    button.textContent = 'Copy';
    button.title = 'Copy code';
    button.addEventListener('click', () => {
      copyText(pre.textContent ?? '').then(ok => {
        button.textContent = ok ? 'Copied' : 'Copy failed';
        button.classList.toggle('copied', ok);
        setTimeout(() => { button.textContent = 'Copy'; button.classList.remove('copied'); }, 1400);
      });
    });
    figure.append(button);
  }
  async function copyText(text) {
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
        return true;
      }
    } catch { /* Fall through to the selection copy. */ }
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('aria-hidden', 'true');
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.append(area);
    area.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch { /* Leave ok false. */ }
    area.remove();
    return ok;
  }
  // File pages render comments inline; move each under its block and give it a
  // key for edit and delete.
  for (const body of document.querySelectorAll('article .limpid-reply .limpid-body')) {
    setBody(body, body.dataset.limpidText || body.textContent || '');
  }
  for (const note of [...document.querySelectorAll('article .limpid-comment')]) {
    const block = precedingStop(note);
    const range = keyOf(note);
    const paragraph = note.querySelector('.limpid-body');
    const body = paragraph?.dataset.limpidText || paragraph?.textContent || '';
    if (range) {
      const key = `file:${range}`;
      note.dataset.commentKey = key;
      currentComments.set(key, {
        key,
        src: range,
        turn: '',
        lineStart: Number(note.dataset.lineStart || 0),
        lineEnd: Number(note.dataset.lineEnd || 0),
        quote: (block?.textContent || '').trim().slice(0, 200),
        text: body,
      });
    }
    if (paragraph) setBody(paragraph, body);
    placeCommentAt(note, block);
  }
  function commentRecord(target, quote) {
    return {
      src: keyOf(target),
      turn: target.closest('.turn')?.id || '',
      lineStart: guideMode ? 0 : Number(target.dataset.lineStart || 0),
      lineEnd: guideMode ? 0 : Number(target.dataset.lineEnd || 0),
      quote,
    };
  }
  function ensureCommentNote(target, existingKey) {
    let note = existingKey
      ? document.querySelector(`.limpid-annotation[data-comment-key="${CSS.escape(existingKey)}"]`)
      : null;
    if (note) return note;
    note = document.createElement('aside');
    note.className = 'limpid-annotation limpid-comment';
    const body = document.createElement('div');
    body.className = 'limpid-body';
    note.append(body);
    if (existingKey) note.dataset.commentKey = existingKey;
    placeCommentAt(note, target);
    return note;
  }
  function saveComment(target, existingKey, quote, text, note) {
    const existing = existingKey ? currentComments.get(existingKey) : null;
    const record = existing ? {...existing} : commentRecord(target, quote);
    record.text = text;
    record.key = existingKey || '';
    const key = rememberComment(record);
    if (!note) note = ensureCommentNote(target, existingKey);
    note.dataset.commentKey = key;
    setBody(note.querySelector('.limpid-body'), text);
    return note;
  }
  function deleteComment(note) {
    const key = note?.dataset.commentKey;
    if (!key) return;
    deletedComments.add(key);
    dirtyComments.delete(key);
    currentComments.delete(key);
    note.remove();
  }
  async function edit(target, kind, enter) {
    if (editing || !target || !await loadEditor()) return;
    // A comment on a question is an answer to that question.
    if (kind === 'comment' && target.matches?.('.question-field')) kind = 'reply';
    editing = true;
    let quote = '';
    let current = '';
    let commentKey = null;
    let note = null;
    let body = null;
    let reply = null;
    let freshNote = false;
    if (kind === 'reply') {
      if (!target.matches?.('.question-field')) { editing = false; return; }
      reply = target.querySelector('.question-reply');
      current = reply?.dataset.limpidText || reply?.textContent || '';
    } else if (target.classList.contains('limpid-annotation')) {
      commentKey = target.dataset.commentKey || null;
      note = target;
      const record = commentKey ? currentComments.get(commentKey) : null;
      body = note.querySelector('.limpid-body');
      current = record?.text || body?.dataset.limpidText || body?.textContent || '';
      quote = record?.quote || (precedingStop(note)?.textContent || '').trim().slice(0, 200);
    } else {
      quote = target.textContent.trim().slice(0, 200);
      note = ensureCommentNote(target, null);
      body = note.querySelector('.limpid-body');
      freshNote = true;
    }
    // Edit in place: the callout becomes the editor, then becomes the callout.
    const mount = document.createElement('div');
    mount.className = 'limpid-editor';
    if (kind === 'reply') {
      reply.hidden = true;
      target.append(mount);
    } else {
      body.hidden = true;
      note.classList.add('limpid-editing');
      note.append(mount);
    }
    const finish = next => {
      mount.remove();
      editing = false;
      if (kind === 'reply') {
        reply.hidden = false;
      } else {
        note.classList.remove('limpid-editing');
        body.hidden = false;
        if (freshNote && !next?.isConnected) note.remove();
      }
      const focus = next?.isConnected ? next : target;
      if (focus?.isConnected) setFocus(focus);
    };
    window.limpidCreateEditor(mount, current, text => {
      if (kind === 'reply') {
        setBody(reply, text);
        rememberReply(target.dataset.field, text);
        finish(target);
      } else {
        finish(saveComment(target, commentKey, quote, text, note));
      }
    }, finish, enter);
  }
  window.limpidShowReview = message => {
    let dialog = document.querySelector('.limpid-review');
    if (!dialog) {
      dialog = document.createElement('dialog');
      dialog.className = 'limpid-review';
      const textarea = document.createElement('textarea');
      textarea.setAttribute('aria-label', 'Review reply');
      textarea.spellcheck = false;
      const hint = document.createElement('p');
      hint.textContent = 'Ctrl-Enter to send · Esc to close';
      dialog.append(textarea, hint);
      textarea.addEventListener('keydown', event => {
        if (event.ctrlKey && event.key === 'Enter') {
          event.preventDefault();
          window.webkit?.messageHandlers?.send?.postMessage({text: textarea.value});
          dialog.close();
        }
      });
      document.body.append(dialog);
    }
    dialog.querySelector('textarea').value = message;
    dialog.showModal();
    dialog.querySelector('textarea').focus();
  };
  window.limpidShowError = message => {
    let error = document.querySelector('.limpid-error');
    if (!error) {
      error = document.createElement('div');
      error.className = 'limpid-error';
      error.setAttribute('role', 'status');
      document.body.append(error);
    }
    error.textContent = message;
  };
  function centerMatch() {
    const selection = window.getSelection();
    if (!selection?.rangeCount) return;
    const rect = selection.getRangeAt(0).getBoundingClientRect();
    if (!rect || (!rect.width && !rect.height)) return;
    const target = rect.top + window.scrollY - innerHeight / 2 + rect.height / 2;
    window.scrollTo({top: Math.max(0, target), behavior: 'instant'});
  }
  function find(backwards = false) {
    if (!search) return false;
    const smartcase = /[A-Z]/.test(search);
    const found = window.find(search, smartcase, backwards, true);
    if (found) centerMatch();
    return found;
  }
  function openSearch() {
    if (!searchBox) {
      searchBox = document.createElement('input');
      searchBox.className = 'limpid-search';
      searchBox.type = 'search';
      searchBox.setAttribute('aria-label', 'Search page');
      searchBox.placeholder = 'Search';
      searchBox.addEventListener('keydown', event => {
        if (event.key === 'Escape') {
          searchBox.hidden = true;
          searchBox.blur();
          event.preventDefault();
        } else if (event.key === 'Enter') {
          search = searchBox.value;
          find(event.shiftKey);
          searchBox.hidden = true;
          searchBox.blur();
          event.preventDefault();
        }
      });
      document.body.append(searchBox);
    }
    searchBox.hidden = false;
    searchBox.value = search;
    searchBox.focus();
    searchBox.select();
  }
  function editable() {
    const active = document.activeElement;
    return active && (active.matches('input,textarea,select') || active.isContentEditable);
  }
  let pendingZ = false;
  let count = '';
  function clearPending() {
    pendingG = false;
    pendingZ = false;
    clearYank();
  }
  document.addEventListener('keydown', event => {
    if (keymapDialog?.open) {
      if (event.key === 'Escape' || event.key === '?') toggleKeymap();
      return;
    }
    if (event.key === 'F1') {
      event.preventDefault();
      document.querySelector('.shell')?.classList.toggle('rail-hidden');
      return;
    }
    if (editable()) return;
    setInputMode('keyboard');
    if (visual && (event.key === 'v' || event.key === 'Escape')) {
      event.preventDefault();
      stopVisual();
      return;
    }
    if (visual && event.key === 'y') {
      event.preventDefault();
      const blocks = visualRange();
      stopVisual();
      yankBlocks(blocks);
      return;
    }
    if (pendingY) { handleYankKey(event); return; }
    if (visual && handleVisualKey(event)) { event.preventDefault(); return; }
    // A count prefixes the next motion.
    if (!event.ctrlKey && !event.altKey && !event.metaKey && /^[0-9]$/.test(event.key) && !focused?.matches?.('.question-field')) {
      if (count || event.key !== '0') {
        count += event.key;
        event.preventDefault();
        return;
      }
    }
    const n = count ? Number(count) : 1;
    count = '';
    if (event.key === '?') { event.preventDefault(); toggleKeymap(); return; }
    if (event.ctrlKey && !event.altKey && !event.metaKey && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
      event.preventDefault();
      sectionJump(event.key === 'ArrowDown' ? 1 : -1, n);
      return;
    }
    if (event.ctrlKey && !event.altKey && !event.metaKey && (event.key === 'd' || event.key === 'u')) {
      event.preventDefault();
      halfPageMove(event.key === 'd' ? 1 : -1, n);
      return;
    }
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key === 'g') {
      event.preventDefault();
      if (pendingG) {
        clearPending();
        setFocus(focusStops()[0], true);
      } else {
        clearPending();
        pendingG = true;
        setTimeout(() => { pendingG = false; }, 650);
      }
      return;
    }
    if (event.key === 'z') {
      event.preventDefault();
      if (pendingZ) {
        clearPending();
        alignFocus('z');
      } else {
        clearPending();
        pendingZ = true;
        setTimeout(() => { pendingZ = false; }, 650);
      }
      return;
    }
    if (pendingZ && (event.key === 't' || event.key === 'b')) {
      event.preventDefault();
      const where = event.key;
      clearPending();
      alignFocus(where);
      return;
    }
    if (pendingG) clearPending();
    if (event.key === 'j' || event.key === 'k' || event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      moveFocus((event.key === 'j' || event.key === 'ArrowDown' ? 1 : -1) * n);
      return;
    }
    if (event.key === 'Q') {
      const field = fields.find(item => !(item.querySelector('.question-reply')?.textContent || '').trim());
      if (field) setFocus(field, true);
      else flashStatus('No unanswered questions');
      event.preventDefault();
      return;
    }
    const field = focused?.matches?.('.question-field') ? focused : null;
    if (field && /^[1-9]$/.test(event.key)) {
      const options = [...field.querySelectorAll('.question-option')];
      const option = options[Number(event.key) - 1];
      if (!option) return;
      event.preventDefault();
      options.forEach(item => item.classList.remove('selected'));
      option.classList.add('selected');
      const answer = option.textContent.trim();
      setBody(field.querySelector('.question-reply'), answer);
      rememberReply(field.dataset.field, answer);
      return;
    }
    if (field && (event.key === 'Enter' || event.key === 'i')) {
      event.preventDefault();
      edit(field, 'reply');
      return;
    }
    if (event.key === 'Enter' && focused?.classList.contains('limpid-annotation')) {
      event.preventDefault();
      edit(focused, 'comment');
      return;
    }
    if (!field && (event.key === 'i' || event.key === 'I' || event.key === 'A')) {
      event.preventDefault();
      edit(focused, 'comment', event.key);
      return;
    }
    if (event.key === 'O') {
      event.preventDefault();
      // Above: on the block before, as limpid-view's O does.
      const base = focused?.classList.contains('limpid-annotation') ? precedingStop(focused) : focused;
      if (base?.matches('.question-field')) { edit(base, 'reply'); return; }
      const blocks = focusStops().filter(element => !element.classList.contains('limpid-annotation'));
      const at = blocks.indexOf(base);
      edit(at > 0 ? blocks[at - 1] : base, 'comment');
      return;
    }
    if (event.key === 'c' || event.key === 'o') {
      event.preventDefault();
      edit(focused, 'comment');
      return;
    }
    if (event.key === 'x') {
      event.preventDefault();
      if (focused?.classList.contains('limpid-annotation')) deleteComment(focused);
      return;
    }
    if (event.key === 'v') { event.preventDefault(); startVisual(); return; }
    if (event.key === 'y') { event.preventDefault(); startYank(); return; }
    if (event.key === 'Y') { event.preventDefault(); yankWholePage(); return; }
    if (event.key === 'S') {
      event.preventDefault();
      post('review', currentPayload());
      return;
    }
    if (event.key === 't') {
      event.preventDefault();
      document.querySelector('.shell')?.classList.toggle('rail-hidden');
      return;
    }
    if (event.key === '{' || event.key === '}') {
      event.preventDefault();
      sectionJump(event.key === '}' ? 1 : -1, n);
      return;
    }
    if (event.key === 'PageDown' || event.key === 'PageUp') {
      event.preventDefault();
      halfPageMove(event.key === 'PageDown' ? 1 : -1, n);
      return;
    }
    if (event.key === 'G') {
      event.preventDefault();
      setFocus(focusStops().at(-1), true);
      return;
    }
    if (event.key === 'q') { event.preventDefault(); runCommand('q'); return; }
    if (event.key === ':') { openCommand(); event.preventDefault(); return; }
    if (event.key === '/') { openSearch(); event.preventDefault(); return; }
    if (event.key === 'n' || event.key === 'N') { find(event.key === 'N'); event.preventDefault(); return; }
    if (event.key === 'r') { location.reload(); event.preventDefault(); return; }
    if (event.key === '[') { history.back(); event.preventDefault(); return; }
    if (event.key === ']') { history.forward(); event.preventDefault(); return; }
    if (event.key === '+' || event.key === '-' || event.key === '0') {
      zoom = event.key === '0' ? 1 : Math.max(0.5, Math.min(2, zoom + (event.key === '+' ? 0.1 : -0.1)));
      document.body.style.zoom = zoom;
      event.preventDefault();
      return;
    }
    if (event.key === 'Escape') { document.activeElement?.blur(); event.preventDefault(); }
  });
  // Saved replies and comments ride in the page itself, after this script.
  const restore = () => {
    ensureGuideKeys();
    let stored = {};
    try { stored = JSON.parse(document.getElementById('limpid-annotations')?.textContent || '{}'); }
    catch { stored = {}; }
    if (stored.replies) window.limpidRestoreReplies(stored.replies);
    if (stored.comments) window.limpidRestoreComments(stored.comments);
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', restore, {once: true});
  else restore();
  requestAnimationFrame(() => { initFocus(); updateScrollSpy(); });
})();

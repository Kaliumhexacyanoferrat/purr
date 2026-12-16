// In-file search (⌘F): finds matches in the code text of the rendered rows and
// paints them with the CSS Custom Highlight API, so the row DOM is never touched.

export type Match = { row: number; start: number; range: Range };

/** Smart case: case-insensitive unless the query has an uppercase letter. */
export function matcher(query: string): ((text: string) => number[]) | null {
  if (!query) return null;
  const sensitive = query !== query.toLowerCase();
  const q = sensitive ? query : query.toLowerCase();
  return (text) => {
    const t = sensitive ? text : text.toLowerCase();
    const out: number[] = [];
    for (let i = t.indexOf(q); i >= 0; i = t.indexOf(q, i + q.length)) out.push(i);
    return out;
  };
}

/** A DOM range over `len` characters starting at `start` of `el`'s text. */
function rangeAt(el: Element, start: number, len: number): Range | null {
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  let pos = 0, begun = false;
  for (let n = walker.nextNode() as Text | null; n; n = walker.nextNode() as Text | null) {
    const end = pos + n.data.length;
    if (!begun && start < end) {
      range.setStart(n, start - pos);
      begun = true;
    }
    if (begun && start + len <= end) {
      range.setEnd(n, start + len - pos);
      return range;
    }
    pos = end;
  }
  return null;
}

/** Every match in the code cells of the rows rendered under `root`, in order. */
export function findMatches(root: HTMLElement, query: string): Match[] {
  const find = matcher(query);
  if (!find) return [];
  const out: Match[] = [];
  for (const row of root.querySelectorAll<HTMLElement>(".ln[data-i]")) {
    const code = row.querySelector(".code");
    if (!code) continue;
    for (const start of find(code.textContent ?? "")) {
      const range = rangeAt(code, start, query.length);
      if (range) out.push({ row: +row.dataset.i!, start, range });
    }
  }
  return out;
}

const supported = typeof CSS !== "undefined" && "highlights" in CSS;

/** Paint all matches, and the current one on top. */
export function paint(matches: Match[], current: number) {
  if (!supported) return;
  CSS.highlights.set("find", new Highlight(...matches.map((m) => m.range)));
  const cur = matches[current];
  if (cur) CSS.highlights.set("find-current", new Highlight(cur.range));
  else CSS.highlights.delete("find-current");
}

export function clearPaint() {
  if (!supported) return;
  CSS.highlights.delete("find");
  CSS.highlights.delete("find-current");
}

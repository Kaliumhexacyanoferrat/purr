import { createEffect, createMemo, createSelector, createSignal, For, on, Show, type JSX } from "solid-js";
import type { FileDiff } from "./types";
import type { Range } from "./sections";
import { langFor, tokenize, type Tok } from "./highlight";
import { scopeAt } from "./scope";

const STEP = 20;
const MAX_HIGHLIGHT_LINES = 20000;
const isMac = navigator.platform.toLowerCase().includes("mac");

type LineRow = { t: "line"; i: number; delAbove: boolean };
type GapRow = { t: "gap"; key: number; start: number; end: number; hidden: number; atStart: boolean; atEnd: boolean };
type Row = LineRow | GapRow;
type Expansion = { top: number; bottom: number };

export default function FileView(props: {
  diff: FileDiff;
  ctx: number;
  hideRemoved: boolean;
  hideComments: boolean;
  fullFile: boolean;
  highlight: Range | null;
  onOpen: (line: number) => void;
  /** Explain hint at the right edge, shown on hover for lines where it applies. */
  canExplain: (i: number) => boolean;
  onExplain: (i: number) => void;
  onLineHover: (i: number | null) => void;
}) {
  const lines = () => props.diff.lines;

  // Expanded gaps, keyed by where the gap starts. Reset when the layout basis changes.
  const [expanded, setExpanded] = createSignal<Record<number, Expansion>>({});
  createEffect(on(() => props.ctx, () => setExpanded({}), { defer: true }));

  // Syntax highlighting of both full file versions, so tokenizer state is right
  // even deep inside the hidden context.
  const [toks, setToks] = createSignal<{ old: Tok[][]; new: Tok[][] } | null>(null);
  createEffect(
    on(
      () => props.diff,
      async (d) => {
        setToks(null);
        const lang = langFor(d.path);
        if (!lang || d.lines.length > MAX_HIGHLIGHT_LINES) return;
        const side = (k: "old" | "new") => d.lines.filter((l) => l[k] != null).map((l) => l.text).join("\n");
        try {
          const [o, n] = await Promise.all([tokenize(side("old"), lang), tokenize(side("new"), lang)]);
          if (props.diff === d) setToks({ old: o, new: n });
        } catch (e) {
          console.warn("purr: highlighting failed", e);
        }
      },
    ),
  );

  // Which line of the feature version a row maps to (removed lines map to the
  // next surviving line), for opening in the editor.
  const target = createMemo(() => {
    const L = lines();
    const out = new Array<number>(L.length);
    let next = 0;
    for (let i = L.length - 1; i >= 0; i--) {
      if (L[i].new != null) next = L[i].new!;
      out[i] = next;
    }
    let prev = 1;
    for (let i = 0; i < L.length; i++) {
      if (L[i].new != null) prev = L[i].new!;
      if (!out[i]) out[i] = prev;
    }
    return out;
  });

  // Row objects are cached so <For> keeps DOM nodes across re-layouts.
  // The parent remounts this component per file, so the cache never goes stale.
  const rowCache = new Map<string, LineRow>();
  const lineRow = (i: number, delAbove: boolean) => {
    const k = `${i}:${delAbove ? 1 : 0}`;
    let r = rowCache.get(k);
    if (!r) rowCache.set(k, (r = { t: "line", i, delAbove }));
    return r;
  };

  const rows = createMemo<Row[]>(() => {
    const L = lines();
    const n = L.length;
    const c = props.ctx;
    const hideC = props.hideComments;
    // With comments hidden, comment lines are neither shown nor count as changes.
    const isChange = (l: (typeof L)[number]) => l.kind !== "ctx" && !(hideC && l.comment);
    const vis = new Uint8Array(n);
    if (props.fullFile) vis.fill(1);
    else {
      // Context counts only lines that will be shown (hidden comments don't use it up).
      const shown = (l: (typeof L)[number]) => !(hideC && l.comment);
      for (let i = 0; i < n; i++) {
        if (!isChange(L[i])) continue;
        vis[i] = 1;
        for (let j = i - 1, left = c; j >= 0 && left > 0; j--) if (((vis[j] = 1), shown(L[j]))) left--;
        for (let j = i + 1, left = c; j < n && left > 0; j++) if (((vis[j] = 1), shown(L[j]))) left--;
      }
    }

    const exp = expanded();
    const out: Row[] = [];
    let pendingDel = false;
    const push = (i: number) => {
      if (hideC && L[i].comment) return;
      if (props.hideRemoved && L[i].kind === "del") return void (pendingDel = true);
      out.push(lineRow(i, pendingDel));
      pendingDel = false;
    };

    for (let i = 0; i < n; ) {
      if (vis[i]) { push(i++); continue; }
      let e = i;
      while (e < n && !vis[e]) e++;
      const x = exp[i] ?? { top: 0, bottom: 0 };
      if (x.top + x.bottom >= e - i) for (let k = i; k < e; k++) push(k);
      else {
        for (let k = i; k < i + x.top; k++) push(k);
        const start = i + x.top, end = e - x.bottom;
        let hidden = end - start;
        if (hideC) for (let k = start; k < end; k++) hidden -= L[k].comment ? 1 : 0;
        if (hidden > 0)
          out.push({ t: "gap", key: i, start, end, hidden, atStart: i === 0, atEnd: e === n });
        for (let k = e - x.bottom; k < e; k++) push(k);
      }
      i = e;
    }
    return out;
  });

  const expand = (key: number, side: keyof Expansion, by: number) =>
    setExpanded((p) => {
      const cur = p[key] ?? { top: 0, bottom: 0 };
      return { ...p, [key]: { ...cur, [side]: cur[side] + by } };
    });

  // Expand arrows live in the control column of the lines next to each gap:
  // ↓ on the line above (shows more below it), ↑ on the line below.
  type Ctl = { key: number; n: number };
  const controls = createMemo(() => {
    const down = new Map<number, Ctl>(), up = new Map<number, Ctl>();
    const R = rows();
    R.forEach((r, k) => {
      if (r.t !== "gap") return;
      const n = Math.min(STEP, r.hidden);
      const prev = R[k - 1], next = R[k + 1];
      if (!r.atStart && prev?.t === "line") down.set(prev.i, { key: r.key, n });
      if (!r.atEnd && next?.t === "line") up.set(next.i, { key: r.key, n });
    });
    return { down, up };
  });

  // Line-number columns are as wide as the file's longest number (at least 3 digits).
  const digits = createMemo(() => {
    const L = lines();
    let max = 0;
    for (const l of L) max = Math.max(max, l.old ?? 0, l.new ?? 0);
    return String(Math.max(3, String(max).length));
  });

  const tokensFor = (i: number): Tok[] | undefined => {
    const t = toks();
    const l = lines()[i];
    if (!t) return undefined;
    return l.kind === "del" ? t.old[l.old! - 1] : t.new[l.new! - 1];
  };

  // The explain hint lives only in the hovered row. One sticky anchor per changed line
  // made WebKit track thousands of sticky boxes: ~200 ms frames on a 5,000-line file.
  const [hovered, setHovered] = createSignal<number | null>(null);
  const isHovered = createSelector(hovered);
  const hover = (i: number | null) => {
    setHovered(i);
    props.onLineHover(i);
  };

  const open = (i: number) => props.onOpen(target()[i]);
  // On macOS ctrl+click is a context-menu click, so it arrives as `contextmenu`.
  const onMouseDown = (i: number) => (e: MouseEvent) => {
    if (e.button === 0 && (e.metaKey || (e.ctrlKey && !isMac))) { e.preventDefault(); open(i); }
  };
  const onContextMenu = (i: number) => (e: MouseEvent) => {
    if (e.ctrlKey) { e.preventDefault(); open(i); }
  };

  return (
    <div class="diff" style={{ "--digits": digits() }} onMouseLeave={() => hover(null)}>
      <For each={rows()}>
        {(r) =>
          r.t === "gap" ? (
            <Gap row={r} diff={props.diff} onExpand={expand} />
          ) : (
            (() => {
              const l = lines()[r.i];
              return (
                <div
                  class={`ln ${l.kind}`}
                  data-i={r.i}
                  classList={{
                    "del-above": r.delAbove,
                    hl: !!props.highlight && r.i >= props.highlight.start && r.i <= props.highlight.end,
                  }}
                  onMouseDown={onMouseDown(r.i)}
                  onMouseEnter={() => hover(r.i)}
                  onContextMenu={onContextMenu(r.i)}
                >
                  <span class="cc" onMouseDown={(e) => e.stopPropagation()}>
                    <Show when={controls().down.get(r.i)}>
                      {(c) => (
                        <button class="down" title="Show more lines below" onClick={() => expand(c().key, "top", STEP)}>
                          ↓ {c().n}
                        </button>
                      )}
                    </Show>
                    <Show when={controls().up.get(r.i)}>
                      {(c) => (
                        <button class="up" title="Show more lines above" onClick={() => expand(c().key, "bottom", STEP)}>
                          ↑ {c().n}
                        </button>
                      )}
                    </Show>
                  </span>
                  <span class="no">{l.old ?? ""}</span>
                  <span class="no">{l.new ?? ""}</span>
                  <span class="mk" />
                  <span class="code">
                    <Show when={tokensFor(r.i)} fallback={l.text}>
                      {(ts) => <For each={ts()}>{(t) => <span style={tokStyle(t)}>{t.content}</span>}</For>}
                    </Show>
                  </span>
                  <Show when={isHovered(r.i) && props.canExplain(r.i)}>
                    {/* Zero-width anchor at the right edge (sticky, so it stays in view
                        when lines don't wrap); the hint overlays the code, no reflow. */}
                    <span class="ex-anchor">
                      <button
                        class="ex-hint"
                        title="Explain this section"
                        onMouseDown={(e) => e.stopPropagation()}
                        onClick={() => props.onExplain(r.i)}
                      >
                        <kbd>e</kbd>xplain
                      </button>
                    </span>
                  </Show>
                </div>
              );
            })()
          )
        }
      </For>
    </div>
  );
}

function Gap(props: { row: GapRow; diff: FileDiff; onExpand: (key: number, side: keyof Expansion, by: number) => void }) {
  const hidden = () => props.row.hidden;
  // Where the code below the gap lives (the hidden lines' scope when nothing follows).
  const scope = () => scopeAt(props.diff, props.row.atEnd ? props.row.start : props.row.end);
  return (
    <div class="gap">
      <div class="gap-inner">
        <button
          class="all"
          title={`Show all ${hidden()} unmodified line${hidden() === 1 ? "" : "s"}`}
          onClick={() => props.onExpand(props.row.key, "top", props.row.end - props.row.start)}
        >
          show all unmodified line{hidden() === 1 ? "" : "s"} ({hidden()})
        </button>
        <span class="scope" title={scope()}>{scope()}</span>
      </div>
    </div>
  );
}

function tokStyle(t: Tok): JSX.CSSProperties {
  const s: JSX.CSSProperties = {};
  if (t.color) s.color = t.color;
  if (t.fontStyle) {
    if (t.fontStyle & 1) s["font-style"] = "italic";
    if (t.fontStyle & 2) s["font-weight"] = "bold";
    if (t.fontStyle & 4) s["text-decoration"] = "underline";
  }
  return s;
}

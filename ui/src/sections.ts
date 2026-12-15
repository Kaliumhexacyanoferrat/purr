import type { FileDiff } from "./types";

/** A range of FileDiff.lines indexes (inclusive). */
export type Range = { start: number; end: number };

/** A changed line of code: not context, not a comment, not blank. */
const isCode = (d: FileDiff, k: number) => {
  const l = d.lines[k];
  return l.kind !== "ctx" && !l.comment && l.text.trim() !== "";
};

/** Whether line `i` can start an explain action: a changed line of code (not a comment). */
export const explainable = (d: FileDiff, i: number) => isCode(d, i) && d.hunks.some((h) => i >= h.start && i <= h.end);

const indent = (text: string) => {
  let n = 0;
  for (const ch of text) {
    if (ch === " ") n++;
    else if (ch === "\t") n += 4;
    else break;
  }
  return n;
};

/**
 * The section explained when you trigger explain on line `i`: the whole block
 * if it has at most `max` changed code lines, otherwise up to `max` changed
 * lines starting at line `i`, pulled back through the enclosing headings
 * (if > for > def > class: each less indented than the last) as far as the
 * budget allows, so the section reads as a unit.
 */
export function sectionAt(d: FileDiff, i: number, max: number): Range | null {
  const h = d.hunks.find((h) => i >= h.start && i <= h.end);
  if (!h) return null;
  const changed: number[] = [];
  for (let k = h.start; k <= h.end; k++) if (isCode(d, k)) changed.push(k);
  if (changed.length <= max) return { start: h.start, end: h.end };

  let p = changed.findIndex((k) => k >= i);
  if (p < 0) p = changed.length - 1;
  let a = p;
  let level = indent(d.lines[changed[p]].text);
  for (let q = p - 1; q >= 0 && p - q < max; q--) {
    const ind = indent(d.lines[changed[q]].text);
    if (ind < level) {
      a = q;
      level = ind;
    }
  }
  const b = Math.min(changed.length - 1, a + max - 1);
  return { start: changed[a], end: changed[b] };
}

/** Feature-side line numbers for display ("Lines 12–20"). */
export function lineLabel(d: FileDiff, r: Range): string {
  const num = (k: number) => d.lines[k].new ?? d.lines[k].old ?? 0;
  const a = num(r.start), b = num(r.end);
  return a === b ? `Line ${a}` : `Lines ${a}–${b}`;
}

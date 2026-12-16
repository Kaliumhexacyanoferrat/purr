import type { FileDiff } from "./types";

/** At most this many names in a scope breadcrumb; outer ones are dropped first. */
const MAX_PARTS = 4;
const MAX_NAME = 24;

const indent = (text: string) => {
  let n = 0;
  for (const ch of text) {
    if (ch === " ") n++;
    else if (ch === "\t") n += 4;
    else break;
  }
  return n;
};

const DECL =
  /^(?:def|class|fn|func|function\*?|struct|enum|union|trait|interface|mod|module|namespace|object|record|protocol|extension|type|macro_rules!)\s+(?:\([^)]*\)\s*)?([A-Za-z_$][\w$]*)/;
const MODIFIERS =
  /^(?:(?:export|default|pub(?:\([^)]*\))?|async|static|public|private|protected|internal|unsafe|abstract|override|final|open|extern(?:\s+"[^"]*")?|declare|readonly|inline|virtual|sealed|data|const(?=\s+fn\b))\s+)+/;
const CONTROL = /^(?:\}\s*)?(else\s+if|elif|if|else|for|foreach|while|loop|match|switch|case|try|catch|except|finally|with|do|unless|when|select|guard)\b/;
const IMPL = /^impl\b(?:\s*<[^{]*?>)?\s+([\w:]+)(?:<[^{]*?>)?(?:\s+for\s+([\w:]+))?/;
const ASSIGN = /^(?:(?:let|const|var|val|mut)\s+)*([A-Za-z_$][\w$.]*)\s*(?::[^=]*)?=(?!=)/;
const KEY = /^["']?([A-Za-z_$][\w$-]*)["']?\s*:\s*\S/;
const CHAIN = /([A-Za-z_$][\w$]*(?:\s*\??\.\s*[A-Za-z_$][\w$]*)*)\s*(?:<[^()<>]*>)?\s*$/;

/** The callee of the outermost call left open at the end of the line, else of the first call. */
function callee(s: string): string | null {
  const open: number[] = [];
  let first = -1;
  for (let i = 0; i < s.length; i++) {
    if (s[i] === "(") {
      open.push(i);
      if (first < 0) first = i;
    } else if (s[i] === ")") open.pop();
  }
  for (const at of [open[0] ?? -1, first]) {
    if (at < 0) continue;
    const m = CHAIN.exec(s.slice(0, at));
    if (m) return m[1].replace(/\s+/g, "");
  }
  return null;
}

/** A short name for a line that opens a block, or null when it has none. */
export function scopeName(line: string): string | null {
  let t = line.trim();
  // String contents only confuse the parsing.
  t = t.replace(/"(?:\\.|[^"\\])*"|`[^`]*`/g, '""');
  const c = CONTROL.exec(t);
  if (c) return c[1].replace(/\s+/g, " ");
  const im = IMPL.exec(t);
  if (im) return (im[2] ?? im[1]).split("::").pop()!;
  t = t.replace(MODIFIERS, "");
  const d = DECL.exec(t);
  if (d) return d[1];
  const a = ASSIGN.exec(t);
  if (a) return a[1];
  const k = KEY.exec(t);
  if (k) return k[1];
  const f = callee(t);
  if (f) {
    // Keep the last two segments: `app.routes.get` → `routes.get`.
    const parts = f.split(/\??\./);
    return parts.slice(-2).join(".");
  }
  return null;
}

const shorten = (s: string) => (s.length > MAX_NAME ? s.slice(0, MAX_NAME - 1) + "…" : s);

/**
 * The enclosing scopes of line `i` as a short breadcrumb ("routes.get › forEach"),
 * outermost first, or "." at the top level. Found by indentation: each less
 * indented line above it opens an enclosing block. Uses the feature side
 * (removed lines are skipped), and ignores blank and comment lines.
 */
export function scopeAt(d: FileDiff, i: number): string {
  const L = d.lines;
  const usable = (k: number) => L[k].kind !== "del" && !L[k].comment && L[k].text.trim() !== "";
  // Measure from the nearest usable line at or below `i` (a blank line has no indent).
  let from = i;
  while (from < L.length && !usable(from)) from++;
  if (from >= L.length) {
    from = i;
    while (from >= 0 && !usable(from)) from--;
    if (from < 0) return ".";
  }
  // A closing `}` / `)` / `]` belongs to the block it closes, one level in.
  let level = indent(L[from].text) + (/^[)\]}]/.test(L[from].text.trim()) ? 1 : 0);
  const names: string[] = [];
  for (let k = from - 1; k >= 0 && level > 0; k--) {
    if (!usable(k)) continue;
    const text = L[k].text;
    const ind = indent(text);
    if (ind >= level) continue;
    level = ind;
    const t = text.trim();
    let head = t;
    // `) -> T {` or `]): {` close a multi-line header: name it from the line that began it.
    if (/^[)\]]/.test(t))
      for (let j = k - 1; j >= 0; j--) {
        if (!usable(j) || indent(L[j].text) !== ind) continue;
        if (/^[)\]}]/.test(L[j].text.trim())) continue;
        head = L[j].text.trim();
        k = j;
        break;
      }
    const name = scopeName(head);
    if (name) names.push(shorten(name));
  }
  if (!names.length) return ".";
  names.reverse();
  return (names.length > MAX_PARTS ? ["…", ...names.slice(-MAX_PARTS)] : names).join(" › ");
}

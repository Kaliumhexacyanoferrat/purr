import {
  bundledLanguagesAlias,
  bundledLanguagesInfo,
  createHighlighter,
  type Highlighter,
} from "shiki";

export type Tok = { content: string; color?: string; fontStyle?: number };

let FALLBACK_THEME = "github-dark-default";
let theme = FALLBACK_THEME;
let hl: Promise<Highlighter> | null = null;

function highlighter(): Promise<Highlighter> {
  return (hl ??= createHighlighter({ themes: [theme], langs: [] }).catch(() => {
    console.warn(`purr: unknown theme "${theme}", using ${FALLBACK_THEME}`);
    theme = FALLBACK_THEME;
    return createHighlighter({ themes: [theme], langs: [] });
  }));
}

/** Sets the theme and returns its editor colours, for the code area. Call once, before highlighting. */
export async function initTheme(name: string, mode: "dark" | "light"): Promise<{ fg: string; bg: string }> {
  FALLBACK_THEME = mode === "light" ? "github-light-default" : "github-dark-default";
  theme = name || FALLBACK_THEME;
  const h = await highlighter();
  const t = h.getTheme(theme);
  return { fg: t.fg, bg: t.bg };
}

const byExt = new Map<string, string>();
for (const l of bundledLanguagesInfo) byExt.set(l.id, l.id);
for (const a of Object.keys(bundledLanguagesAlias)) byExt.set(a, a);
for (const [ext, id] of Object.entries({
  mjs: "javascript", cjs: "javascript", mts: "typescript", cts: "typescript",
  h: "c", hpp: "cpp", cc: "cpp", hh: "cpp", kt: "kotlin", kts: "kotlin",
  yml: "yaml", htm: "html", zsh: "shellscript", bash: "shellscript", sh: "shellscript",
})) byExt.set(ext, id);

const byName: Record<string, string> = {
  Dockerfile: "docker", Makefile: "make", Justfile: "just", "CMakeLists.txt": "cmake",
};

export function langFor(path: string): string | null {
  const base = path.split("/").pop() ?? path;
  if (byName[base]) return byName[base];
  const dot = base.lastIndexOf(".");
  if (dot < 0) return null;
  return byExt.get(base.slice(dot + 1).toLowerCase()) ?? null;
}

export async function tokenize(code: string, lang: string): Promise<Tok[][]> {
  const h = await highlighter();
  if (!h.getLoadedLanguages().includes(lang)) await h.loadLanguage(lang as any);
  return h
    .codeToTokens(code, { lang: lang as any, theme })
    .tokens.map((line) => line.map((t) => ({ content: t.content, color: t.color, fontStyle: t.fontStyle })));
}

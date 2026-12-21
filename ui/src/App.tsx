import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import FileView from "./FileView";
import ExplainPanel, { forgetExplains, requestExplain } from "./ExplainPanel";
import Paw from "./Paw";
import { explainable, sectionAt, type Range } from "./sections";
import { initTheme } from "./highlight";
import { buildTree, treeOrder, type TreeRow } from "./tree";
import { clearPaint, findMatches, matcher, paint, type Match } from "./search";
import type { ChangedFile, FileDiff, Session } from "./types";

export default function App() {
  const [session, setSession] = createSignal<Session | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  onMount(() =>
    invoke<Session>("get_session").then(async (s) => {
      const systemDark = matchMedia("(prefers-color-scheme: dark)");
      const mode = s.appearance === "auto" ? (systemDark.matches ? "dark" : "light") : s.appearance;
      // Tokens are coloured for one theme, so re-render when the OS flips in auto mode.
      if (s.appearance === "auto") systemDark.addEventListener("change", () => location.reload());
      const root = document.documentElement;
      root.dataset.mode = mode;
      const { fg, bg } = await initTheme(mode === "light" ? s.light_theme : s.dark_theme, mode);
      root.style.setProperty("--code-fg", fg);
      root.style.setProperty("--code-bg", bg);
      setSession(s);
    }, (e) => setError(String(e))),
  );
  return (
    <Show when={session()} fallback={<div class="splash">{error() ?? "Loading…"}</div>}>
      {(s) => <Review s={s()} />}
    </Show>
  );
}

const short = (sha: string) => sha.slice(0, 8);

/** Footer key hints: keys, short label, full description (tooltip). */
const HINTS: [string[], string, string][] = [
  [["j", "k"], "files", "Next / previous file"],
  [["v"], "viewed", "Mark the file viewed and move to the next"],
  [["d"], "removed", "Hide / show removed lines"],
  [["c"], "comments", "Hide / show comments"],
  [["f"], "full", "Show the full file"],
  [["w"], "wrap", "Wrap long lines"],
  [["[", "]"], "panels", "Collapse / expand the file list and the explain panel"],
  [["+", "−"], "context", "More / less context around changes"],
  [["/"], "filter", "Edit the suffix filter"],
  [["x"], "hidden", "Show hidden files"],
  [["r"], "refresh", "Check for new commits now"],
  [["⌘F"], "find", "Find in file (Enter / ⇧Enter: next / previous)"],
  [["o"], "open", "Open in your editor (or Ctrl/⌘+click a line)"],
];

function Review(props: { s: Session }) {
  const s = props.s;

  // Files and merge-base change when a reviewed branch gets new commits (see refresh).
  const [allFiles, setAllFiles] = createSignal(s.files);
  const [mergeBase, setMergeBase] = createSignal(s.merge_base);

  // --- file filtering -------------------------------------------------------
  // The filter box is remembered per repo; without a saved value it starts from config
  // `exclude` + `-x`. Suffixes given with `-x` this time are added to a saved value too.
  const filterKey = `purr:filter:${s.repo_root}`;
  const savedFilter = localStorage.getItem(filterKey);
  const initialFilter = () => {
    if (savedFilter == null) return s.exclude.join(", ");
    const have = savedFilter.split(",").map((x) => x.trim()).filter(Boolean);
    const extra = s.cli_exclude.filter((x) => !have.includes(x));
    return [savedFilter.trim(), ...extra].filter(Boolean).join(", ");
  };
  const [excludeText, setExcludeText] = createSignal(initialFilter());
  createEffect(on(excludeText, (t) => localStorage.setItem(filterKey, t), { defer: true }));
  const suffixes = createMemo(() => excludeText().split(",").map((x) => x.trim()).filter(Boolean));
  const isExcluded = (f: ChangedFile) => suffixes().some((x) => f.path.endsWith(x));
  const [showExcluded, setShowExcluded] = createSignal(false);
  // Hiding comments is part of the filter: comment lines leave the counts and
  // files whose only changes are comments are hidden.
  const [hideComments, setHideComments] = createSignal(s.hide_comments);
  const added = (f: ChangedFile) => (f.additions ?? 0) - (hideComments() ? f.comment_additions ?? 0 : 0);
  const removed = (f: ChangedFile) => (f.deletions ?? 0) - (hideComments() ? f.comment_deletions ?? 0 : 0);
  const commentOnly = (f: ChangedFile) =>
    (f.additions ?? 0) + (f.deletions ?? 0) > 0 && added(f) === 0 && removed(f) === 0;
  const isHidden = (f: ChangedFile) => isExcluded(f) || (hideComments() && commentOnly(f));
  // Files in tree order (folders before files), so j/k follow the list as shown.
  const files = createMemo(() =>
    allFiles().filter((f) => showExcluded() || !isHidden(f)).sort((a, b) => treeOrder(a.path, b.path)),
  );
  const hiddenCount = createMemo(() => allFiles().filter(isHidden).length);

  // --- view options ---------------------------------------------------------
  const [hideRemoved, setHideRemoved] = createSignal(s.hide_removed);
  const [ctx, setCtx] = createSignal(s.context_lines);
  const [fullFile, setFullFile] = createSignal(s.full_file);
  const [wrap, setWrap] = createSignal(s.wrap);
  const [explainOpen, setExplainOpen] = createSignal(s.explain_open);
  const [filesOpen, setFilesOpen] = createSignal(true);
  // File list width: dragged by its right edge, remembered; null = the default clamp().
  const widthKey = "purr:files-width";
  const [filesWidth, setFilesWidth] = createSignal<number | null>(Number(localStorage.getItem(widthKey)) || null);
  const startResize = (e: PointerEvent) => {
    e.preventDefault();
    const handle = e.currentTarget as HTMLElement;
    const left = handle.parentElement!.getBoundingClientRect().left;
    handle.setPointerCapture(e.pointerId);
    document.body.classList.add("resizing");
    const onMove = (m: PointerEvent) => setFilesWidth(Math.round(Math.max(160, Math.min(m.clientX - left, innerWidth * 0.6))));
    const onUp = () => {
      handle.removeEventListener("pointermove", onMove);
      document.body.classList.remove("resizing");
      const w = filesWidth();
      if (w) localStorage.setItem(widthKey, String(w));
    };
    handle.addEventListener("pointermove", onMove);
    handle.addEventListener("pointerup", onUp, { once: true });
  };
  const resetWidth = () => {
    setFilesWidth(null);
    localStorage.removeItem(widthKey);
  };
  const [hoverRange, setHoverRange] = createSignal<Range | null>(null);
  const [hoverLine, setHoverLine] = createSignal<number | null>(null);
  const section = (i: number) => {
    const d = diff();
    return d ? sectionAt(d, i, s.explain_section_lines) : null;
  };
  const canExplain = (i: number) => {
    const d = diff();
    return !!d && explainable(d, i);
  };
  const explainLine = (i: number) => {
    const d = diff(), r = section(i);
    if (!d || !r) return;
    setExplainOpen(true);
    requestExplain(d.path, r);
  };
  const jumpTo = (h: Range) => {
    for (let i = h.start; i <= h.end; i++) {
      const el = mainEl.querySelector(`.ln[data-i="${i}"]`);
      if (el) return el.scrollIntoView({ block: "center", behavior: "smooth" });
    }
  };

  // --- viewed state, remembered per file content ------------------------------
  const viewedKey = `purr:viewed:${s.repo_root}`;
  const [viewed, setViewed] = createSignal<Record<string, string>>(
    JSON.parse(localStorage.getItem(viewedKey) ?? "{}"),
  );
  // "Viewed" means you saw this exact change: both sides must match. Keying on the new
  // content alone kept files viewed when only the comparison changed (e.g. a branch
  // reviewed against its parent, then merged into it and compared with main).
  const fileVersion = (f: ChangedFile) => `${f.old_blob ?? "added"}..${f.new_blob ?? "deleted"}`;
  const isViewed = (f: ChangedFile) => viewed()[f.path] === fileVersion(f);
  const toggleViewed = (f: ChangedFile) => {
    const next = { ...viewed() };
    if (isViewed(f)) delete next[f.path];
    else next[f.path] = fileVersion(f);
    setViewed(next);
    localStorage.setItem(viewedKey, JSON.stringify(next));
  };
  const viewedCount = createMemo(() => files().filter(isViewed).length);

  // Line totals follow the file filter; hidden files are summed separately.
  const sum = (fs: ChangedFile[]) =>
    fs.reduce((t, f) => ({ a: t.a + added(f), r: t.r + removed(f), n: t.n + 1 }), { a: 0, r: 0, n: 0 });
  const totals = createMemo(() => sum(files()));
  const hiddenTotals = createMemo(() => (showExcluded() ? null : sum(allFiles().filter(isHidden))));

  // --- folder tree ----------------------------------------------------------------
  const [collapsed, setCollapsed] = createSignal<Set<string>>(new Set());
  const toggleDir = (dir: string) => {
    const next = new Set(collapsed());
    if (!next.delete(dir)) next.add(dir);
    setCollapsed(next);
  };
  const expandTo = (path: string) => {
    const c = collapsed();
    if ([...c].some((d) => path.startsWith(d))) setCollapsed(new Set([...c].filter((d) => !path.startsWith(d))));
  };
  // Row objects are cached by identity so <For> keeps their DOM nodes.
  const rowCache = new Map<string, TreeRow<ChangedFile>>();
  const rows = createMemo(() => {
    const c = collapsed();
    return buildTree(files(), (f) => f.path)
      .filter((r) => ![...c].some((d) => r.path !== d && r.path.startsWith(d)))
      .map((r) => {
        const k = `${r.kind}:${r.path}:${r.depth}:${r.name}`;
        const hit = rowCache.get(k);
        // A refresh brings new file objects (new counts); rebuild those rows.
        if (hit && (hit.kind === "dir" || (r.kind === "file" && hit.file === r.file))) return hit;
        rowCache.set(k, r);
        return r;
      });
  });
  const filesUnder = (dir: string) => files().filter((f) => f.path.startsWith(dir));

  // --- selection and diff loading ---------------------------------------------
  // The selected file lives in the URL hash so a reload keeps your place.
  const [selected, setSelected] = createSignal<string | null>(decodeURIComponent(location.hash.slice(1)) || null);
  createEffect(() => {
    const fs = files();
    if (!fs.some((f) => f.path === selected())) setSelected(fs[0]?.path ?? null);
  });
  createEffect(() => history.replaceState(null, "", selected() ? `#${encodeURIComponent(selected()!)}` : "#"));
  const current = createMemo(() => allFiles().find((f) => f.path === selected()) ?? null);

  const cache = new Map<string, Promise<FileDiff>>();
  const load = (path: string) => {
    let p = cache.get(path);
    if (!p) {
      p = invoke<FileDiff>("get_file_diff", { path });
      p.catch(() => cache.delete(path));
      cache.set(path, p);
    }
    return p;
  };
  const [diff, setDiff] = createSignal<FileDiff | null>(null);
  const [diffError, setDiffError] = createSignal<string | null>(null);
  let mainEl!: HTMLDivElement; // the code scroller (below the file header)
  createEffect(
    on(selected, (path) => {
      setDiff(null);
      setDiffError(null);
      if (!path) return;
      load(path).then(
        (d) => {
          if (selected() !== path) return;
          setDiff(d);
          mainEl.scrollTop = 0;
          const fs = files();
          const next = fs[fs.findIndex((f) => f.path === path) + 1];
          if (next) load(next.path); // prefetch
        },
        (e) => selected() === path && setDiffError(String(e)),
      );
    }),
  );

  // --- refresh: follow new commits on the reviewed branches --------------------
  // Checked when the window regains focus (e.g. after committing in your editor) and on `r`.
  // Only files whose content changed are reloaded; explanations of other files stay.
  type Anchor = { line: number; side: "new" | "old"; offset: number };
  const bodyTop = () => mainEl.getBoundingClientRect().top;
  const lineRows = () => [...mainEl.querySelectorAll<HTMLElement>(".ln[data-i]")];
  const scrollAnchor = (): Anchor | null => {
    const d = diff();
    if (!d) return null;
    const top = bodyTop();
    const el = lineRows().find((e) => e.getBoundingClientRect().bottom > top);
    if (!el) return null;
    const l = d.lines[+el.dataset.i!];
    return l.new != null
      ? { line: l.new, side: "new", offset: el.getBoundingClientRect().top - top }
      : { line: l.old!, side: "old", offset: el.getBoundingClientRect().top - top };
  };
  const restoreAnchor = (a: Anchor | null) =>
    requestAnimationFrame(() => {
      const d = diff();
      if (!a || !d) return void (mainEl.scrollTop = 0);
      const i = d.lines.findIndex((l) => (l[a.side] ?? -1) >= a.line);
      const rows = lineRows();
      const el = rows.find((e) => +e.dataset.i! >= (i < 0 ? d.lines.length : i)) ?? rows[rows.length - 1];
      if (el) mainEl.scrollTop += el.getBoundingClientRect().top - bodyTop() - a.offset;
    });

  // --- keep your place when the code column changes width -----------------------
  // Opening a panel, dragging the sidebar or resizing the window re-wraps lines, which
  // would shift the code. WebKit has no scroll anchoring, so do it by hand: remember the
  // hovered line (else the top visible one) and its offset, and restore it on resize.
  let place: { i: number; offset: number } | null = null;
  let observedWidth = 0; // the width `place` belongs to; updated by the ResizeObserver
  const capturePlace = () => {
    if (!diff()) return void (place = null);
    // The width changed and the observer hasn't restored yet: whatever is under the
    // cursor now (a new hovered line) is the shifted layout, not your place.
    if (mainEl.clientWidth !== observedWidth) return;
    const top = bodyTop(), bottom = mainEl.getBoundingClientRect().bottom;
    const h = hoverLine();
    let el = h != null ? mainEl.querySelector<HTMLElement>(`.ln[data-i="${h}"]`) : null;
    const r = el?.getBoundingClientRect();
    if (!r || r.bottom <= top || r.top >= bottom) {
      const m = mainEl.getBoundingClientRect();
      el = document.elementFromPoint(m.left + m.width / 2, top + 2)?.closest<HTMLElement>(".ln[data-i]") ?? null;
    }
    place = el ? { i: +el.dataset.i!, offset: el.getBoundingClientRect().top - top } : null;
  };
  const restorePlace = () => {
    const el = place && mainEl.querySelector<HTMLElement>(`.ln[data-i="${place.i}"]`);
    if (el) mainEl.scrollTop += el.getBoundingClientRect().top - bodyTop() - place!.offset;
  };
  // Captured once scrolling or hovering settles, not per frame: on big files the
  // lookup forces layout and hit testing of every row, which made scrolling stutter.
  // A key or click (which may change the width) flushes a pending capture first.
  let captureTimer = 0;
  const queueCapture = () => {
    clearTimeout(captureTimer);
    captureTimer = window.setTimeout(() => ((captureTimer = 0), capturePlace()), 120);
  };
  const flushCapture = () => {
    if (!captureTimer) return;
    clearTimeout(captureTimer);
    captureTimer = 0;
    capturePlace();
  };
  createEffect(on([diff, hoverLine], () => queueCapture(), { defer: true }));
  onMount(() => {
    window.addEventListener("keydown", flushCapture, { capture: true });
    window.addEventListener("pointerdown", flushCapture, { capture: true });
    onCleanup(() => {
      clearTimeout(captureTimer);
      window.removeEventListener("keydown", flushCapture, { capture: true });
      window.removeEventListener("pointerdown", flushCapture, { capture: true });
    });
    mainEl.addEventListener("scroll", queueCapture, { passive: true });
    mainEl.addEventListener("scroll", () => mainEl.classList.toggle("hscrolled", mainEl.scrollLeft > 0), { passive: true });
    observedWidth = mainEl.clientWidth;
    // Runs after layout, before paint: the shift is never seen.
    const ro = new ResizeObserver(() => {
      if (mainEl.clientWidth === observedWidth) return;
      observedWidth = mainEl.clientWidth;
      restorePlace();
    });
    ro.observe(mainEl);
    onCleanup(() => ro.disconnect());
  });

  // --- in-file search (⌘F) ------------------------------------------------------
  // Searches the code of the rows shown; matches in collapsed lines are only counted.
  // Recomputed when the rendered rows change (file switch, expansion, highlighting).
  const [findOpen, setFindOpen] = createSignal(false);
  const [findQuery, setFindQuery] = createSignal("");
  const [findState, setFindState] = createSignal({ total: 0, current: -1, hidden: 0 });
  let findEl!: HTMLInputElement;
  let matches: Match[] = [];
  let lastMatch: { row: number; start: number } | null = null;

  const recomputeFind = (fromView: boolean) => {
    const q = findQuery();
    if (!findOpen() || !q || !diff()) {
      matches = [];
      clearPaint();
      setFindState({ total: 0, current: -1, hidden: 0 });
      return;
    }
    matches = findMatches(mainEl, q);
    let cur = -1;
    if (matches.length) {
      const last = lastMatch;
      if (!fromView && last) {
        cur = matches.findIndex((m) => m.row > last.row || (m.row === last.row && m.start >= last.start));
      } else {
        const top = bodyTop();
        cur = matches.findIndex((m) => m.range.getBoundingClientRect().bottom > top);
      }
      if (cur < 0) cur = 0;
      lastMatch = { row: matches[cur].row, start: matches[cur].start };
    }
    const shown = new Set(lineRows().map((e) => +e.dataset.i!));
    const find = matcher(q)!;
    let hidden = 0;
    diff()!.lines.forEach((l, i) => !shown.has(i) && (hidden += find(l.text).length));
    setFindState({ total: matches.length, current: cur, hidden });
    paint(matches, cur);
  };
  const revealMatch = (m: Match | undefined) => {
    if (!m) return;
    const r = m.range.getBoundingClientRect(), box = mainEl.getBoundingClientRect();
    if (r.top < box.top + 30 || r.bottom > box.bottom - 30) mainEl.scrollTop += r.top - (box.top + box.height / 3);
    if (r.left < box.left + 130 || r.right > box.right - 20) mainEl.scrollLeft += r.left - (box.left + box.width / 2);
  };
  const goFind = (delta: number) => {
    const n = matches.length;
    if (!n) return;
    const cur = (findState().current + delta + n) % n;
    lastMatch = { row: matches[cur].row, start: matches[cur].start };
    setFindState((st) => ({ ...st, current: cur }));
    paint(matches, cur);
    revealMatch(matches[cur]);
  };
  const openFind = () => {
    setFindOpen(true);
    findEl.focus();
    findEl.select();
    recomputeFind(true);
  };
  const closeFind = () => {
    setFindOpen(false);
    recomputeFind(true);
    findEl?.blur();
  };
  const onFindInput = (q: string) => {
    setFindQuery(q);
    lastMatch = null;
    recomputeFind(true);
    revealMatch(matches[findState().current]);
  };
  createEffect(on(diff, () => (lastMatch = null), { defer: true }));
  onMount(() => {
    let queued = false;
    const mo = new MutationObserver(() => {
      if (queued || !findOpen() || !findQuery()) return;
      queued = true;
      requestAnimationFrame(() => ((queued = false), recomputeFind(lastMatch == null)));
    });
    mo.observe(mainEl, { childList: true, subtree: true, characterData: true });
    onCleanup(() => {
      mo.disconnect();
      clearPaint();
    });
  });

  /** Toggle wrapping without losing your place. */
  const toggleWrap = () => {
    capturePlace();
    setWrap((v) => !v);
    restorePlace();
  };

  let refreshing = false;
  const refresh = async (manual = false) => {
    if (refreshing) return;
    refreshing = true;
    try {
      const next = await invoke<Session | null>("refresh");
      if (!next) return void (manual && say("Up to date"));
      const sig = (f: ChangedFile) => [f.status, f.old_path, f.old_blob, f.new_blob].join(":");
      const before = new Map(allFiles().map((f) => [f.path, sig(f)]));
      const after = new Map(next.files.map((f) => [f.path, sig(f)]));
      const changed = new Set<string>();
      for (const [p, v] of after) if (before.get(p) !== v) changed.add(p);
      for (const p of before.keys()) if (!after.has(p)) changed.add(p);
      for (const p of changed) cache.delete(p);
      forgetExplains([...changed]);

      const path = selected();
      const reload = !!path && changed.has(path) && after.has(path);
      const anchor = reload ? scrollAnchor() : null;
      setMergeBase(next.merge_base);
      setAllFiles(next.files);
      if (reload) {
        load(path!).then(
          (d) => {
            if (selected() !== path) return;
            setDiffError(null);
            setDiff(d);
            restoreAnchor(anchor);
          },
          (e) => selected() === path && setDiffError(String(e)),
        );
      }
      const n = changed.size;
      const files = `${n} file${n === 1 ? "" : "s"} changed`;
      say(s.uncommitted ? `Working tree updated: ${files}` : `Updated to ${s.feature} @${short(next.feature_sha)}: ${files}`);
    } catch (e) {
      if (manual) say(String(e), true);
    } finally {
      refreshing = false;
    }
  };
  const onFocus = () => void refresh();
  const onVisible = () => document.visibilityState === "visible" && void refresh();
  window.addEventListener("focus", onFocus);
  document.addEventListener("visibilitychange", onVisible);
  onCleanup(() => {
    window.removeEventListener("focus", onFocus);
    document.removeEventListener("visibilitychange", onVisible);
  });

  const move = (delta: number) => {
    const fs = files();
    const i = fs.findIndex((f) => f.path === selected());
    const n = fs[Math.max(0, Math.min(fs.length - 1, i + delta))];
    if (n) {
      expandTo(n.path);
      setSelected(n.path);
      document.querySelector(`[data-path="${CSS.escape(n.path)}"]`)?.scrollIntoView({ block: "nearest" });
    }
  };

  // --- editor -----------------------------------------------------------------
  const [toast, setToast] = createSignal<{ msg: string; err: boolean } | null>(null);
  let toastTimer: number | undefined;
  const say = (msg: string, err = false) => {
    setToast({ msg, err });
    clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => setToast(null), err ? 8000 : 3500);
  };
  const openLine = (line: number) => {
    const f = current();
    if (!f) return;
    if (f.status === "D") return say(s.uncommitted ? "File was deleted in the working tree" : "File was deleted on the feature branch", true);
    invoke<string>("open_in_editor", { path: f.path, line }).then((m) => say(m), (e) => say(String(e), true));
  };
  const firstChange = () => diff()?.lines.find((l) => l.kind !== "ctx")?.new ?? 1;

  // --- keyboard -------------------------------------------------------------------
  let filterEl!: HTMLInputElement;
  const onKey = (e: KeyboardEvent) => {
    document.body.classList.toggle("mod", e.metaKey || e.ctrlKey);
    if (e.type !== "keydown") return;
    const mod = e.metaKey || e.ctrlKey;
    if (mod && !e.altKey && e.key.toLowerCase() === "f") return void (e.preventDefault(), openFind());
    if (mod && !e.altKey && e.key.toLowerCase() === "g" && findOpen())
      return void (e.preventDefault(), goFind(e.shiftKey ? -1 : 1));
    if (e.target === findEl) return; // the find box handles its own keys
    if ((e.target as HTMLElement).tagName === "INPUT") {
      if (e.key === "Escape" || e.key === "Enter") (e.target as HTMLElement).blur();
      return;
    }
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const f = current();
    switch (e.key) {
      case "Escape": if (!findOpen()) return; closeFind(); break;
      case "j": move(1); break;
      case "k": move(-1); break;
      case "d": setHideRemoved((v) => !v); break;
      case "f": setFullFile((v) => !v); break;
      case "w": toggleWrap(); break;
      case "e": {
        const i = hoverLine();
        if (i != null && canExplain(i)) explainLine(i);
        else say("Hover a changed line of code, then press e to explain it");
        break;
      }
      case "E": case "]": setExplainOpen((v) => !v); break;
      case "[": setFilesOpen((v) => !v); break;
      case "c": setHideComments((v) => !v); break;
      case "x": setShowExcluded((v) => !v); break;
      case "=": case "+": setCtx((c) => c + 1); break;
      case "-": setCtx((c) => Math.max(0, c - 1)); break;
      case "o": openLine(firstChange()); break;
      case "r": void refresh(true); break;
      case "v":
        if (f) { const was = isViewed(f); toggleViewed(f); if (!was) move(1); }
        break;
      case "/": e.preventDefault(); filterEl.focus(); filterEl.select(); break;
      default: return;
    }
    e.preventDefault();
  };
  const clearMod = () => document.body.classList.remove("mod");
  window.addEventListener("keydown", onKey);
  window.addEventListener("keyup", onKey);
  window.addEventListener("blur", clearMod);
  onCleanup(() => {
    window.removeEventListener("keydown", onKey);
    window.removeEventListener("keyup", onKey);
    window.removeEventListener("blur", clearMod);
  });

  const counts = createMemo(() => {
    const c = diff()?.counts;
    if (!c) return null;
    const h = hideComments();
    return { a: c.additions - (h ? c.comment_additions : 0), r: c.deletions - (h ? c.comment_deletions : 0) };
  });

  return (
    <div class="app">
      <header>
        <div class="title">
          <span class="brand" title="PURR · Pull Request Review">
            <Paw size={18} />
          </span>
          <span class="repo">{s.repo_name}</span>
          <span class="ref" title={s.uncommitted ? "uncommitted changes (purr -u), untracked files included" : undefined}>
            {s.feature}
          </span>
          <span class="dim">←</span>
          <span class="ref">{s.base}</span>
          <span class="dim mono" title="merge-base">@{short(mergeBase())}</span>
        </div>
        <div class="controls">
          <button classList={{ on: hideComments() }} onClick={() => setHideComments((v) => !v)} title="c">
            Hide comments
          </button>
          <button classList={{ on: hideRemoved() }} onClick={() => setHideRemoved((v) => !v)} title="d">
            Hide removed
          </button>
          <button classList={{ on: wrap() }} onClick={toggleWrap} title="w">
            Wrap
          </button>
          <button classList={{ on: fullFile() }} onClick={() => setFullFile((v) => !v)} title="f">
            Full file
          </button>
          <span class="ctx-ctl" title="+ / -">
            context
            <button onClick={() => setCtx((c) => Math.max(0, c - 1))}>−</button>
            <span class="mono">{ctx()}</span>
            <button onClick={() => setCtx((c) => c + 1)}>+</button>
          </span>
        </div>
      </header>

      <div
        class="body"
        style={{
          "grid-template-columns": `${
            !filesOpen() ? "26px" : filesWidth() ? `clamp(160px, ${filesWidth()}px, 60vw)` : "clamp(200px, 19vw, 300px)"
          } minmax(0, 1fr) ${
            explainOpen() ? "clamp(280px, 28vw, 440px)" : "26px"
          }`,
        }}
      >
        <Show
          when={filesOpen()}
          fallback={
            <div class="rail left">
              <button class="knob" title="Show files ([)" onClick={() => setFilesOpen(true)}>
                ›
              </button>
              <span class="rail-label">Files · {files().length}</span>
            </div>
          }
        >
        <aside class="files-panel">
          <div class="resizer" title="Drag to resize · double-click to reset" onPointerDown={startResize} onDblClick={resetWidth} />
          <div class="summary" title="Totals for the files shown; they follow the filters">
            <div class="sum-row">
              <span>
                {totals().n} file{totals().n === 1 ? "" : "s"}
              </span>
              <span class="mono">
                <span class="a">+{totals().a}</span> <span class="r">−{totals().r}</span>
              </span>
              <button class="knob" title="Hide files ([)" onClick={() => setFilesOpen(false)}>
                ‹
              </button>
            </div>
            <div class="sum-row dim">
              <div class="bar">
                <div style={{ width: `${files().length ? (100 * viewedCount()) / files().length : 0}%` }} />
              </div>
              <span>
                {viewedCount()}/{files().length} viewed
              </span>
            </div>
          </div>
          <div class="filter">
            <input
              ref={filterEl}
              value={excludeText()}
              onInput={(e) => setExcludeText(e.currentTarget.value)}
              placeholder="hide suffixes: _test.go, .spec.ts"
              spellcheck={false}
            />
            <Show when={hiddenCount() > 0}>
              <label>
                <input type="checkbox" checked={showExcluded()} onChange={(e) => setShowExcluded(e.currentTarget.checked)} />
                show {hiddenCount()} hidden file{hiddenCount() === 1 ? "" : "s"}
                <Show when={hiddenTotals()}>
                  {(h) => (
                    <span class="mono">
                      (+{h().a} −{h().r})
                    </span>
                  )}
                </Show>
              </label>
            </Show>
          </div>
          <ul class="files">
            <For each={rows()}>
              {(r) => {
                const indent = { "padding-left": `${10 + r.depth * 14}px` };
                if (r.kind === "dir") {
                  const under = () => filesUnder(r.path);
                  return (
                    <li
                      class="dir"
                      classList={{ viewed: under().every(isViewed) }}
                      style={indent}
                      onClick={() => toggleDir(r.path)}
                      title={r.path}
                    >
                      <span class="chev">{collapsed().has(r.path) ? "▸" : "▾"}</span>
                      <span class="name">{r.name}</span>
                      <Show when={collapsed().has(r.path)}>
                        <span class="dim stat">{under().length}</span>
                      </Show>
                    </li>
                  );
                }
                const f = r.file;
                return (
                  <li
                    data-path={f.path}
                    classList={{ sel: f.path === selected(), viewed: isViewed(f), excluded: isHidden(f) }}
                    style={indent}
                    onClick={() => setSelected(f.path)}
                    title={f.old_path ? `${f.old_path} → ${f.path}` : f.path}
                  >
                    <input
                      type="checkbox"
                      checked={isViewed(f)}
                      onClick={(e) => e.stopPropagation()}
                      onChange={() => toggleViewed(f)}
                    />
                    <span class={`st ${f.status}`}>{f.status}</span>
                    <span class="name">{r.name}</span>
                    <span class="stat mono">
                      <Show when={!f.binary} fallback={<span class="dim">bin</span>}>
                        <span class="a">+{added(f)}</span> <span class="r">−{removed(f)}</span>
                      </Show>
                    </span>
                  </li>
                );
              }}
            </For>
          </ul>
        </aside>
        </Show>

        <main classList={{ wrap: wrap() }}>
          <Show when={current()}>
            {(f) => (
              <div class="filehead">
                <span class={`st ${f().status}`}>{f().status}</span>
                <span class="path mono">
                  <Show when={f().old_path}>
                    <span class="dim">{f().old_path} → </span>
                  </Show>
                  {f().path}
                </span>
                <Show when={counts()}>
                  {(c) => (
                    <span class="stat mono">
                      <span class="a">+{c().a}</span> <span class="r">−{c().r}</span>
                    </span>
                  )}
                </Show>
                <span class="spacer" />
                <button onClick={() => openLine(firstChange())} title="o">Open in editor</button>
                <label class="viewed-toggle">
                  <input type="checkbox" checked={isViewed(f())} onChange={() => toggleViewed(f())} /> Viewed
                </label>
              </div>
            )}
          </Show>
          <Show when={findOpen()}>
            <div class="find">
              <input
                ref={findEl}
                value={findQuery()}
                onInput={(e) => onFindInput(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") e.preventDefault(), goFind(e.shiftKey ? -1 : 1);
                  else if (e.key === "Escape") e.preventDefault(), closeFind();
                }}
                placeholder="Find in file"
                spellcheck={false}
              />
              <span class="find-count mono">
                {findState().total
                  ? `${findState().current + 1}/${findState().total}`
                  : findQuery()
                    ? "no matches"
                    : ""}
                <Show when={findState().hidden > 0}>
                  <span class="dim" title="In collapsed lines: press f for the full file, or expand them">
                    {" "}
                    +{findState().hidden} hidden
                  </span>
                </Show>
              </span>
              <button class="icon" title="Previous (⇧Enter)" onClick={() => goFind(-1)}>↑</button>
              <button class="icon" title="Next (Enter)" onClick={() => goFind(1)}>↓</button>
              <button class="icon" title="Close (Esc)" onClick={closeFind}>✕</button>
            </div>
          </Show>
          {/* Only the code scrolls; the file header above stays put. */}
          <div class="code-scroll" ref={mainEl}>
          <Show when={diffError()}>
            <div class="notice err">{diffError()}</div>
          </Show>
          <Show when={diff()} keyed>
            {(d) =>
              d.binary ? (
                <div class="notice">Binary file not shown.</div>
              ) : d.too_large ? (
                <div class="notice">File is too large to display.</div>
              ) : !d.lines.some((l) => l.kind !== "ctx") ? (
                <div class="notice">No content changes{d.old_path ? " (renamed)" : ""}.</div>
              ) : hideComments() && !d.lines.some((l) => l.kind !== "ctx" && !l.comment) ? (
                <div class="notice">Only comments changed in this file. Press c to show comments.</div>
              ) : (
                <FileView
                  diff={d}
                  ctx={ctx()}
                  hideRemoved={hideRemoved()}
                  hideComments={hideComments()}
                  fullFile={fullFile()}
                  highlight={hoverRange()}
                  onOpen={openLine}
                  canExplain={canExplain}
                  onExplain={explainLine}
                  onLineHover={setHoverLine}
                />
              )
            }
          </Show>
          </div>
        </main>
        <Show
          when={explainOpen()}
          fallback={
            <div class="rail right">
              <button class="knob" title="Show explain panel (])" onClick={() => setExplainOpen(true)}>
                ‹
              </button>
              <span class="rail-label">Explain</span>
            </div>
          }
        >
          <ExplainPanel
            diff={diff()}
            label={s.explain_label}
            onHover={setHoverRange}
            onJump={jumpTo}
            onCollapse={() => setExplainOpen(false)}
          />
        </Show>
      </div>

      <footer>
        <Show
          when={toast()}
          fallback={
            <span class="hints">
              <For each={HINTS}>
                {([keys, label, title]) => (
                  <span class="hint" title={title}>
                    <For each={keys}>{(k) => <kbd>{k}</kbd>}</For> {label}
                  </span>
                )}
              </For>
            </span>
          }
        >
          {(t) => <span classList={{ toast: true, err: t().err }}>{t().msg}</span>}
        </Show>
        <span class="dim mono">{s.editor}</span>
      </footer>
    </div>
  );
}

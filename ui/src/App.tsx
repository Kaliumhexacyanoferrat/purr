import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import FileView from "./FileView";
import ExplainPanel, { requestExplain } from "./ExplainPanel";
import Paw from "./Paw";
import { explainable, sectionAt, type Range } from "./sections";
import { initTheme } from "./highlight";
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
const splitPath = (p: string) => {
  const i = p.lastIndexOf("/");
  return i < 0 ? ["", p] : [p.slice(0, i + 1), p.slice(i + 1)];
};

function Review(props: { s: Session }) {
  const s = props.s;

  // --- file filtering -------------------------------------------------------
  const [excludeText, setExcludeText] = createSignal(s.exclude.join(", "));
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
  const files = createMemo(() => s.files.filter((f) => showExcluded() || !isHidden(f)));
  const hiddenCount = createMemo(() => s.files.filter(isHidden).length);

  // --- view options ---------------------------------------------------------
  const [hideRemoved, setHideRemoved] = createSignal(s.hide_removed);
  const [ctx, setCtx] = createSignal(s.context_lines);
  const [fullFile, setFullFile] = createSignal(false);
  const [wrap, setWrap] = createSignal(s.wrap);
  const [explainOpen, setExplainOpen] = createSignal(s.explain_open);
  const [filesOpen, setFilesOpen] = createSignal(true);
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
  const fileVersion = (f: ChangedFile) => f.new_blob ?? `deleted:${f.old_blob}`;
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
  const hiddenTotals = createMemo(() => (showExcluded() ? null : sum(s.files.filter(isHidden))));

  // --- selection and diff loading ---------------------------------------------
  // The selected file lives in the URL hash so a reload keeps your place.
  const [selected, setSelected] = createSignal<string | null>(decodeURIComponent(location.hash.slice(1)) || null);
  createEffect(() => {
    const fs = files();
    if (!fs.some((f) => f.path === selected())) setSelected(fs[0]?.path ?? null);
  });
  createEffect(() => history.replaceState(null, "", selected() ? `#${encodeURIComponent(selected()!)}` : "#"));
  const current = createMemo(() => s.files.find((f) => f.path === selected()) ?? null);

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
  let mainEl!: HTMLElement;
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

  const move = (delta: number) => {
    const fs = files();
    const i = fs.findIndex((f) => f.path === selected());
    const n = fs[Math.max(0, Math.min(fs.length - 1, i + delta))];
    if (n) {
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
    if (f.status === "D") return say("File was deleted on the feature branch", true);
    invoke<string>("open_in_editor", { path: f.path, line }).then((m) => say(m), (e) => say(String(e), true));
  };
  const firstChange = () => diff()?.lines.find((l) => l.kind !== "ctx")?.new ?? 1;

  // --- keyboard -------------------------------------------------------------------
  let filterEl!: HTMLInputElement;
  const onKey = (e: KeyboardEvent) => {
    document.body.classList.toggle("mod", e.metaKey || e.ctrlKey);
    if (e.type !== "keydown") return;
    if ((e.target as HTMLElement).tagName === "INPUT") {
      if (e.key === "Escape" || e.key === "Enter") (e.target as HTMLElement).blur();
      return;
    }
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const f = current();
    switch (e.key) {
      case "j": move(1); break;
      case "k": move(-1); break;
      case "d": setHideRemoved((v) => !v); break;
      case "f": setFullFile((v) => !v); break;
      case "w": setWrap((v) => !v); break;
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
          <span class="ref">{s.feature}</span>
          <span class="dim">←</span>
          <span class="ref">{s.base}</span>
          <span class="dim mono" title="merge-base">@{short(s.merge_base)}</span>
        </div>
        <div class="controls">
          <button classList={{ on: hideComments() }} onClick={() => setHideComments((v) => !v)} title="c">
            Hide comments
          </button>
          <button classList={{ on: hideRemoved() }} onClick={() => setHideRemoved((v) => !v)} title="d">
            Hide removed
          </button>
          <button classList={{ on: wrap() }} onClick={() => setWrap((v) => !v)} title="w">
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
          "grid-template-columns": `${filesOpen() ? "clamp(220px, 22vw, 340px)" : "26px"} minmax(0, 1fr) ${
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
        <aside>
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
            <For each={files()}>
              {(f) => {
                const [dir, base] = splitPath(f.path);
                return (
                  <li
                    data-path={f.path}
                    classList={{ sel: f.path === selected(), viewed: isViewed(f), excluded: isHidden(f) }}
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
                    <span class="name">
                      <span class="dir">{dir}</span>
                      <span class="base">{base}</span>
                    </span>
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

        <main ref={mainEl} classList={{ wrap: wrap() }}>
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
                  onExplainHover={(i) => setHoverRange(i == null ? null : section(i))}
                  onLineHover={setHoverLine}
                />
              )
            }
          </Show>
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
              <kbd>j</kbd>/<kbd>k</kbd> files · <kbd>v</kbd> viewed · <kbd>d</kbd> removed lines · <kbd>c</kbd> comments · <kbd>f</kbd> full file · <kbd>w</kbd> wrap · <kbd>e</kbd> explain line · <kbd>[</kbd>/<kbd>]</kbd> panels ·{" "}
              <kbd>+</kbd>/<kbd>−</kbd> context · <kbd>/</kbd> filter · <kbd>x</kbd> show hidden · <kbd>o</kbd> or{" "}
              <kbd>Ctrl/⌘</kbd>+click to open in editor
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

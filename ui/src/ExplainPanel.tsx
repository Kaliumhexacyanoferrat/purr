import { createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { createStore, produce } from "solid-js/store";
import { Channel, invoke } from "@tauri-apps/api/core";
import type { FileDiff } from "./types";
import { lineLabel, type Range } from "./sections";

type Result = { status: "loading" | "done" | "error"; text: string; started: number };

// Requested sections per file and their answers, kept for the whole session
// (the backend also caches answers on disk across sessions).
const [requested, setRequested] = createStore<Record<string, Range[]>>({});
const [results, setResults] = createStore<Record<string, Result>>({});
const key = (path: string, r: Range) => `${path}\u0000${r.start}\u0000${r.end}`;

async function run(path: string, r: Range, refresh: boolean) {
  const k = key(path, r);
  setResults(k, { status: "loading", text: "", started: Date.now() });
  const onEvent = new Channel<string>();
  onEvent.onmessage = (chunk) => setResults(k, "text", (t) => t + chunk);
  try {
    const text = await invoke<string>("explain", { path, start: r.start, end: r.end, refresh, onEvent });
    setResults(k, { status: "done", text });
  } catch (e) {
    setResults(k, { status: "error", text: String(e) });
  }
}

/** Add a section to the panel (if new) and explain it. */
export function requestExplain(path: string, r: Range) {
  const list = requested[path] ?? [];
  if (!list.some((x) => x.start === r.start && x.end === r.end)) {
    setRequested(path, [...list, r].sort((a, b) => a.start - b.start));
  }
  const res = results[key(path, r)];
  if (!res || res.status === "error") run(path, r, false);
  queueMicrotask(() =>
    document.getElementById(`ex-${r.start}-${r.end}`)?.scrollIntoView({ block: "nearest", behavior: "smooth" }),
  );
}

/** Drop sections and answers of files whose diff changed: their line ranges no longer apply. */
export function forgetExplains(paths: string[]) {
  const gone = new Set(paths);
  setRequested(produce((s) => gone.forEach((p) => delete s[p])));
  setResults(produce((s) => Object.keys(s).forEach((k) => gone.has(k.split("\u0000")[0]) && delete s[k])));
}

function remove(path: string, r: Range) {
  setRequested(
    produce((s) => {
      s[path] = (s[path] ?? []).filter((x) => !(x.start === r.start && x.end === r.end));
    }),
  );
}

export default function ExplainPanel(props: {
  diff: FileDiff | null;
  label: string;
  onHover: (r: Range | null) => void;
  onJump: (r: Range) => void;
  onCollapse: () => void;
}) {
  const list = () => (props.diff ? requested[props.diff.path] ?? [] : []);
  return (
    <aside class="explain">
      <div class="explain-head">
        <button class="knob" title="Hide explain panel (])" onClick={props.onCollapse}>
          ›
        </button>
        <span>Explain</span>
        <span class="spacer" />
        <span class="dim mono" title="Set provider and model under [explain] in ~/.config/purr/config.toml">
          {props.label}
        </span>
      </div>
      <div class="explain-body">
        <Show
          when={props.diff && list().length}
          fallback={
            <div class="notice">
              Hover a changed line and press <kbd>e</kbd> (or click <kbd>e</kbd>xplain at its right edge) to explain that
              section.
            </div>
          }
        >
          <For each={list()}>
            {(r) => {
              const d = props.diff!;
              const res = () => results[key(d.path, r)];
              // A removed card never gets mouseleave, so clear its highlight on the way out.
              let hovered = false;
              const hover = (on: boolean) => {
                hovered = on;
                props.onHover(on ? r : null);
              };
              onCleanup(() => hovered && props.onHover(null));
              return (
                <section
                  class="card"
                  id={`ex-${r.start}-${r.end}`}
                  onMouseEnter={() => hover(true)}
                  onMouseLeave={() => hover(false)}
                >
                  <div class="card-head">
                    <button class="link mono" onClick={() => props.onJump(r)} title="Scroll to these lines">
                      {lineLabel(d, r)}
                    </button>
                    <Show when={res()?.status === "loading"}>
                      <span class="spinner" />
                      <Elapsed since={res()!.started} writing={!!res()!.text} />
                    </Show>
                    <span class="spacer" />
                    <Show when={res() && res()!.status !== "loading"}>
                      <button class="icon" title="Explain again" onClick={() => run(d.path, r, true)}>
                        ↻
                      </button>
                    </Show>
                    <button class="icon" title="Remove" onClick={() => remove(d.path, r)}>
                      ✕
                    </button>
                  </div>
                  <Show when={res()}>
                    {(x) => (
                      <div classList={{ walk: true, err: x().status === "error" }}>
                        {x().status === "error" ? x().text : walkthrough(x().text)}
                      </div>
                    )}
                  </Show>
                </section>
              );
            }}
          </For>
        </Show>
      </div>
    </aside>
  );
}

/** "thinking… 12s" until text arrives, then "writing… 30s": local models can be silent for a while. */
function Elapsed(props: { since: number; writing: boolean }) {
  const [now, setNow] = createSignal(Date.now());
  const t = setInterval(() => setNow(Date.now()), 1000);
  onCleanup(() => clearInterval(t));
  return (
    <span class="dim elapsed">
      {props.writing ? "writing" : "thinking"}… {Math.round((now() - props.since) / 1000)}s
    </span>
  );
}

/** Render the indented walkthrough: one row per line, indentation kept as a hanging indent. */
function walkthrough(text: string): JSX.Element {
  return text
    .replace(/\t/g, "   ")
    .split("\n")
    .filter((l, i, all) => l.trim() || (i > 0 && i < all.length - 1))
    .map((line) => {
      const body = line.trimStart();
      if (!body) return <div class="w-gap" />;
      const level = (line.length - body.length) / 3;
      const note = /^(Replaces|Removes):/.test(body);
      return (
        <div class="w-line" classList={{ "w-note": note }} style={{ "padding-left": `${level * 1.1 + 1}em` }}>
          {inline(body)}
        </div>
      );
    });
}

function inline(s: string): JSX.Element {
  return s.split(/(`[^`]+`)/g).map((part) =>
    part.length > 1 && part.startsWith("`") && part.endsWith("`") ? <code>{part.slice(1, -1)}</code> : part,
  );
}

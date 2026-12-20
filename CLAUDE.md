# purr

A local, single-player PR review desktop app: `purr [base] [feature]`. A Rust core (Tauri v2) does git and diffing, and a SolidJS UI renders the diff. There are deliberately no social features (comments, approvals, accounts).

## Commands

```
make test     # cargo test + tsc --noEmit. Run before calling work done
make build    # UI build + release binary with the UI embedded → target/release/purr
make install  # same, installed to ~/.cargo/bin/purr
make release  # scripts/release.sh: bump patch (BUMP=minor|major|1.2.3) in Cargo.toml, tauri.conf.json, Cargo.lock; commit, tag, push → release.yml builds every OS
make dev REPO=<repo> ARGS="<base> <feature>"   # Vite hot reload + cargo run
purr                                           # checked-out branch vs main (or master)
purr --explain <file>                          # run the explain prompt in the terminal (real provider)
purr <base> <feature> -C <repo> --json         # inspect backend output without a window
```

Use **bun** for the UI (not npm or yarn). Use `cargo` from the workspace root.

## Layout

- `src-tauri/src/main.rs`: CLI (clap), `Session`, Tauri commands (`get_session`, `get_file_diff`, `open_in_editor`)
- `src-tauri/src/detach.rs`: GUI mode re-runs purr as a child in its own session (`setsid`). The child keeps the terminal's stderr through `prepare`, so errors still print and exit 1, then writes `ok` to a pipe and moves its stdio to /dev/null, and the parent exits 0. Skipped for `--json`, `--explain`, `--foreground` and debug builds (`make dev`)
- `src-tauri/src/dock.rs`: macOS only. Sets the Dock icon at startup from the embedded `icons/icon.icns`, since macOS takes it only from app bundles and purr ships as a bare binary
- `src-tauri/src/git.rs`: all git access, by shelling out to the `git` CLI
- `src-tauri/src/diff.rs`: merged full-file diff (`similar`, patience)
- `src-tauri/src/editor.rs`: editor template (`{file}`, `{line}`) and launch
- `src-tauri/src/comments.rs`: whole-line comment detection per language
- `src-tauri/src/explain.rs`: explain providers, prompt filling, disk cache (`~/.cache/purr/explain`)
- `src-tauri/prompts/explain.md` and `explain-short.md`: **the only places explain prompts live** (compiled in with `include_str!`). Don't put prompt text in Rust or TS. `prompt = "full"` (default) or `"short"` picks one, and `prompt_file` overrides both. Keep the full prompt as the default for every provider: on a thinking model (measured with a local Ollama model), the short prompt used its whole 1,500-token budget on hidden thinking, while the full prompt finished in about 100 s. Short suits non-thinking local models. Both share the output format and placeholders (kept at the end), and any format change must go into both.
- `src-tauri/src/config.rs`: `~/.config/purr/config.toml`. Keep `purr.example.toml` in sync with it
- `ui/src/App.tsx`: layout, file list, suffix filter, keys, viewed state
- `ui/src/tree.ts`: folder tree for the file list (folders first, single-child folders merged). `files()` is sorted in tree order so `j`/`k` follow the list as shown
- `ui/src/FileView.tsx`: diff rows, context expansion, ctrl+click
- `ui/src/ExplainPanel.tsx`: explain panel (one card per block, streaming)
- `ui/src/search.ts`: find in file (`⌘F`). Matches the `.code` text of rendered rows and paints them with the CSS Custom Highlight API (`::highlight(find)`, `find-current`), so row DOM is never modified. A `MutationObserver` on the code scroller recomputes when rows re-render (file switch, expansion, Shiki tokens arriving). Matches in collapsed lines are only counted
- `ui/src/highlight.ts`: Shiki
- `ui/src/scope.ts`: scope breadcrumb at the right of each gap bar (`routes.get › forEach`, `.` at top level). Found by indentation (each less-indented line above opens an enclosing block), with a short name taken from each heading line. It names the code below the gap, or the hidden lines when nothing follows
- `ui/src/mock.ts`: browser-only mode fed from `ui/public/mock.json`

## Design rules (product decisions, don't regress them)

- **Diff range is `merge-base(base, feature)..feature`**, the same as GitHub's three-dot diff.
- **The terminal comes back once the window opens** (`detach.rs`). Startup errors must still reach the terminal with exit 1.
- **Running bare `purr` must just work.** The feature branch defaults to the checked-out branch (HEAD if detached). The base defaults to config `base`, else `main`, else `master`. Arguments are `[base] [feature]` (base first), so `purr develop` reviews the checked-out branch against `develop`. Being on the base branch itself is an error with a hint. Only committed content is reviewed, except in uncommitted mode (below).
- **Uncommitted mode (`-u`, `--uncommitted`, alias `--untracked`)** reviews the working tree: `Git::worktree_tree` runs `git add -A` + `write-tree` on a temporary copy of the index (`GIT_INDEX_FILE`), so the user's index and files are never touched, untracked files are included and ignored ones are not. The tree id becomes `feature_sha`, and everything downstream (diff, blobs, viewed marks) works unchanged. Base defaults to `HEAD` (not config `base`); an explicit base diffs from `merge-base(base, HEAD)`. A feature argument is an error. Refresh re-snapshots the tree, so it follows edits too. The editor always opens the user's checkout.
- **No green/red in the diff body.** That means no overlay, no `+`/`−` glyphs and no gutter bars. Added lines are untinted and removed lines are faded (opacity). Where hidden removed lines were, a neutral dashed hairline is shown. The only colour cue is the line *number* of a removed line, which is red. Added lines' numbers look like any other line number (tried green, then darker; both felt noisy). The code text and backgrounds stay neutral. Otherwise green and red appear only in the line counts. Unchanged context lines (`.ln.ctx`) get a faint gray tint (`color-mix` of `--code-fg`) so the changes stand out.
- **Appearance:** `appearance = dark | light | auto` in the config. The light palette lives in `:root[data-mode="light"]` in `styles.css`. Every new colour must be a CSS variable defined in both modes. Shiki tokens are coloured for one theme, so in auto mode an OS switch reloads the page.
- **The backend sends every line of both file versions** (`Line { kind, old, new, text }`). Context expansion, full-file view and hide-removed are pure UI state and need no round trip. Don't switch to sending only hunks.
- **Highlight whole files, not fragments.** Tokenize the full old and full new text, then map tokens back by line number, so the tokenizer state stays correct.
- **The editor must open files at the reviewed content.** If HEAD isn't the feature commit, open from the review worktree (`~/.cache/purr/worktrees`). Never check out or modify the user's own working tree.
- **Viewed marks are per change, not per content:** keyed by path → `old_blob..new_blob` (localStorage `purr:viewed:<repo_root>`), so they clear when new commits change a file and also when the comparison changes (another base, or a reviewed branch merged into its parent and now diffed against main).
- The header totals (files, +lines, −lines) are summed from the files shown, so they follow the filter. Hidden files are summed separately. Counts come from PURR's own diff (`FileDiff.counts`).
- **Comments:** `Line.comment` marks whole-line comments. The heuristic is per language and only tracks block comments opened at the start of a line. Code with a trailing comment counts as code. Hide comments (`c`) is part of the filter logic: it hides comment lines, removes them from all counts, and hides files whose only changes are comments. Context around changes counts only visible lines.
- **Explain is a cheap, single-shot task, not a chat.** It's triggered per section with `e` on the hovered line, or by clicking the `[e]xplain` hint that appears at the right edge of a hovered explainable line (a zero-width sticky anchor, so it overlays the code without reflow and stays in view when lines don't wrap). The section highlight (`.ln.hl`) shows only while hovering an explanation card, never while hovering lines. The panel shows only the sections requested (the `E` / Explain button toggles it) and never explains a whole file automatically. Section rule (`ui/src/sections.ts`): a block (`FileDiff.hunks`) of ≤ `section_lines` changed code lines is explained whole; bigger blocks are explained from the hovered line, pulled back through less-indented headings within the budget. Blank and comment lines don't count. The section plus `context_lines` goes to a provider command on stdin, run in the temp dir (not the repo). The backend takes any line range (`explain(path, start, end)`).
- **Explain output is a structured, indented walkthrough** (one plain-English line per statement, nesting mirrors the code, "Replaces:"/"Removes:" for removed code), never prose. The worked examples in `prompts/explain.md` drive the format more than the rules do. After changing the prompt, check real output with `purr --explain <file>` on a Python and a Rust change, and watch for meta-commentary and descriptions of unchanged context. Never explain comments: all comment lines (changed or context) are dropped from the snippet and don't count towards `context_lines` or the section size, and changes outside the block are sent as plain context. Claude goes through the `claude -p` CLI (no API key; never read or reuse Claude Code's credentials). Ollama goes through the HTTP API of a server the user runs (`/api/generate`, streaming). purr must never start or spawn Ollama. Requests to it are serialized (`OLLAMA_LOCK`), `think` is false by default, and `num_predict` caps output. Some models think silently even with think=false, and that counts against the cap, so a cap hit with no text gets its own error. Don't set `num_ctx` unless configured: a different value makes Ollama reload the shared model.
- **Refresh follows new commits, not the working tree** (except in uncommitted mode). On window focus (and `r`) the UI calls `refresh`, which re-resolves the base and feature refs and, if either moved, swaps in a new `Review` (`App.review` is an `RwLock<Arc<Review>>`; commands take a snapshot with `app.review()`). The UI reloads only files whose blobs changed, drops their explain sections (`forgetExplains`), keeps the scroll position by line number, and rebuilds tree rows whose file object changed.
- All diffs are computed at startup (one `git cat-file --batch` call, parallel diffing) and kept in memory. Line counts come from PURR's own diff, so they always match the view.
- File filters match by **suffix**. The CLI `-x` flag adds to the config `exclude` list. Filtering happens in the UI only. The filter box is remembered per repo (localStorage `purr:filter:<repo_root>`); once saved it replaces config `exclude`, and `Session.cli_exclude` (this run's `-x`) is added on top without being saved unless edited.
- View toggles (hide removed, wrap, full file, context) each have a config default, a CLI override where useful, and a key. Wrapping is on by default (`main.wrap`).
- Keep the app keyboard-first. Every new action gets a key, plus a hint in the footer and in the README keys table. Exception: `e` (explain) is hinted at the hovered line instead of the footer. Footer hints live in `HINTS` in `App.tsx`: keys, a one- or two-word label, and the full description as a tooltip. Hints that don't fit wrap out of sight (`.hints` is one fixed-height wrapping row), so put the most useful first.

## Rust conventions

- Do git work through `Git` in `git.rs`, using plumbing commands with `-z` output and `--no-ext-diff`, so user config can't change parsing. Don't add libgit2 or gitoxide without a reason.
- Errors: `anyhow` internally, with `.context(...)` messages a user can act on. Tauri commands return `Result<_, String>` built with `format!("{e:#}")`.
- **Tauri commands that do I/O must be `async` and use `spawn_blocking`.** Sync commands run on the main thread and freeze the UI.
- Validate every path that comes from the UI against `session.files` (see `App::file`) before touching the filesystem.
- Before printing a CLI error, check it with `purr ... ; echo $?` (errors exit 1 with a `purr:` prefix).
- Tests: unit tests next to the code, and git behaviour tests against a temp repo (see `git.rs`). Add a test with each parser or diff change.

## UI conventions

- **Solid 1.x, not 2.x.** Bun may try to install `solid-js@2`. Keep it pinned to `^1.9`.
- `FileView` is remounted per file (`<Show when={diff()} keyed>`), and its row cache relies on that. Keep it keyed.
- Row objects are cached so `<For>` reuses DOM nodes. Don't create new line-row objects on every layout pass.
- CSS class names are global. Line kinds use `.ln.ctx`, `.ln.add` and `.ln.del`, so don't reuse `ctx`, `add` or `del` for other components (a `.ctx` header class once broke line alignment).
- On macOS, ctrl+click arrives as `contextmenu`, not `mousedown`. Keep both handlers in `FileView`.
- Layout: the top bar holds the paw mark, the branch refs and the view toggles, and wraps to a second row on narrow windows. The file list and explain panel each collapse with a knob in their own header (`[` / `]`) to a 26px rail with a knob to reopen. There is no top-bar Explain button. The file header and the explain header share `--head-h` so their bottom borders line up. The explain header shows provider and model only, not which prompt is in use (`purr --explain` prints that). Totals, hidden-file counts and viewed progress live in the sidebar summary. The file list width can be dragged (`.resizer`, stored in localStorage as `purr:files-width`, double-click resets). Grid columns use `minmax(0, …)`/`clamp()` so wide content never widens the window. Check UI changes at about 760px wide as well as full width.
- **Keep the reader's place when the code column changes width** (panel open/close, sidebar drag, window resize, wrap toggle): WebKit has no CSS scroll anchoring, so `App.tsx` remembers the hovered line (else the top visible one) and its offset, and a `ResizeObserver` on the code scroller scrolls it back before paint. Only `.code-scroll` (`mainEl`) scrolls; the file header sits above it in `main`, so the scrollbar never runs beside the header. Don't re-capture while a width change is pending: the layout shift moves a different line under the cursor.
- **No per-row `position: sticky`.** WebKit tracks every sticky box while scrolling: one explain anchor per changed line made a 5,000-line file scroll at ~5 fps. The explain hint is rendered only in the hovered row (`createSelector`), and gap bars are sticky only after scrolling sideways (`.code-scroll.hscrolled`). Chrome doesn't show this, so measure scroll performance in WebKit (a small WKWebView harness running a `scrollTop` + `requestAnimationFrame` loop works).
- No macOS rubber-band bounce: `html, body` have `overflow: hidden; overscroll-behavior: none`, and the panel scrollers (`.code-scroll`, `.files`, `.explain-body`) have `overscroll-behavior: contain`. A new scrolling panel needs the same.
- Colours come from CSS variables in `styles.css`. The code area takes `--code-bg` and `--code-fg` from the active Shiki theme (`dark_theme` or `light_theme`). Check UI changes in both modes. In the mock, set `session.appearance` to `"light"`.

## Verifying UI changes

The window can't be screenshotted without screen recording permission. Check UI changes in a browser:

```
target/release/purr -C <repo> <base> <feature> --json > ui/public/mock.json
cd ui && bun run dev &
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new --window-size=1300,820 \
  --virtual-time-budget=4000 --screenshot=<scratch>/ui.png "http://localhost:5173/#src%2Fmain.rs"
```

The URL hash selects a file. Afterwards, stop the Vite process you started and delete `ui/public/mock.json` (it is gitignored).

## Branding

The paw (`ui/src/Paw.tsx`, `assets/paw.svg`, `ui/public/paw.svg`) is PURR's mark, in bean pink `#F28FAA`. The app icon is a playful white kitty paw reaching in from the bottom-right, with a grey outline (`#8C8682`) and pink beans (`#F7A6BA`), on a white tile. `src-tauri/icons/` is rendered from `assets/app-icon.svg` with headless Chrome (`--default-background-color=00000000`). After changing the SVG, re-render it at 1024 px and run `ui/node_modules/.bin/tauri icon <png> -o src-tauri/icons`. Then delete the generated `android/`, `ios/` and `Square*`/`StoreLogo` files; only the desktop icons are used. macOS shows a Dock icon only for app bundles, so `src-tauri/src/dock.rs` sets it at startup from the embedded `icon.icns`; there is no `.app` install.

## Environment gotchas

- For in-place edits use `sed -i.bak ... && rm *.bak`, which works with both BSD and GNU sed, or Python.
- Build demo repos for testing in the scratchpad, never inside this repo.

# 🐾 purr: purrfectly local code review for any branch

A fast, local, single-player PR review tool. No comments, no social features: just reading code well. Purrs along on your machine. 🐈

![purr reviewing a branch, with a plain-English walkthrough of the hovered section in the Explain panel](assets/screenshots/explain-light.png)

![purr in dark mode with removed lines hidden: dashed hairlines mark where code was removed](assets/screenshots/hide-removed-dark.png)

## 😺 Why purr

⌨️ **Launch it from your terminal, in the branch you're working on.**
Type `purr`. It reviews your checked-out branch against `main`: no browser tab, no pushing first, no waiting for a PR page to load.

🧹 **Hide the AI-generated jank and review the logic that matters.**
One key hides comments, and a suffix filter hides tests, snapshots and lockfiles. Files whose only changes are comments drop out of the list, and the line counts shrink to the code you actually need to read.

🗣️ **Review code in languages you don't fully understand.**
Hover a changed line and press `e` for a structured, plain-English walkthrough of that section, written for a programmer who doesn't know the language. It runs on your own Claude Code login (no API key) or fully offline on a local Ollama model.

🔍 **See as much or as little context as you need, and jump to your editor.**
Expand any collapsed section, change the context size with `+`/`−`, or switch to the full file. Ctrl/⌘+click any line to open it in your favourite editor at that line.

## Install

Download a build for your platform from the [releases page](https://github.com/tautvilas/purr/releases/latest) and put `purr` (`purr.exe` on Windows) on your `PATH`.

- **macOS:** `purr-…-macos-aarch64` (Apple silicon) or `-macos-x86_64` (Intel). The builds aren't signed, so clear the quarantine flag once: `xattr -d com.apple.quarantine purr`. For the Dock icon, use the `.app.zip` the same way as `make install-mac`: put `purr.app` in `/Applications` and make `purr` a launcher for `purr.app/Contents/MacOS/purr`.
- **Linux:** the `.deb` installs the WebKitGTK it needs. The plain binary needs `libwebkit2gtk-4.1` installed. The `.AppImage` is self-contained.
- **Windows:** needs WebView2, which comes with Windows 10 and 11. The terminal stays busy until the window closes.

To build from source instead, see [Building](#building).

## Usage

```
purr                                 # review the checked-out branch against main
purr develop                         # review the checked-out branch against develop
purr -u                              # review uncommitted changes (untracked files included) against HEAD
purr -u main                         # the branch's commits plus uncommitted changes, against main
purr [base-branch] [feature-branch] [-x _test.go,.snap] [-U 5] [--hide-removed] [--no-wrap] [--foreground] [-C repo]
```

`--json` prints the session and all diffs instead of opening a window, for scripts and AI tooling.

The terminal comes straight back once the window opens; errors are still printed there. Pass `--foreground` to keep the window attached (debug builds always stay attached).

The base branch is the one the feature will be merged into. Without a feature branch, the checked-out branch is reviewed; without a base, it is `base` from the config, else `main`, else `master`. Run it from anywhere inside the repo.

The diff runs from the merge-base of the two branches to the feature branch, like GitHub's "Files changed" tab.

`-u` / `--uncommitted` (alias `--untracked`) reviews the working tree instead of a commit: staged and unstaged edits plus untracked files, minus anything `.gitignore`d. It compares against HEAD, or against the merge-base with a base branch you name. purr never touches your index; it snapshots the files through a temporary copy of it. Refresh (window focus or `r`) picks up new edits as well as new commits.

## Features

- **No green/red over your code.** No overlay, glyphs or gutter bars: unchanged context lines get a faint gray tint, added lines are plain, removed lines are faded, and only removed lines' numbers are red. Hide removed lines entirely with `d`; a dashed hairline marks where they were.
- **Context on demand.** Each collapsed section shows how many unmodified lines it hides and where the code below it lives (`routes.get › forEach`). Expand it 20 lines at a time with the `↓` / `↑` next to the line numbers, or all at once; `+`/`−` changes context everywhere and `f` shows the whole file. Both file versions are already loaded, so it's instant.
- **Explain.** Hover a changed line and press `e` for a structured, indented plain-English walkthrough of that section, written for a programmer who doesn't know the language. A block of up to 10 changed lines is explained whole; bigger blocks from the hovered line, pulled back to its enclosing `def` / `for` / `if`. Comments are never sent. It runs on your installed Claude Code (`claude -p --model haiku`, no API key), a local Ollama model, or any command, and answers are cached on disk. `purr --explain <file>` does a whole file in the terminal.
- **Hide comments** (`c`). Whole-line comments (detected per language) leave the view and the line counts, and files whose only changes are comments drop out of the list.
- **Filter files by suffix** (tests, snapshots, lockfiles) from the config, `-x`, or the sidebar box, remembered per repository. Totals follow the filters, and `x` shows what's hidden.
- **Follows new commits.** When the window regains focus (or on `r`), purr reloads only the files that changed and keeps your place.
- **Viewed marks per change** (`v`): a file becomes unviewed when its diff changes, through new commits or a different base.
- **Opens your editor at the reviewed code** (`o` or Ctrl/⌘+click). If the feature branch isn't checked out, it opens a worktree at the feature commit, so line numbers always match.
- **Find in file** (`⌘F`), counting matches in collapsed lines too.

## Keys

| key | action |
|---|---|
| `j` / `k` | next / previous file |
| `v` | toggle viewed (and advance) |
| `d` | hide / show removed lines |
| `c` | hide / show comments |
| `e` | explain the section at the hovered line |
| `[` / `]` | collapse / expand the file list / explain panel (or use their ‹ › knobs) |
| `f` | full file |
| `w` | line wrapping (on by default; `wrap = false` in config or `--no-wrap`) |
| `+` / `-` | more / less context |
| `/` | edit the suffix filter |
| `x` | show hidden files |
| `o`, Ctrl/⌘+click | open in editor |
| `⌘F` / `Ctrl+F` | find in file (`Enter` / `⇧Enter` or `⌘G` / `⇧⌘G` next / previous, `Esc` closes) |
| `r` | refresh now (also automatic when the window regains focus) |

## Config

`~/.config/purr/config.toml`. See [`purr.example.toml`](purr.example.toml) for every option, including `appearance = "dark" | "light" | "auto"` and the editor command.

On Windows, `~` is `%USERPROFILE%` unless `HOME` is set, so the config lives in `%USERPROFILE%\.config\purr\config.toml` and the caches in `%USERPROFILE%\.cache\purr`.

### Explain

```toml
[explain]
provider = "ollama"                 # or "claude" (default) / "command"
model = "qwen2.5-coder:7b"     # claude default: haiku
timeout_secs = 300                  # local models are slow; the default is 120
```

With `provider = "ollama"`, purr connects to an Ollama server you run yourself (the Ollama app, or `ollama serve`) at `http://127.0.0.1:11434`. It never starts Ollama, sends one request at a time, and keeps thinking off. Answers stream into the card, and a timer shows "thinking…" / "writing…" while you wait. See `purr.example.toml` for `max_tokens`, `num_ctx`, `keep_alive` and `url`.

There are two built-in prompts:
- [`explain.md`](src-tauri/prompts/explain.md) (`prompt = "full"`, the default): detailed rules and two worked examples.
- [`explain-short.md`](src-tauri/prompts/explain-short.md) (`prompt = "short"`): the same output format in about a third of the tokens, for small non-thinking local models. Thinking models tend to deliberate longer on the short prompt, so for them the full prompt is faster.

To customise one, run `purr --print-explain-prompt short > ~/.config/purr/explain.md` (or `full`), edit it, and set `prompt_file = "explain.md"` under `[explain]`. Edits apply on the next explanation, without a restart. Use the ↻ button to regenerate a cached answer.

## Building

Requires Rust, Bun and git.

On macOS, install it as an app so the Dock shows its icon:

```
make install-mac    # builds purr.app → /Applications, launcher → ~/.local/bin/purr
```

You keep running `purr` from a terminal inside a repo. The launcher starts the binary inside `purr.app`, so macOS shows it as the app, with its icon. Override the locations with `make install-mac APP_DIR=~/Applications BIN_DIR=/usr/local/bin`. Opening `purr.app` from Finder does nothing useful, because it needs a repo to start in.

Other platforms, or a plain binary without an app bundle:

```
make install                                   # builds UI + installs ~/.cargo/bin/purr
make dev REPO=~/code/project ARGS="main my-branch"   # hot-reloading UI
make test
```

Releases are built by GitHub Actions: pushing a tag like `v0.2.0` builds every platform and publishes a GitHub release with the binaries attached, stamped with the tag's version. CI runs the tests on every pull request and on `main`.

To work on the UI in a plain browser, without Tauri, dump a session and run Vite:

```
purr main my-branch --json > ui/public/mock.json && cd ui && bun run dev   # open localhost:5173
```

## Layout

```
src-tauri/src/
  main.rs     CLI, Tauri commands
  detach.rs   GUI mode hands the terminal back once the window opens
  git.rs      git plumbing (changed files, blobs, merge-base, review worktree)
  diff.rs     merged full-file diff (similar, patience)
  editor.rs   editor command templating + launch
  comments.rs whole-line comment detection per language
  explain.rs  explain providers (claude / ollama / command), disk cache
  config.rs   ~/.config/purr/config.toml
src-tauri/prompts/   the explain prompts (explain.md, explain-short.md)
ui/src/
  App.tsx     layout, file list, filters, keys, viewed state
  tree.ts     folder tree for the file list
  FileView.tsx  diff rendering, context expansion, ctrl+click
  scope.ts    scope breadcrumb on collapsed sections
  search.ts   find in file
  ExplainPanel.tsx  right-hand explain panel
  Paw.tsx       the paw mark (also assets/paw.svg, assets/app-icon.svg → src-tauri/icons/icon.png)
  highlight.ts  Shiki syntax highlighting (whole-file, both sides)
```

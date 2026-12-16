mod comments;
mod config;
mod diff;
mod editor;
mod explain;
mod git;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{Manager, State};

use config::{Config, OpenIn};
use diff::FileDiff;
use git::{ChangedFile, Git};

#[derive(Parser, Debug)]
#[command(name = "purr", version, about = "PR review for the AI age")]
struct Cli {
    /// Branch to compare against (the merge target); the diff starts at the
    /// merge-base of the two [default: `base` from config, else main, else master]
    base: Option<String>,
    /// Branch (or any revision) under review [default: the checked-out branch]
    feature: Option<String>,
    /// Hide files whose path ends with SUFFIX (repeatable or comma separated)
    #[arg(short = 'x', long = "exclude", value_name = "SUFFIX", value_delimiter = ',')]
    exclude: Vec<String>,
    /// Lines of context shown around each change
    #[arg(short = 'U', long = "context", value_name = "N")]
    context: Option<usize>,
    /// Start with removed lines hidden
    #[arg(long)]
    hide_removed: bool,
    /// Start with line wrapping off
    #[arg(long)]
    no_wrap: bool,
    /// Run as if purr was started in DIR
    #[arg(short = 'C', value_name = "DIR")]
    repo: Option<PathBuf>,
    /// Print the review data as JSON instead of opening a window
    #[arg(long)]
    json: bool,
    /// Explain the changes in FILE in the terminal instead of opening a window
    #[arg(long, value_name = "FILE")]
    explain: Option<String>,
    /// Print a built-in explain prompt, a starting point for prompt_file:
    /// "full", "short", or (no value) the one your config uses
    #[arg(long, value_name = "VARIANT", num_args = 0..=1, default_missing_value = "configured")]
    print_explain_prompt: Option<String>,
}

#[derive(Serialize, Clone)]
struct Session {
    repo_root: String,
    repo_name: String,
    feature: String,
    base: String,
    feature_sha: String,
    base_sha: String,
    merge_base: String,
    files: Vec<ChangedFile>,
    exclude: Vec<String>,
    context_lines: usize,
    hide_removed: bool,
    wrap: bool,
    hide_comments: bool,
    appearance: config::Appearance,
    dark_theme: String,
    light_theme: String,
    editor: String,
    /// e.g. "claude · haiku"
    explain_label: String,
    explain_open: bool,
    explain_section_lines: usize,
}

struct App {
    git: Git,
    config: Config,
    session: Session,
    /// Every file's diff, computed up front.
    diffs: HashMap<String, FileDiff>,
}

type AppState = Arc<App>;

impl App {
    fn file(&self, path: &str) -> anyhow::Result<&ChangedFile> {
        self.session
            .files
            .iter()
            .find(|f| f.path == path)
            .with_context(|| format!("{path} is not part of this diff"))
    }

    fn diff(&self, path: &str) -> anyhow::Result<&FileDiff> {
        self.diffs.get(path).with_context(|| format!("{path} is not part of this diff"))
    }
}

#[tauri::command]
fn get_session(state: State<'_, AppState>) -> Session {
    state.session.clone()
}

#[tauri::command]
async fn get_file_diff(state: State<'_, AppState>, path: String) -> Result<FileDiff, String> {
    let app = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || app.diff(&path).cloned())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

/// Explain the section `start..=end` (indexes into the file's diff lines).
/// Cached answers return at once; otherwise the answer streams through
/// `on_event` as it is generated.
#[tauri::command]
async fn explain(
    state: State<'_, AppState>,
    path: String,
    start: usize,
    end: usize,
    refresh: bool,
    on_event: Channel<String>,
) -> Result<String, String> {
    let app = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<String> {
        let cfg = &app.config.explain;
        let diff = app.diff(&path)?;
        if start > end || end >= diff.lines.len() {
            anyhow::bail!("lines {start}..{end} are outside {path}");
        }
        // Read the template on every call, so prompt edits apply without a restart.
        let prompt = explain::prompt(&explain::template(cfg)?, cfg, diff, start, end);
        if !refresh {
            if let Some(answer) = explain::cached(cfg, &prompt) {
                return Ok(answer);
            }
        }
        let answer = explain::ask(cfg, &prompt, |chunk| {
            let _ = on_event.send(chunk.to_string());
        })?;
        explain::store(cfg, &prompt, &answer);
        Ok(answer)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn open_in_editor(state: State<'_, AppState>, path: String, line: u32) -> Result<String, String> {
    let app = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<String> {
        app.file(&path)?;
        let sha = &app.session.feature_sha;
        let checked_out = app.git.head().as_deref() == Some(sha.as_str());
        let use_worktree = match app.config.open_in {
            OpenIn::Checkout => false,
            OpenIn::Worktree => true,
            OpenIn::Auto => !checked_out,
        };
        let (dir, place) = if use_worktree {
            (app.git.ensure_worktree(sha)?, "review worktree (feature branch is not checked out)")
        } else {
            (app.git.root.clone(), "your checkout")
        };
        editor::open(&app.config.editor, &dir.join(&path), line.max(1), &dir)?;
        Ok(format!("Opened {path}:{line} in {place}"))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

/// Read every changed file in one git call and diff them in parallel. Fills
/// in each file's line counts from the result.
fn compute_diffs(git: &Git, files: &mut [ChangedFile]) -> anyhow::Result<HashMap<String, FileDiff>> {
    let blobs = git.blobs(files.iter().flat_map(diff::blob_ids))?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let chunk = files.len().div_ceil(threads).max(1);
    let diffs: Vec<FileDiff> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                let blobs = &blobs;
                s.spawn(move || {
                    part.iter()
                        .map(|f| {
                            let old = diff::side(blobs, f.old_blob.as_deref(), &f.old_mode);
                            let new = diff::side(blobs, f.new_blob.as_deref(), &f.new_mode);
                            diff::build(f, &old, &new)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    for (f, d) in files.iter_mut().zip(&diffs) {
        f.binary = d.binary;
        if !d.binary && !d.too_large {
            f.additions = Some(d.counts.additions);
            f.deletions = Some(d.counts.deletions);
            f.comment_additions = Some(d.counts.comment_additions);
            f.comment_deletions = Some(d.counts.comment_deletions);
        }
    }
    Ok(diffs.into_iter().map(|d| (d.path.clone(), d)).collect())
}

fn prepare(cli: &Cli) -> anyhow::Result<App> {
    if let Some(dir) = &cli.repo {
        std::env::set_current_dir(dir).with_context(|| format!("cannot enter {}", dir.display()))?;
    }
    let config = config::load()?;
    let git = Git::discover()?;
    let feature = match &cli.feature {
        Some(f) => f.clone(),
        None => git.current_branch().unwrap_or_else(|| "HEAD".into()),
    };
    let base = match cli.base.clone().or_else(|| config.base.clone()) {
        Some(b) => b,
        None => ["main", "master"]
            .into_iter()
            .find(|b| git.rev_parse(b).is_ok())
            .context("no `main` or `master` branch; pass the base branch: purr <base> [feature]")?
            .to_string(),
    };
    let feature_sha = git.rev_parse(&feature)?;
    let base_sha = git.rev_parse(&base)?;
    if feature_sha == base_sha && cli.feature.is_none() {
        anyhow::bail!("you are on {base} itself; check out a feature branch or run: purr <base> <feature>");
    }
    let merge_base = git.merge_base(&base_sha, &feature_sha)?;
    let mut files = git.changed_files(&merge_base, &feature_sha)?;
    let diffs = compute_diffs(&git, &mut files)?;

    let mut exclude = config.exclude.clone();
    for x in cli.exclude.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !exclude.iter().any(|e| e == x) {
            exclude.push(x.to_string());
        }
    }

    let session = Session {
        repo_root: git.root.to_string_lossy().into_owned(),
        repo_name: git.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        feature,
        base,
        feature_sha,
        base_sha,
        merge_base,
        files,
        exclude,
        context_lines: cli.context.unwrap_or(config.context_lines),
        hide_removed: cli.hide_removed || config.hide_removed,
        wrap: config.wrap && !cli.no_wrap,
        hide_comments: config.hide_comments,
        appearance: config.appearance,
        dark_theme: config.dark_theme.clone(),
        light_theme: config.light_theme.clone(),
        editor: config.editor.clone(),
        explain_label: explain::label(&config.explain),
        explain_open: config.explain.open,
        explain_section_lines: config.explain.section_lines.max(1),
    };
    Ok(App { git, config, session, diffs })
}

fn explain_in_terminal(app: &App, path: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let cfg = &app.config.explain;
    let diff = app.diff(path)?;
    let template = explain::template(cfg)?;
    let sections = explain::sections(diff, cfg.section_lines);
    eprintln!("{} · {} section(s) · {}", path, sections.len(), explain::label(cfg));
    for (start, end) in sections {
        let line = |i: usize| diff.lines[i].new.or(diff.lines[i].old).unwrap_or(0);
        println!("\n## Lines {}–{}\n", line(start), line(end));
        let prompt = explain::prompt(&template, cfg, diff, start, end);
        match explain::cached(cfg, &prompt) {
            Some(answer) => println!("{answer}"),
            None => {
                let mut streamed = String::new();
                let answer = explain::ask(cfg, &prompt, |chunk| {
                    print!("{chunk}");
                    streamed.push_str(chunk);
                    let _ = std::io::stdout().flush();
                })?;
                // The final answer can carry a note the stream didn't (e.g. cut off at max_tokens).
                print!("{}", answer.strip_prefix(streamed.trim()).unwrap_or(""));
                explain::store(cfg, &prompt, &answer);
                println!();
            }
        }
    }
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    if let Some(which) = &cli.print_explain_prompt {
        let v = match which.as_str() {
            "full" => config::PromptVariant::Full,
            "short" => config::PromptVariant::Short,
            "configured" => match config::load() {
                Ok(c) => explain::variant(&c.explain),
                Err(e) => {
                    eprintln!("purr: {e:#}");
                    std::process::exit(1);
                }
            },
            other => {
                eprintln!("purr: unknown prompt variant '{other}' (use full or short)");
                std::process::exit(1);
            }
        };
        print!("{}", explain::builtin(v));
        return;
    }
    let app = match prepare(&cli) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("purr: {e:#}");
            std::process::exit(1);
        }
    };

    if let Some(path) = &cli.explain {
        if let Err(e) = explain_in_terminal(&app, path) {
            eprintln!("purr: {e:#}");
            std::process::exit(1);
        }
        return;
    }

    if cli.json {
        let diffs: Vec<_> = app.session.files.iter().filter_map(|f| app.diffs.get(&f.path)).collect();
        let out = serde_json::json!({ "session": app.session, "diffs": diffs });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return;
    }

    if app.session.files.is_empty() {
        eprintln!("purr: no changes between {} and {}", app.session.base, app.session.feature);
        return;
    }

    let s = &app.session;
    let title = format!("purr · {} ← {} · {}", s.feature, s.base, s.repo_name);
    tauri::Builder::default()
        .manage::<AppState>(Arc::new(app))
        .invoke_handler(tauri::generate_handler![get_session, get_file_diff, open_in_editor, explain])
        .setup(move |app| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title(&title);
                let _ = w.set_focus();
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running purr");
}

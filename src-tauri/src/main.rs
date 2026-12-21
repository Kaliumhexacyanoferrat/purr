mod comments;
mod config;
#[cfg(unix)]
mod detach;
mod diff;
#[cfg(target_os = "macos")]
mod dock;
mod editor;
mod explain;
mod git;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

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
    /// Review uncommitted work: the working tree (untracked files included,
    /// ignored ones not) against HEAD, or against the merge-base with BASE if given
    #[arg(short = 'u', long, visible_alias = "untracked")]
    uncommitted: bool,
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
    /// Start in full-file view
    #[arg(long)]
    full_file: bool,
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
    /// Keep the window attached to the terminal (by default purr returns to the
    /// prompt once the window opens; debug builds always stay attached)
    #[arg(long)]
    foreground: bool,
}

#[derive(Serialize, Clone)]
struct Session {
    repo_root: String,
    repo_name: String,
    feature: String,
    base: String,
    /// In uncommitted mode, the tree id of the working-tree snapshot.
    feature_sha: String,
    base_sha: String,
    merge_base: String,
    /// Reviewing the working tree rather than a commit (`--uncommitted`).
    uncommitted: bool,
    files: Vec<ChangedFile>,
    /// Config `exclude` plus `-x`; the UI starts from this unless it remembered a filter.
    exclude: Vec<String>,
    /// Just the `-x` suffixes, added on top of a remembered filter.
    cli_exclude: Vec<String>,
    context_lines: usize,
    hide_removed: bool,
    wrap: bool,
    full_file: bool,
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
    /// The refs under review, as given (branch names follow new commits).
    base_ref: String,
    feature_ref: String,
    /// The feature side is the working tree, not `feature_ref`.
    uncommitted: bool,
    /// Swapped as a whole by `refresh` when either ref moves.
    review: RwLock<Arc<Review>>,
    refreshing: Mutex<()>,
}

/// One snapshot of the review: the session and every file's diff, computed up front.
struct Review {
    session: Session,
    diffs: HashMap<String, FileDiff>,
}

type AppState = Arc<App>;

impl App {
    fn review(&self) -> Arc<Review> {
        self.review.read().unwrap().clone()
    }

    /// Re-read both refs (and in uncommitted mode, the working tree); if
    /// anything moved, recompute the review and return the new session. `None`
    /// means nothing changed.
    fn refresh(&self) -> anyhow::Result<Option<Session>> {
        let _one_at_a_time = self.refreshing.lock().unwrap();
        let cur = self.review();
        let t = resolve(&self.git, &self.base_ref, &self.feature_ref, self.uncommitted)?;
        let s = &cur.session;
        if (&t.base_sha, &t.feature_sha, &t.merge_base) == (&s.base_sha, &s.feature_sha, &s.merge_base) {
            return Ok(None);
        }
        let (files, diffs) = compute_review(&self.git, &t.merge_base, &t.feature_sha)?;
        let session = Session {
            feature_sha: t.feature_sha,
            base_sha: t.base_sha,
            merge_base: t.merge_base,
            files,
            ..cur.session.clone()
        };
        *self.review.write().unwrap() = Arc::new(Review { session: session.clone(), diffs });
        Ok(Some(session))
    }
}

impl Review {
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
    state.review().session.clone()
}

/// Check whether the base or feature branch moved (e.g. you committed in your
/// editor) and, if so, recompute. Returns the new session, or null if unchanged.
#[tauri::command]
async fn refresh(state: State<'_, AppState>) -> Result<Option<Session>, String> {
    let app = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || app.refresh())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn get_file_diff(state: State<'_, AppState>, path: String) -> Result<FileDiff, String> {
    let app = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || app.review().diff(&path).cloned())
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
        let review = app.review();
        let diff = review.diff(&path)?;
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
        let review = app.review();
        review.file(&path)?;
        let sha = &review.session.feature_sha;
        let checked_out = app.git.head().as_deref() == Some(sha.as_str());
        // The working tree is the reviewed content in uncommitted mode.
        let use_worktree = !app.uncommitted
            && match app.config.open_in {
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
    if cli.uncommitted && cli.feature.is_some() {
        anyhow::bail!("--uncommitted reviews the working tree; drop the feature branch: purr -u [base]");
    }
    let feature = match &cli.feature {
        Some(f) => f.clone(),
        None if cli.uncommitted => "working tree".into(),
        None => git.current_branch().unwrap_or_else(|| "HEAD".into()),
    };
    let base = match cli.base.clone() {
        Some(b) => b,
        None if cli.uncommitted => "HEAD".into(),
        None => match config.base.clone() {
            Some(b) => b,
            None => ["main", "master"]
                .into_iter()
                .find(|b| git.rev_parse(b).is_ok())
                .context("no `main` or `master` branch; pass the base branch: purr <base> [feature]")?
                .to_string(),
        },
    };
    let t = resolve(&git, &base, &feature, cli.uncommitted)?;
    if t.feature_sha == t.base_sha && cli.feature.is_none() && !cli.uncommitted {
        anyhow::bail!(
            "you are on {base} itself; check out a feature branch, run: purr <base> <feature>, \
             or review uncommitted changes: purr -u"
        );
    }
    let (files, diffs) = compute_review(&git, &t.merge_base, &t.feature_sha)?;

    let cli_exclude: Vec<String> =
        cli.exclude.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(String::from).collect();
    let mut exclude = config.exclude.clone();
    for x in &cli_exclude {
        if !exclude.contains(x) {
            exclude.push(x.clone());
        }
    }

    let session = Session {
        repo_root: git.root.to_string_lossy().into_owned(),
        repo_name: git.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        feature,
        base,
        feature_sha: t.feature_sha,
        base_sha: t.base_sha,
        merge_base: t.merge_base,
        uncommitted: cli.uncommitted,
        files,
        exclude,
        cli_exclude,
        context_lines: cli.context.unwrap_or(config.context_lines),
        hide_removed: cli.hide_removed || config.hide_removed,
        wrap: config.wrap && !cli.no_wrap,
        full_file: cli.full_file || config.full_file,
        hide_comments: config.hide_comments,
        appearance: config.appearance,
        dark_theme: config.dark_theme.clone(),
        light_theme: config.light_theme.clone(),
        editor: config.editor.clone(),
        explain_label: explain::label(&config.explain),
        explain_open: config.explain.open,
        explain_section_lines: config.explain.section_lines.max(1),
    };
    Ok(App {
        git,
        config,
        base_ref: session.base.clone(),
        feature_ref: session.feature.clone(),
        uncommitted: cli.uncommitted,
        review: RwLock::new(Arc::new(Review { session, diffs })),
        refreshing: Mutex::new(()),
    })
}

/// Where the refs point now. `feature_sha` is a commit, or in uncommitted mode
/// a tree snapshot of the working tree (diffed from the merge-base of the base
/// and HEAD).
struct Target {
    base_sha: String,
    feature_sha: String,
    merge_base: String,
}

fn resolve(git: &Git, base_ref: &str, feature_ref: &str, uncommitted: bool) -> anyhow::Result<Target> {
    let base_sha = git.rev_parse(base_ref)?;
    let (feature_sha, tip) = if uncommitted {
        (git.worktree_tree()?, git.rev_parse("HEAD")?)
    } else {
        let sha = git.rev_parse(feature_ref)?;
        (sha.clone(), sha)
    };
    let merge_base = git.merge_base(&base_sha, &tip)?;
    Ok(Target { base_sha, feature_sha, merge_base })
}

/// Changed files and their diffs for `from`..`to` (commits or trees).
fn compute_review(
    git: &Git,
    from: &str,
    to: &str,
) -> anyhow::Result<(Vec<ChangedFile>, HashMap<String, FileDiff>)> {
    let mut files = git.changed_files(from, to)?;
    let diffs = compute_diffs(git, &mut files)?;
    Ok((files, diffs))
}

fn explain_in_terminal(app: &App, path: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let cfg = &app.config.explain;
    let review = app.review();
    let diff = review.diff(path)?;
    let template = explain::template(cfg)?;
    let sections = explain::sections(diff, cfg.section_lines);
    eprintln!(
        "{} · {} section(s) · {} · {}",
        path,
        sections.len(),
        explain::label(cfg),
        explain::prompt_label(cfg)
    );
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
    // GUI mode hands the terminal back once the window opens (see detach.rs).
    #[cfg(unix)]
    if cli.explain.is_none() && !cli.json && !cli.foreground && !cfg!(debug_assertions) && !detach::is_child() {
        std::process::exit(detach::spawn_and_wait());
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

    let review = app.review();
    if cli.json {
        let diffs: Vec<_> = review.session.files.iter().filter_map(|f| review.diffs.get(&f.path)).collect();
        let out = serde_json::json!({ "session": review.session, "diffs": diffs });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return;
    }

    if review.session.files.is_empty() {
        let s = &review.session;
        if s.uncommitted {
            eprintln!("purr: no uncommitted changes against {}", s.base);
        } else {
            eprintln!("purr: no changes between {} and {}", s.base, s.feature);
        }
        return;
    }

    #[cfg(unix)]
    if detach::is_child() {
        detach::release_terminal();
    }

    let s = &review.session;
    let title = format!("purr · {} ← {} · {}", s.feature, s.base, s.repo_name);
    tauri::Builder::default()
        .manage::<AppState>(Arc::new(app))
        .invoke_handler(tauri::generate_handler![get_session, get_file_diff, open_in_editor, explain, refresh])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            dock::set_icon();
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title(&title);
                let _ = w.set_focus();
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running purr");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &std::path::Path, args: &[&str]) {
        let ok = std::process::Command::new("git").args(args).current_dir(dir).status().unwrap().success();
        assert!(ok, "git {args:?}");
    }

    fn test_app(repo: &std::path::Path, base: &str, feature: &str, uncommitted: bool) -> App {
        let git = Git { root: repo.to_path_buf() };
        let t = resolve(&git, base, feature, uncommitted).unwrap();
        let (files, diffs) = compute_review(&git, &t.merge_base, &t.feature_sha).unwrap();
        let session = Session {
            repo_root: String::new(), repo_name: String::new(), feature: feature.into(), base: base.into(),
            feature_sha: t.feature_sha, base_sha: t.base_sha, merge_base: t.merge_base, uncommitted, files,
            exclude: vec![], cli_exclude: vec![], context_lines: 3, hide_removed: false,
            wrap: true, full_file: false, hide_comments: false, appearance: config::Appearance::Dark, dark_theme: String::new(),
            light_theme: String::new(), editor: String::new(), explain_label: String::new(), explain_open: false,
            explain_section_lines: 10,
        };
        App {
            git,
            config: Config::default(),
            base_ref: base.into(),
            feature_ref: feature.into(),
            uncommitted,
            review: RwLock::new(Arc::new(Review { session, diffs })),
            refreshing: Mutex::new(()),
        }
    }

    fn init_repo(name: &str) -> PathBuf {
        let repo = std::env::temp_dir().join(format!("purr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        for args in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"]] {
            sh(&repo, args);
        }
        repo
    }

    #[test]
    fn uncommitted_follows_the_working_tree() {
        let repo = init_repo("uncommitted");
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "base"]);
        sh(&repo, &["checkout", "-qb", "feature"]);
        std::fs::write(repo.join("b.txt"), "committed\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "feat"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();

        let paths = |s: &Session| s.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        let app = test_app(&repo, "HEAD", "working tree", true);
        assert_eq!(paths(&app.review().session), ["a.txt"]);
        // With a base, the branch's commits are included too.
        assert_eq!(paths(&test_app(&repo, "main", "working tree", true).review().session), ["a.txt", "b.txt"]);
        assert!(app.refresh().unwrap().is_none(), "nothing moved");

        std::fs::write(repo.join("c.txt"), "untracked\n").unwrap();
        assert_eq!(paths(&app.refresh().unwrap().expect("new file")), ["a.txt", "c.txt"]);
        // Committing moves HEAD, so the committed file leaves the review.
        sh(&repo, &["add", "c.txt"]);
        sh(&repo, &["commit", "-qm", "c"]);
        assert_eq!(paths(&app.refresh().unwrap().expect("HEAD moved")), ["a.txt"]);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn refresh_follows_new_commits() {
        let repo = init_repo("refresh");
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "base"]);
        sh(&repo, &["checkout", "-qb", "feature"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        sh(&repo, &["commit", "-qam", "feat"]);

        let app = test_app(&repo, "main", "feature", false);
        assert!(app.refresh().unwrap().is_none(), "nothing moved");

        std::fs::write(repo.join("b.txt"), "new\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "more"]);
        let s = app.refresh().unwrap().expect("feature moved");
        let paths: Vec<_> = s.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "b.txt"]);
        assert_eq!(s.feature, "feature");
        assert!(app.review().diff("b.txt").is_ok());
        assert!(app.refresh().unwrap().is_none());
        let _ = std::fs::remove_dir_all(&repo);
    }
}

//! "Explain" mode: describe a block of changed code in plain words.
//!
//! Deliberately a low-effort task: one changed block plus surrounding context
//! is piped to any command that reads a prompt on stdin and prints an answer
//! (`claude -p`, `ollama run <model>`, `llm`, ...). Answers are cached on disk.

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::{ExplainConfig, PromptVariant, Provider};
use crate::diff::{FileDiff, Kind};

/// The built-in prompt template; edit `src-tauri/prompts/explain.md`.
pub const DEFAULT_PROMPT: &str = include_str!("../prompts/explain.md");
/// The short built-in prompt, for local models; edit `src-tauri/prompts/explain-short.md`.
pub const SHORT_PROMPT: &str = include_str!("../prompts/explain-short.md");

/// The built-in variant in effect.
pub fn variant(cfg: &ExplainConfig) -> PromptVariant {
    cfg.prompt
}

pub fn builtin(v: PromptVariant) -> &'static str {
    match v {
        PromptVariant::Short => SHORT_PROMPT,
        PromptVariant::Full => DEFAULT_PROMPT,
    }
}

/// The snippet sent to the model: the block plus `context` lines either side.
///
/// - Comment lines are left out, changed or not, and don't count towards
///   `context`: a comment explains itself, and the model should explain the
///   code, not paraphrase its comments.
/// - Changes outside the block appear as plain context in their new form, so
///   the model explains this block only.
pub fn snippet(diff: &FileDiff, start: usize, end: usize, context: usize) -> String {
    let inside = |i: usize| (start..=end).contains(&i);
    // How line `i` appears in the snippet, if at all.
    let render = |i: usize| -> Option<String> {
        let l = &diff.lines[i];
        let mark = match l.kind {
            _ if l.comment => return None,
            Kind::Ctx => ' ',
            Kind::Add if inside(i) => '+',
            Kind::Del if inside(i) => '-',
            Kind::Add => ' ',
            Kind::Del => return None,
        };
        Some(format!("{mark} {}", l.text))
    };
    let before: Vec<String> = (0..start).rev().filter_map(render).take(context).collect();
    let after = (end + 1..diff.lines.len()).filter_map(render).take(context);
    before.into_iter().rev().chain((start..=end).filter_map(render)).chain(after).collect::<Vec<_>>().join("\n")
}

/// Split each block into sections of at most `max` changed code lines, the
/// unit explained in terminal mode (the UI picks a section around the line
/// you hover instead).
pub fn sections(diff: &FileDiff, max: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for h in &diff.hunks {
        let changed: Vec<usize> = (h.start..=h.end)
            .filter(|&i| {
                let l = &diff.lines[i];
                l.kind != Kind::Ctx && !l.comment && !l.text.trim().is_empty()
            })
            .collect();
        if changed.len() <= max {
            out.push((h.start, h.end));
            continue;
        }
        let mut parts: Vec<&[usize]> = changed.chunks(max.max(1)).collect();
        // A tiny leftover reads badly on its own; fold it into the previous part.
        if parts.len() > 1 && parts.last().unwrap().len() < max.div_ceil(2) {
            let last = parts.pop().unwrap();
            let prev = parts.pop().unwrap();
            out.extend(parts.iter().map(|c| (c[0], *c.last().unwrap())));
            out.push((prev[0], *last.last().unwrap()));
        } else {
            out.extend(parts.iter().map(|c| (c[0], *c.last().unwrap())));
        }
    }
    out
}

/// The prompt template: `prompt_file` if configured, else the built-in one.
pub fn template(cfg: &ExplainConfig) -> Result<String> {
    match &cfg.prompt_file {
        Some(p) => std::fs::read_to_string(p).with_context(|| format!("reading explain prompt_file {}", p.display())),
        None => Ok(builtin(variant(cfg)).to_string()),
    }
}

/// Fill the template for the section `start..=end` (indexes into `diff.lines`).
pub fn prompt(template: &str, cfg: &ExplainConfig, diff: &FileDiff, start: usize, end: usize) -> String {
    strip_comments(template)
        .trim()
        .replace("{language}", language(&diff.path))
        .replace("{path}", &diff.path)
        .replace("{snippet}", &snippet(diff, start, end, cfg.context_lines))
}

/// Drop `<!-- ... -->` blocks, so the prompt file can document itself.
fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        match rest[i..].find("-->") {
            Some(j) => rest = &rest[i + j + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The argv for a command-based provider (claude, command).
pub fn command_line(cfg: &ExplainConfig) -> Result<(Vec<String>, Option<Vec<String>>)> {
    let model = cfg.model.as_deref().filter(|m| !m.trim().is_empty());
    let argv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    Ok(match cfg.provider {
        Provider::Claude => {
            let model = model.unwrap_or("haiku");
            (argv(&["claude", "-p", "--model", model, "--tools", "", "--no-session-persistence"]), None)
        }
        Provider::Ollama => bail!("the ollama provider talks HTTP, not a command"),
        Provider::Command => {
            let cmd = cfg.command.as_deref().context("set `command` under [explain] when provider = \"command\"")?;
            let parts = shlex::split(cmd).context("explain.command has unbalanced quotes")?;
            if parts.is_empty() {
                bail!("explain.command is empty");
            }
            (parts.iter().map(|p| p.replace("{model}", model.unwrap_or(""))).collect(), None)
        }
    })
}

/// Short label for the UI, e.g. "claude · haiku".
pub fn label(cfg: &ExplainConfig) -> String {
    match identity(cfg) {
        Ok(_) => match cfg.provider {
            Provider::Claude => format!("claude · {}", cfg.model.as_deref().unwrap_or("haiku")),
            Provider::Ollama => format!("ollama · {}", cfg.model.as_deref().unwrap_or("")),
            Provider::Command => cfg.command.clone().unwrap_or_default(),
        },
        Err(e) => format!("not configured: {e}"),
    }
}

/// Which prompt is in use, for the terminal (`purr --explain`); the panel doesn't show it.
pub fn prompt_label(cfg: &ExplainConfig) -> &'static str {
    match (&cfg.prompt_file, variant(cfg)) {
        (Some(_), _) => "own prompt",
        (None, PromptVariant::Short) => "short prompt",
        (None, _) => "full prompt",
    }
}

/// Answer with the configured provider, retrying once with the fallback argv
/// (e.g. an Ollama model that doesn't support the thinking flag).
pub fn ask(cfg: &ExplainConfig, prompt: &str, on_chunk: impl FnMut(&str)) -> Result<String> {
    ask_raw(cfg, prompt, on_chunk).map(|a| tidy(&a))
}

/// Models sometimes repeat the prompt's closing label ("Outline:") first.
fn tidy(answer: &str) -> String {
    let t = answer.trim_start();
    for label in ["Outline:", "Walkthrough:"] {
        if let Some(rest) = t.strip_prefix(label) {
            if rest.starts_with('\n') || rest.trim().is_empty() {
                return rest.trim_start_matches(['\n', '\r']).trim_end().to_string();
            }
        }
    }
    answer.to_string()
}

fn ask_raw(cfg: &ExplainConfig, prompt: &str, mut on_chunk: impl FnMut(&str)) -> Result<String> {
    if cfg.provider == Provider::Ollama {
        return ollama(cfg, prompt, &mut on_chunk);
    }
    let (argv, fallback) = command_line(cfg)?;
    match run(&argv, cfg.timeout_secs, prompt, &mut on_chunk) {
        Err(e) if fallback.is_some() && e.to_string().to_lowercase().contains("think") => {
            run(fallback.as_ref().unwrap(), cfg.timeout_secs, prompt, &mut on_chunk)
        }
        r => r,
    }
}

fn language(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "Rust",
        "ts" | "tsx" | "mts" | "cts" => "TypeScript",
        "js" | "jsx" | "mjs" | "cjs" => "JavaScript",
        "py" => "Python",
        "go" => "Go",
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "swift" => "Swift",
        "rb" => "Ruby",
        "php" => "PHP",
        "cs" => "C#",
        "c" | "h" => "C",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "C++",
        "scala" => "Scala",
        "sh" | "bash" | "zsh" => "shell",
        "sql" => "SQL",
        "css" | "scss" => "CSS",
        "html" => "HTML",
        "yml" | "yaml" => "YAML",
        "toml" => "TOML",
        "json" => "JSON",
        "tf" => "Terraform",
        _ => "this language",
    }
}

fn cache_dir() -> Option<PathBuf> {
    Some(crate::config::cache_dir()?.join("explain"))
}

/// Stable 64-bit FNV-1a, so cache keys survive Rust upgrades.
fn fnv1a(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for b in p.bytes().chain([0xff]) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// What produces the answer (provider + model + settings that change the
/// output). Part of the cache key; an error means the provider isn't set up.
fn identity(cfg: &ExplainConfig) -> Result<String> {
    Ok(match cfg.provider {
        Provider::Ollama => format!("ollama\u{1f}{}\u{1f}think={}", ollama_model(cfg)?, cfg.think),
        _ => command_line(cfg)?.0.join("\u{1f}"),
    })
}

fn cache_path(cfg: &ExplainConfig, prompt: &str) -> Option<PathBuf> {
    let id = identity(cfg).ok()?;
    Some(cache_dir()?.join(format!("{:016x}.md", fnv1a(&[&id, prompt]))))
}

const OLLAMA_URL: &str = "http://127.0.0.1:11434";

fn ollama_model(cfg: &ExplainConfig) -> Result<&str> {
    cfg.model
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .context("set `model` under [explain] to a local model, e.g. model = \"qwen2.5-coder:7b\" (see `ollama list`)")
}

/// One request at a time to the local model: concurrent requests make the
/// server allocate extra context memory for each.
static OLLAMA_LOCK: Mutex<()> = Mutex::new(());

/// Ask an Ollama server that is already running. purr never starts Ollama:
/// if nothing answers at `url`, the error says how to start it.
fn ollama(cfg: &ExplainConfig, prompt: &str, on_chunk: &mut dyn FnMut(&str)) -> Result<String> {
    let base = cfg.url.as_deref().unwrap_or(OLLAMA_URL).trim_end_matches('/').to_string();
    let mut body = serde_json::json!({
        "model": ollama_model(cfg)?,
        "prompt": prompt,
        "stream": true,
        "think": cfg.think,
        "options": { "num_predict": cfg.max_tokens },
    });
    if let Some(k) = &cfg.keep_alive {
        body["keep_alive"] = serde_json::json!(k);
    }
    if let Some(n) = cfg.num_ctx {
        body["options"]["num_ctx"] = serde_json::json!(n);
    }
    let _turn = OLLAMA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match generate(&base, &body, cfg.timeout_secs, on_chunk) {
        // Models without thinking support reject the `think` field.
        Err(e) if e.to_string().contains("think") => {
            body.as_object_mut().unwrap().remove("think");
            generate(&base, &body, cfg.timeout_secs, on_chunk)
        }
        r => r,
    }
}

fn generate(base: &str, body: &serde_json::Value, timeout_secs: u64, on_chunk: &mut dyn FnMut(&str)) -> Result<String> {
    let cap = body["options"]["num_predict"].as_u64().unwrap_or(0);
    let mut hit_cap = false;
    use std::io::BufRead;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout(Duration::from_secs(timeout_secs.max(1)))
        .build();
    let resp = match agent.post(&format!("{base}/api/generate")).send_json(body) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from))
                .unwrap_or(text);
            bail!("Ollama answered {code}: {msg}");
        }
        Err(ureq::Error::Transport(t)) => bail!(
            "cannot reach Ollama at {base} ({t}). Start it yourself (the Ollama app, or `ollama serve`); purr never starts it."
        ),
    };
    let mut out = String::new();
    for line in std::io::BufReader::new(resp.into_reader()).lines() {
        let line = line.context("reading the Ollama response")?;
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&line).context("unexpected Ollama response")?;
        if let Some(e) = v["error"].as_str() {
            bail!("Ollama: {e}");
        }
        // Thinking (if enabled) arrives in a separate `thinking` field and is not shown.
        if let Some(t) = v["response"].as_str().filter(|t| !t.is_empty()) {
            on_chunk(t);
            out.push_str(t);
        }
        if v["done"].as_bool() == Some(true) {
            hit_cap = v["done_reason"].as_str() == Some("length");
            break;
        }
    }
    let mut out = out.trim().to_string();
    if out.is_empty() {
        if hit_cap {
            bail!(
                "the model used its whole budget of {cap} tokens without answering (probably thinking). \
                 Raise max_tokens under [explain]."
            );
        }
        bail!("Ollama returned nothing");
    }
    if hit_cap {
        out.push_str(&format!("\n… (cut off at max_tokens = {cap})"));
    }
    Ok(out)
}

pub fn cached(cfg: &ExplainConfig, prompt: &str) -> Option<String> {
    std::fs::read_to_string(cache_path(cfg, prompt)?).ok()
}

pub fn store(cfg: &ExplainConfig, prompt: &str, answer: &str) {
    if let Some(p) = cache_path(cfg, prompt) {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, answer);
    }
}

/// Run the configured command with `prompt` on stdin, passing stdout to
/// `on_chunk` as it arrives. Runs outside the repository so project hooks,
/// MCP servers or instructions there don't get involved.
fn run(argv: &[String], timeout_secs: u64, prompt: &str, on_chunk: &mut dyn FnMut(&str)) -> Result<String> {
    let cwd = std::env::temp_dir();
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to start `{}`; is it installed and on PATH?", argv[0]))?;

    let mut stdin = child.stdin.take().unwrap();
    let input = prompt.to_string();
    std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut stderr = child.stderr.take().unwrap();
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let mut stdout = child.stdout.take().unwrap();

    // Watchdog: kill the command if it outlives the timeout.
    let child = Arc::new(Mutex::new(child));
    let done = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    {
        let (child, done, timed_out) = (child.clone(), done.clone(), timed_out.clone());
        let limit = Duration::from_secs(timeout_secs.max(1));
        std::thread::spawn(move || {
            let started = Instant::now();
            while !done.load(Ordering::Relaxed) {
                if started.elapsed() > limit {
                    timed_out.store(true, Ordering::Relaxed);
                    let _ = child.lock().unwrap().kill();
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }

    let mut out = String::new();
    let mut pending: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stdout.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        // Emit only complete UTF-8; keep a split character for the next read.
        let valid = match std::str::from_utf8(&pending) {
            Ok(s) => s.len(),
            Err(e) => e.valid_up_to(),
        };
        if valid > 0 {
            let chunk = String::from_utf8_lossy(&pending[..valid]).into_owned();
            pending.drain(..valid);
            on_chunk(&chunk);
            out.push_str(&chunk);
        }
    }
    let status = child.lock().unwrap().wait()?;
    done.store(true, Ordering::Relaxed);
    let stderr = err_reader.join().unwrap_or_default();

    if timed_out.load(Ordering::Relaxed) {
        bail!("`{}` timed out after {timeout_secs}s", argv[0]);
    }
    if !status.success() {
        let tail: String = stderr.trim().lines().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        bail!("`{}` failed ({status}){}", argv[0], if tail.is_empty() { String::new() } else { format!(": {tail}") });
    }
    let out = out.trim().to_string();
    if out.is_empty() {
        bail!("`{}` returned nothing", argv[0]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{diff_lines, hunks};

    fn file(old: &str, new: &str) -> FileDiff {
        let lines = diff_lines(old, new);
        FileDiff {
            path: "src/x.rs".into(),
            old_path: None,
            status: "M".into(),
            binary: false,
            too_large: false,
            hunks: hunks(&lines),
            lines,
            counts: Default::default(),
        }
    }

    #[test]
    fn snippet_marks_lines_and_limits_context() {
        let old: String = (1..=30).map(|i| format!("l{i}\n")).collect();
        let new = old.replace("l15\n", "NEW\n");
        let d = file(&old, &new);
        let s = snippet(&d, d.hunks[0].start, d.hunks[0].end, 2);
        assert_eq!(s, "  l13\n  l14\n- l15\n+ NEW\n  l16\n  l17");
    }

    fn command(cmd: &str) -> ExplainConfig {
        ExplainConfig { provider: Provider::Command, command: Some(cmd.into()), timeout_secs: 1, ..Default::default() }
    }

    #[test]
    fn changed_comments_are_left_out_of_the_snippet() {
        let d = crate::diff::build(
            &crate::git::ChangedFile {
                path: "a.rs".into(), old_path: None, status: "M".into(), old_blob: None, new_blob: None,
                old_mode: "100644".into(), new_mode: "100644".into(), additions: None, deletions: None,
                comment_additions: None, comment_deletions: None, binary: false,
            },
            b"// keep\nfn a() {}\n",
            b"// keep\n// This function is great\nfn a() { b() }\n",
        );
        assert_eq!(d.hunks.len(), 1);
        assert_eq!(snippet(&d, d.hunks[0].start, d.hunks[0].end, 5), "- fn a() {}\n+ fn a() { b() }");
    }

    #[test]
    fn context_skips_comment_lines() {
        let old = "a\n// one\nb\n// two\nc\nX\nd\n";
        let new = old.replace("X\n", "Y\n");
        let d = crate::diff::build(
            &crate::git::ChangedFile {
                path: "a.rs".into(), old_path: None, status: "M".into(), old_blob: None, new_blob: None,
                old_mode: "100644".into(), new_mode: "100644".into(), additions: None, deletions: None,
                comment_additions: None, comment_deletions: None, binary: false,
            },
            old.as_bytes(),
            new.as_bytes(),
        );
        assert_eq!(snippet(&d, d.hunks[0].start, d.hunks[0].end, 2), "  b\n  c\n- X\n+ Y\n  d");
    }

    #[test]
    fn other_blocks_appear_as_plain_context() {
        let old: String = (1..=12).map(|i| format!("l{i}\n")).collect();
        let new = old.replace("l2\n", "L2\n").replace("l10\n", "L10\n");
        let d = file(&old, &new);
        assert_eq!(d.hunks.len(), 2);
        let s = snippet(&d, d.hunks[1].start, d.hunks[1].end, 8);
        assert!(s.contains("  L2") && !s.contains("l2\n") && s.contains("- l10\n+ L10"), "{s}");
    }

    #[test]
    fn big_blocks_split_into_sections() {
        let old = "a\n".to_string();
        let new: String = (1..=25).map(|i| format!("n{i}\n")).collect();
        let d = file(&old, &new);
        let s = sections(&d, 10);
        assert_eq!(s.len(), 3);
        assert_eq!(d.lines[s[1].0].text, "n10");
        // 22 lines: the 2-line leftover joins the second part.
        let new: String = (1..=22).map(|i| format!("n{i}\n")).collect();
        let d = file(&old, &new);
        let s = sections(&d, 10);
        assert_eq!(s.len(), 2);
        assert_eq!(d.lines[s[1].1].text, "n22");
    }

    #[test]
    fn echoed_labels_are_removed() {
        assert_eq!(tidy("Outline:\nCreate `a`\n   Has x"), "Create `a`\n   Has x");
        assert_eq!(tidy("Outline: keeps inline text"), "Outline: keeps inline text");
    }

    #[test]
    fn prompt_variants() {
        let claude = ExplainConfig::default();
        let ollama = ExplainConfig { provider: Provider::Ollama, model: Some("m".into()), ..Default::default() };
        // Full by default for every provider; short only when asked for.
        assert_eq!(variant(&claude), PromptVariant::Full);
        assert_eq!(variant(&ollama), PromptVariant::Full);
        let short = ExplainConfig { prompt: PromptVariant::Short, ..ollama.clone() };
        assert_eq!(template(&short).unwrap(), SHORT_PROMPT);
        assert_eq!(prompt_label(&short), "short prompt");
        assert_eq!(prompt_label(&ollama), "full prompt");
        assert_eq!(label(&ollama), "ollama · m");

        // The short prompt fills the same placeholders, keeps them at the end,
        // and is much smaller.
        let d = file("a\n", "b\n");
        let p = prompt(SHORT_PROMPT, &claude, &d, d.hunks[0].start, d.hunks[0].end);
        assert!(!p.contains("<!--") && !p.contains("{snippet}") && !p.contains("{language}") && !p.contains("{path}"));
        assert!(p.ends_with("- a\n+ b\nOutline:"), "{p}");
        assert!(strip_comments(SHORT_PROMPT).len() * 2 < strip_comments(DEFAULT_PROMPT).len());
    }

    #[test]
    fn runs_command_with_prompt_on_stdin() {
        let mut chunks = String::new();
        let out = ask(&command("tr a-z A-Z"), "hello", |c| chunks.push_str(c)).unwrap();
        assert_eq!(out, "HELLO");
        assert_eq!(chunks, "HELLO");
        let err = ask(&command("sh -c 'echo boom >&2; exit 3'"), "x", |_| {}).unwrap_err().to_string();
        assert!(err.contains("boom"), "{err}");
        assert!(ask(&command("sleep 5"), "x", |_| {}).unwrap_err().to_string().contains("timed out"));
    }

    #[test]
    fn provider_command_lines() {
        let claude = ExplainConfig::default();
        assert_eq!(command_line(&claude).unwrap().0[..4], ["claude", "-p", "--model", "haiku"]);
        let no_model = ExplainConfig { provider: Provider::Ollama, ..Default::default() };
        assert!(label(&no_model).starts_with("not configured"));
    }

    /// A one-shot fake Ollama server returning `reply` to the first request.
    fn fake_ollama(reply: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            // Headers and body can arrive in separate reads (they do on Linux),
            // so read until the whole body announced by Content-Length is in.
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = sock.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req);
                if n == 0 {
                    break;
                }
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text[..end]
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let req = String::from_utf8_lossy(&req).into_owned();
            let _ = sock.write_all(reply.as_bytes());
            req
        });
        (url, handle)
    }

    #[test]
    fn ollama_streams_from_a_running_server() {
        let (url, server) = fake_ollama(concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n",
            "{\"response\":\"Create \",\"done\":false}\n",
            "{\"response\":\"class `A`\",\"done\":false}\n",
            "{\"response\":\"\",\"done\":true}\n",
        ));
        let cfg = ExplainConfig {
            provider: Provider::Ollama,
            model: Some("m".into()),
            url: Some(url),
            keep_alive: Some("30m".into()),
            ..Default::default()
        };
        let mut chunks = Vec::new();
        let out = ask(&cfg, "explain", |c| chunks.push(c.to_string())).unwrap();
        assert_eq!(out, "Create class `A`");
        assert_eq!(chunks, ["Create ", "class `A`"]);
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /api/generate"), "{req}");
        assert!(req.contains("\"think\":false") && req.contains("\"keep_alive\":\"30m\""), "{req}");
        assert!(req.contains("\"num_predict\":1500"), "{req}");
    }

    #[test]
    fn ollama_not_running_is_explained_not_started() {
        // Bind and drop to get a port with nothing listening.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let cfg = ExplainConfig {
            provider: Provider::Ollama,
            model: Some("m".into()),
            url: Some(format!("http://127.0.0.1:{port}")),
            ..Default::default()
        };
        let err = ask(&cfg, "x", |_| {}).unwrap_err().to_string();
        assert!(err.contains("cannot reach Ollama") && err.contains("never starts it"), "{err}");
    }

    #[test]
    fn builtin_prompt_fills_placeholders_and_drops_comments() {
        let d = file("a\n", "b\n");
        let p = prompt(DEFAULT_PROMPT, &ExplainConfig::default(), &d, d.hunks[0].start, d.hunks[0].end);
        assert!(!p.contains("<!--") && !p.contains("{snippet}") && !p.contains("{language}"));
        assert!(p.starts_with("Turn a code change into a structured plain-English walkthrough"));
        assert!(p.contains("Language: Rust\nFile: `src/x.rs`\nCode:\n"));
        // Everything before the per-request part is the same for every request.
        let other = prompt(DEFAULT_PROMPT, &ExplainConfig::default(), &file("x\n", "y\n"), 0, 1);
        let fixed = p.find("Language:").unwrap();
        assert_eq!(p[..fixed], other[..fixed]);
        assert!(p.contains("- a\n+ b"));
    }
}

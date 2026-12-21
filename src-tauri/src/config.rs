use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::PathBuf;

/// Where ctrl+click opens files.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OpenIn {
    /// Your checkout if HEAD is the feature commit, otherwise a review worktree.
    Auto,
    /// Always the repository you ran purr in.
    Checkout,
    /// Always a separate worktree checked out at the feature commit.
    Worktree,
}

/// Colour scheme of the window.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Dark,
    Light,
    /// Follow the OS setting.
    Auto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Editor command. `{file}` and `{line}` are substituted; if `{file}` is
    /// absent the file path is appended as the last argument.
    pub editor: String,
    /// Path suffixes hidden from the file list by default.
    pub exclude: Vec<String>,
    /// Lines of context shown around each change.
    pub context_lines: usize,
    /// Start with removed lines hidden.
    pub hide_removed: bool,
    /// Wrap long lines instead of scrolling horizontally.
    pub wrap: bool,
    /// Start in full-file view instead of only the changes plus context.
    pub full_file: bool,
    /// Start with comment lines hidden (also leaves them out of counts and
    /// hides files whose only changes are comments).
    pub hide_comments: bool,
    pub open_in: OpenIn,
    /// Default base branch when none is given; unset means main, else master.
    pub base: Option<String>,
    pub appearance: Appearance,
    /// Shiki syntax theme used in dark mode (`theme` is accepted as an alias).
    #[serde(alias = "theme")]
    pub dark_theme: String,
    /// Shiki syntax theme used in light mode.
    pub light_theme: String,
    /// The `[explain]` table: AI explanations of changed code.
    pub explain: ExplainConfig,
}

/// Which program answers explain requests.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    /// Your installed Claude Code (`claude -p`), using its login. No API key needed.
    #[default]
    Claude,
    /// A model on an Ollama server you run yourself (the Ollama app or
    /// `ollama serve`), over its HTTP API. purr never starts Ollama.
    Ollama,
    /// Any command that reads the prompt on stdin and prints the answer.
    Command,
}

/// Which built-in explain prompt to use (`prompt_file` overrides both).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum PromptVariant {
    /// `prompts/explain.md`: detailed rules and two worked examples. Best for
    /// Claude and for thinking models, which deliberate longer when the
    /// instructions leave room.
    #[default]
    Full,
    /// `prompts/explain-short.md`: the same format in about a third of the
    /// tokens. For small non-thinking local models.
    Short,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExplainConfig {
    pub provider: Provider,
    /// Model name. Claude: haiku / sonnet / opus or a full model id (default
    /// haiku). Ollama: a local model such as `qwen2.5-coder:7b` (required).
    pub model: Option<String>,
    /// For `provider = "command"`: the command line. `{model}` is substituted.
    pub command: Option<String>,
    /// Ollama only: let thinking models think first (slower).
    pub think: bool,
    /// Ollama only: cap on generated tokens (local models are slow writers;
    /// a runaway answer otherwise takes minutes). Some models think silently even with think = false, and that counts too.
    pub max_tokens: u32,
    /// Ollama only: context window in tokens, e.g. 4096 (explain needs about
    /// 1,100 in plus max_tokens out). Smaller uses less memory. Unset: the
    /// server's setting. A value different from how the model is loaded makes
    /// Ollama reload it.
    pub num_ctx: Option<u32>,
    /// Ollama only: server address (default http://127.0.0.1:11434).
    pub url: Option<String>,
    /// Ollama only: how long the server keeps the model loaded after a
    /// request, e.g. "30m" or "0" to unload at once. Unset: the server's default.
    pub keep_alive: Option<String>,
    /// Unchanged lines sent on each side of a changed block.
    pub context_lines: usize,
    /// Your own prompt template; the built-in one is `purr --print-explain-prompt`.
    /// Relative paths are relative to the config file's folder.
    pub prompt_file: Option<PathBuf>,
    /// Built-in prompt: "full" (default) or "short" (small non-thinking local models).
    pub prompt: PromptVariant,
    pub timeout_secs: u64,
    /// Open the explain panel at startup.
    pub open: bool,
    /// Largest section explained at once, in changed lines. Bigger blocks are
    /// explained piecewise, starting at the line you hover.
    pub section_lines: usize,
}

impl Default for ExplainConfig {
    fn default() -> Self {
        Self {
            provider: Provider::Claude,
            model: None,
            command: None,
            think: false,
            max_tokens: 1500,
            num_ctx: None,
            url: None,
            keep_alive: None,
            context_lines: 10,
            prompt_file: None,
            prompt: PromptVariant::Full,
            timeout_secs: 120,
            open: false,
            section_lines: 10,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            editor: "zed {file}:{line}".into(),
            exclude: Vec::new(),
            context_lines: 3,
            hide_removed: false,
            wrap: true,
            full_file: false,
            hide_comments: false,
            open_in: OpenIn::Auto,
            base: None,
            appearance: Appearance::Light,
            dark_theme: "github-dark-default".into(),
            light_theme: "github-light-default".into(),
            explain: ExplainConfig::default(),
        }
    }
}

/// `$PURR_CONFIG`, else `$XDG_CONFIG_HOME/purr/config.toml`, else `~/.config/purr/config.toml`.
pub fn config_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PURR_CONFIG") {
        return Some(p.into());
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".config")))?;
    Some(base.join("purr").join("config.toml"))
}

pub fn load() -> Result<Config> {
    match config_path() {
        Some(p) if p.exists() => {
            let s = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
            let mut c: Config = toml::from_str(&s).with_context(|| format!("parsing {}", p.display()))?;
            if let (Some(f), Some(dir)) = (&c.explain.prompt_file, p.parent()) {
                c.explain.prompt_file = Some(dir.join(expand_home(f)));
            }
            Ok(c)
        }
        _ => Ok(Config::default()),
    }
}

/// `$XDG_CACHE_HOME/purr`, else `~/.cache/purr`.
pub fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".cache")))?;
    Some(base.join("purr"))
}

/// `$HOME`, else `%USERPROFILE%`: native Windows usually has no `HOME`
/// (Git Bash and WSL set it).
pub fn home_dir() -> Option<PathBuf> {
    home_from(|k| std::env::var_os(k))
}

fn home_from(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    ["HOME", "USERPROFILE"].into_iter().filter_map(var).find(|v| !v.is_empty()).map(PathBuf::from)
}

/// `~/x` -> `<home>/x`. Absolute paths stay as they are after `join`.
fn expand_home(p: &std::path::Path) -> PathBuf {
    match (p.strip_prefix("~"), home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => p.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_falls_back_to_userprofile() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| OsString::from(v))
        };
        assert_eq!(home_from(env(&[("HOME", "/h"), ("USERPROFILE", r"C:\u")])), Some("/h".into()));
        assert_eq!(home_from(env(&[("USERPROFILE", r"C:\u")])), Some(r"C:\u".into()));
        assert_eq!(home_from(env(&[("HOME", ""), ("USERPROFILE", r"C:\u")])), Some(r"C:\u".into()));
        assert_eq!(home_from(env(&[])), None);
    }
}

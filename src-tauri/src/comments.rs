//! Heuristic detection of whole-line comments, per language.
//!
//! A line counts as a comment when, ignoring indentation, it is entirely
//! comment: it starts with a line-comment marker, or lies inside a block
//! comment that was opened at the start of a line. Code with a trailing
//! comment (`x = 1 // note`) is code. Blocks opened mid-line are not tracked,
//! which avoids false positives from strings such as "src/*".

struct Syntax {
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
}

const C_LIKE: Syntax = Syntax { line: &["//"], block: &[("/*", "*/")] };
const HASH: Syntax = Syntax { line: &["#"], block: &[] };
const PYTHON: Syntax = Syntax { line: &["#"], block: &[("\"\"\"", "\"\"\""), ("'''", "'''")] };
const SQL: Syntax = Syntax { line: &["--"], block: &[("/*", "*/")] };
const LUA: Syntax = Syntax { line: &["--"], block: &[("--[[", "]]")] };
const HASKELL: Syntax = Syntax { line: &["--"], block: &[("{-", "-}")] };
const MARKUP: Syntax = Syntax { line: &[], block: &[("<!--", "-->")] };
const CSS: Syntax = Syntax { line: &[], block: &[("/*", "*/")] };
const SCSS: Syntax = Syntax { line: &["//"], block: &[("/*", "*/")] };
const COMPONENT: Syntax = Syntax { line: &["//"], block: &[("/*", "*/"), ("<!--", "-->")] };
const HCL: Syntax = Syntax { line: &["#", "//"], block: &[("/*", "*/")] };
const PHP: Syntax = Syntax { line: &["//", "#"], block: &[("/*", "*/")] };
const INI: Syntax = Syntax { line: &[";", "#"], block: &[] };
const LISP: Syntax = Syntax { line: &[";"], block: &[] };
const ERLANG: Syntax = Syntax { line: &["%"], block: &[] };
const VIM: Syntax = Syntax { line: &["\""], block: &[] };

fn syntax(path: &str) -> Option<&'static Syntax> {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "Dockerfile" | "Makefile" | "Justfile" | "CMakeLists.txt" | ".gitignore" | ".dockerignore" | ".env" => {
            return Some(&HASH)
        }
        _ => {}
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    Some(match ext.as_str() {
        "rs" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "go" | "java" | "kt" | "kts"
        | "swift" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "cs" | "scala" | "dart" | "proto"
        | "groovy" | "gradle" | "zig" | "jsonc" | "json5" | "fs" | "sol" | "glsl" | "hlsl" | "wgsl" => &C_LIKE,
        "py" | "pyi" => &PYTHON,
        "rb" | "sh" | "bash" | "zsh" | "fish" | "yml" | "yaml" | "toml" | "r" | "pl" | "pm" | "nix" | "ex"
        | "exs" | "cmake" | "conf" | "mk" | "ps1" | "jl" | "cr" | "nim" | "tcl" | "properties" | "env" => &HASH,
        "sql" => &SQL,
        "lua" => &LUA,
        "hs" | "elm" => &HASKELL,
        "html" | "htm" | "xml" | "svg" | "md" | "markdown" | "xhtml" | "plist" => &MARKUP,
        "css" => &CSS,
        "scss" | "sass" | "less" => &SCSS,
        "vue" | "svelte" | "astro" => &COMPONENT,
        "tf" | "hcl" => &HCL,
        "php" => &PHP,
        "ini" | "cfg" => &INI,
        "clj" | "cljs" | "edn" | "el" | "lisp" | "scm" => &LISP,
        "erl" | "hrl" => &ERLANG,
        "vim" => &VIM,
        _ => return None,
    })
}

/// Tracks block-comment state through one version of a file.
pub struct Classifier {
    syntax: Option<&'static Syntax>,
    open: Option<&'static str>,
}

impl Classifier {
    pub fn new(path: &str) -> Self {
        Self { syntax: syntax(path), open: None }
    }

    /// Feed the file's lines in order; returns whether this one is a comment.
    pub fn is_comment(&mut self, line: &str) -> bool {
        let Some(syn) = self.syntax else { return false };
        let t = line.trim();
        if let Some(end) = self.open {
            if t.contains(end) {
                self.open = None;
            }
            return true;
        }
        if t.is_empty() {
            return false;
        }
        // Block starts are checked first so `--[[` wins over `--`.
        for (start, end) in syn.block {
            if let Some(rest) = t.strip_prefix(start) {
                if !rest.contains(end) {
                    self.open = Some(end);
                }
                return true;
            }
        }
        syn.line.iter().any(|m| t.starts_with(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(path: &str, src: &str) -> Vec<bool> {
        let mut c = Classifier::new(path);
        src.lines().map(|l| c.is_comment(l)).collect()
    }

    #[test]
    fn rust_line_doc_and_block_comments() {
        let src = "/// Doc\nfn a() {} // trailing\n  // note\n/* one */\n/*\n multi\n*/\nlet s = \"/* not */\";\n";
        assert_eq!(classify("x.rs", src), [true, false, true, true, true, true, true, false]);
    }

    #[test]
    fn python_hash_and_docstrings() {
        let src = "# c\ndef f():\n    \"\"\"Doc\n    more\n    \"\"\"\n    x = \"\"\"not a comment\"\"\"\n    return 1\n";
        assert_eq!(classify("x.py", src), [true, false, true, true, true, false, false]);
    }

    #[test]
    fn unknown_languages_have_no_comments() {
        assert_eq!(classify("data.json", "// x\n"), [false]);
        assert_eq!(classify("README", "# Title\n"), [false]);
    }
}

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Thin wrapper over the `git` CLI. Shelling out keeps behaviour identical to
/// what the user sees in their terminal (config, hooks-free plumbing, etc).
#[derive(Clone, Debug)]
pub struct Git {
    pub root: PathBuf,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChangedFile {
    pub path: String,
    /// Source path for renames and copies.
    pub old_path: Option<String>,
    /// A, M, D, R, C or T.
    pub status: String,
    pub old_blob: Option<String>,
    pub new_blob: Option<String>,
    pub old_mode: String,
    pub new_mode: String,
    /// Filled in from purr's own diff, so they always match what is shown.
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    pub comment_additions: Option<u32>,
    pub comment_deletions: Option<u32>,
    pub binary: bool,
}

fn run_in(dir: Option<&Path>, args: &[&str]) -> Result<Vec<u8>> {
    run_cmd(Command::new("git"), dir, args)
}

fn run_cmd(mut cmd: Command, dir: Option<&Path>, args: &[&str]) -> Result<Vec<u8>> {
    if let Some(d) = dir {
        cmd.arg("-C").arg(d);
    }
    let out = cmd.args(args).output().context("failed to run git; is it installed?")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            bail!("git {} failed", args.join(" "));
        }
        bail!("git {} failed: {stderr}", args.join(" "));
    }
    Ok(out.stdout)
}

fn tokens(out: &[u8]) -> impl Iterator<Item = String> + '_ {
    out.split(|b| *b == 0).map(|t| String::from_utf8_lossy(t).into_owned())
}

impl Git {
    pub fn discover() -> Result<Self> {
        let out = run_in(None, &["rev-parse", "--show-toplevel"])
            .context("not inside a git repository")?;
        Ok(Self { root: PathBuf::from(String::from_utf8_lossy(&out).trim()) })
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        run_in(Some(&self.root), args)
    }

    fn run_str(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.run(args)?).trim().to_string())
    }

    pub fn rev_parse(&self, rev: &str) -> Result<String> {
        self.run_str(&["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")])
            .with_context(|| format!("unknown revision '{rev}'"))
    }

    pub fn merge_base(&self, a: &str, b: &str) -> Result<String> {
        self.run_str(&["merge-base", a, b])
            .with_context(|| format!("no common ancestor between {a} and {b}"))
    }

    /// Short name of the checked-out branch; None when HEAD is detached.
    pub fn current_branch(&self) -> Option<String> {
        self.run_str(&["symbolic-ref", "--quiet", "--short", "HEAD"]).ok().filter(|b| !b.is_empty())
    }

    pub fn head(&self) -> Option<String> {
        self.run_str(&["rev-parse", "HEAD"]).ok()
    }

    /// Snapshot the working tree as a tree object: tracked files as they are on
    /// disk plus untracked files that aren't ignored. Works on a throwaway copy
    /// of the index, so the user's index and files are never touched (the blobs
    /// land in the object store as loose objects, like `git stash` does).
    pub fn worktree_tree(&self) -> Result<String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let index = PathBuf::from(self.run_str(&["rev-parse", "--git-path", "index"])?);
        let index = if index.is_absolute() { index } else { self.root.join(index) };
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = std::env::temp_dir().join(format!("purr-index-{}-{n}", std::process::id()));
        // Starting from the real index keeps git's stat cache, so only changed files are hashed.
        if index.exists() {
            std::fs::copy(&index, &tmp).context("cannot copy the git index")?;
        }
        let with_index = |args: &[&str]| -> Result<Vec<u8>> {
            let mut cmd = Command::new("git");
            cmd.env("GIT_INDEX_FILE", &tmp);
            run_cmd(cmd, Some(&self.root), args)
        };
        let tree = with_index(&["add", "-A", "--", "."])
            .and_then(|_| with_index(&["write-tree"]))
            .map(|out| String::from_utf8_lossy(&out).trim().to_string())
            .context("cannot snapshot the working tree");
        let _ = std::fs::remove_file(&tmp);
        tree
    }

    /// Read many blobs through one `git cat-file --batch` process.
    pub fn blobs<'a>(&self, shas: impl IntoIterator<Item = &'a str>) -> Result<HashMap<String, Vec<u8>>> {
        let mut want: Vec<&str> = shas.into_iter().collect();
        want.sort_unstable();
        want.dedup();
        let mut out = HashMap::with_capacity(want.len());
        if want.is_empty() {
            return Ok(out);
        }
        let mut child = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["cat-file", "--batch"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .context("failed to run git cat-file")?;
        let mut stdin = child.stdin.take().unwrap();
        let input: String = want.iter().map(|s| format!("{s}\n")).collect();
        let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        for _ in 0..want.len() {
            // "<sha> <type> <size>\n<content>\n", or "<sha> missing\n"
            let mut header = String::new();
            reader.read_line(&mut header)?;
            let parts: Vec<&str> = header.split_whitespace().collect();
            if parts.len() != 3 {
                continue;
            }
            let size: usize = parts[2].parse().context("bad git cat-file header")?;
            let mut buf = vec![0u8; size + 1];
            reader.read_exact(&mut buf)?;
            buf.pop();
            out.insert(parts[0].to_string(), buf);
        }
        let _ = writer.join();
        child.wait()?;
        Ok(out)
    }

    /// Files changed between two commits, with blob ids and line counts.
    pub fn changed_files(&self, from: &str, to: &str) -> Result<Vec<ChangedFile>> {
        let raw = self.run(&["diff", "--raw", "-z", "-M", "--no-abbrev", "--no-ext-diff", from, to])?;
        let mut files = Vec::new();
        let mut toks = tokens(&raw).filter(|t| !t.is_empty());
        while let Some(meta) = toks.next() {
            // ":oldmode newmode oldsha newsha status"
            let parts: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
            if parts.len() < 5 {
                bail!("unexpected `git diff --raw` output: {meta}");
            }
            let status = parts[4].chars().next().unwrap_or('M');
            let mut next_path = || toks.next().context("truncated `git diff --raw` output");
            let (old_path, path) = if matches!(status, 'R' | 'C') {
                let old = next_path()?;
                (Some(old), next_path()?)
            } else {
                (None, next_path()?)
            };
            let blob = |sha: &str| (!sha.bytes().all(|c| c == b'0')).then(|| sha.to_string());
            files.push(ChangedFile {
                path,
                old_path,
                status: status.to_string(),
                old_blob: blob(parts[2]),
                new_blob: blob(parts[3]),
                old_mode: parts[0].to_string(),
                new_mode: parts[1].to_string(),
                additions: None,
                deletions: None,
                comment_additions: None,
                comment_deletions: None,
                binary: false,
            });
        }

        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// A worktree checked out (detached) at `sha`, reused across runs, so the
    /// editor sees exactly the reviewed content even when the feature branch
    /// isn't checked out.
    pub fn ensure_worktree(&self, sha: &str) -> Result<PathBuf> {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .context("cannot locate a cache directory (HOME unset)")?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.root.hash(&mut h);
        let name = self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = cache.join("purr").join("worktrees").join(format!("{name}-{:08x}", h.finish() as u32));

        if dir.join(".git").exists() {
            run_in(Some(&dir), &["checkout", "--quiet", "--detach", "--force", sha])?;
        } else {
            let _ = self.run(&["worktree", "prune"]);
            std::fs::create_dir_all(dir.parent().unwrap())?;
            let d = dir.to_string_lossy();
            self.run(&["worktree", "add", "--quiet", "--detach", "--force", &d, sha])?;
        }
        Ok(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) -> String {
        String::from_utf8(run_in(Some(dir), args).unwrap()).unwrap().trim().to_string()
    }

    #[test]
    fn changed_files_and_review_worktree() {
        let tmp = std::env::temp_dir().join(format!("purr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));

        sh(&repo, &["init", "-q", "-b", "main"]);
        sh(&repo, &["config", "user.email", "t@t"]);
        sh(&repo, &["config", "user.name", "t"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("b.txt"), "keep\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "base"]);
        sh(&repo, &["checkout", "-qb", "feature"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        sh(&repo, &["mv", "b.txt", "c.txt"]);
        sh(&repo, &["commit", "-qam", "feat"]);
        sh(&repo, &["checkout", "-q", "main"]);

        let git = Git { root: repo.clone() };
        assert_eq!(git.current_branch().as_deref(), Some("main"));
        let feature = git.rev_parse("feature").unwrap();
        let base = git.merge_base(&git.rev_parse("main").unwrap(), &feature).unwrap();
        let files = git.changed_files(&base, &feature).unwrap();
        let summary: Vec<_> = files.iter().map(|f| (f.status.as_str(), f.path.as_str())).collect();
        assert_eq!(summary, [("M", "a.txt"), ("R", "c.txt")]);
        let blobs = git.blobs(files.iter().flat_map(|f| [f.old_blob.as_deref(), f.new_blob.as_deref()]).flatten()).unwrap();
        assert_eq!(blobs[files[0].new_blob.as_deref().unwrap()], b"two\n");
        assert_eq!(files[1].old_path.as_deref(), Some("b.txt"));

        let wt = git.ensure_worktree(&feature).unwrap();
        assert_eq!(std::fs::read_to_string(wt.join("a.txt")).unwrap(), "two\n");
        // Reused and moved to another commit on the next run.
        let wt2 = git.ensure_worktree(&base).unwrap();
        assert_eq!(wt, wt2);
        assert_eq!(std::fs::read_to_string(wt.join("a.txt")).unwrap(), "one\n");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn worktree_snapshot_leaves_index_alone() {
        let repo = std::env::temp_dir().join(format!("purr-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        sh(&repo, &["config", "user.email", "t@t"]);
        sh(&repo, &["config", "user.name", "t"]);
        std::fs::write(repo.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("gone.txt"), "bye\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "base"]);

        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        std::fs::write(repo.join("sub/new.txt"), "fresh\n").unwrap();
        std::fs::write(repo.join("debug.log"), "ignored\n").unwrap();
        let status = sh(&repo, &["status", "--porcelain"]);

        let git = Git { root: repo.clone() };
        let tree = git.worktree_tree().unwrap();
        let files = git.changed_files(&git.rev_parse("HEAD").unwrap(), &tree).unwrap();
        let summary: Vec<_> = files.iter().map(|f| (f.status.as_str(), f.path.as_str())).collect();
        assert_eq!(summary, [("M", "a.txt"), ("D", "gone.txt"), ("A", "sub/new.txt")]);
        assert_eq!(git.blobs([files[2].new_blob.as_deref().unwrap()]).unwrap().into_values().next().unwrap(), b"fresh\n");
        assert_eq!(sh(&repo, &["status", "--porcelain"]), status, "index untouched");
        assert_eq!(git.worktree_tree().unwrap(), tree, "stable when nothing changed");

        let _ = std::fs::remove_dir_all(&repo);
    }
}

use serde::Serialize;
use similar::{Algorithm, ChangeTag, TextDiff};
use std::time::Duration;

use crate::comments::Classifier;
use crate::git::ChangedFile;

const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Ctx,
    Add,
    Del,
}

/// One line of the merged (unified) view of a file. Every line of both
/// versions is present, so the UI can reveal any amount of context without a
/// round trip.
#[derive(Serialize, Debug, Clone)]
pub struct Line {
    pub kind: Kind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
    /// The whole line is a comment (see `comments.rs`).
    pub comment: bool,
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct Counts {
    pub additions: u32,
    pub deletions: u32,
    /// Of the above, how many lines are comments.
    pub comment_additions: u32,
    pub comment_deletions: u32,
}

#[derive(Serialize, Debug, Clone)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub binary: bool,
    pub too_large: bool,
    pub lines: Vec<Line>,
    /// Blocks of nearby code changes (comments excluded), the unit the explain panel works on.
    pub hunks: Vec<Hunk>,
    pub counts: Counts,
}

/// A run of changed lines (indexes into `FileDiff::lines`, inclusive), with
/// changes at most `HUNK_JOIN` unchanged lines apart merged together.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub start: usize,
    pub end: usize,
    /// Feature-side line range covered, for display.
    pub new_start: u32,
    pub new_end: u32,
}

const HUNK_JOIN: usize = 3;

pub fn hunks(lines: &[Line]) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if l.kind == Kind::Ctx || l.comment {
            continue;
        }
        match out.last_mut() {
            Some(h) if i - h.end <= HUNK_JOIN + 1 => h.end = i,
            _ => out.push(Hunk { start: i, end: i, new_start: 0, new_end: 0 }),
        }
    }
    // Nearest feature-side line number of code (not comments) among the indexes.
    fn first_new(lines: &[Line], mut idx: impl Iterator<Item = usize>) -> Option<u32> {
        idx.find_map(|j| lines[j].new.filter(|_| !lines[j].comment))
    }
    for h in &mut out {
        h.new_start = first_new(lines, h.start..=h.end).or_else(|| first_new(lines, (0..h.start).rev())).unwrap_or(1);
        h.new_end = first_new(lines, (h.start..=h.end).rev()).unwrap_or(h.new_start);
    }
    out
}

/// Blob ids to read for a file (submodule entries have no blob).
pub fn blob_ids(f: &ChangedFile) -> impl Iterator<Item = &str> {
    [(&f.old_blob, &f.old_mode), (&f.new_blob, &f.new_mode)]
        .into_iter()
        .filter(|(_, mode)| mode.as_str() != "160000")
        .filter_map(|(b, _)| b.as_deref())
}

/// Content of one side, given blobs already read in bulk.
pub fn side(blobs: &std::collections::HashMap<String, Vec<u8>>, blob: Option<&str>, mode: &str) -> Vec<u8> {
    match blob {
        None => Vec::new(),
        Some(sha) if mode == "160000" => format!("Subproject commit {sha}\n").into_bytes(),
        Some(sha) => blobs.get(sha).cloned().unwrap_or_default(),
    }
}

pub fn build(f: &ChangedFile, old: &[u8], new: &[u8]) -> FileDiff {
    let mut fd = FileDiff {
        path: f.path.clone(),
        old_path: f.old_path.clone(),
        status: f.status.clone(),
        binary: false,
        too_large: false,
        lines: Vec::new(),
        hunks: Vec::new(),
        counts: Counts::default(),
    };
    if is_binary(old) || is_binary(new) {
        fd.binary = true;
    } else if old.len() > MAX_BYTES || new.len() > MAX_BYTES {
        fd.too_large = true;
    } else {
        fd.lines = diff_lines(&String::from_utf8_lossy(old), &String::from_utf8_lossy(new));
        mark_comments(&f.path, &mut fd.lines);
        fd.hunks = hunks(&fd.lines);
        for l in &fd.lines {
            let c = &mut fd.counts;
            match l.kind {
                Kind::Add => (c.additions += 1, c.comment_additions += l.comment as u32),
                Kind::Del => (c.deletions += 1, c.comment_deletions += l.comment as u32),
                Kind::Ctx => ((), ()),
            };
        }
    }
    fd
}

/// Classify comments on each version separately, so block-comment state
/// follows the real file on both sides.
fn mark_comments(path: &str, lines: &mut [Line]) {
    let (mut old, mut new) = (Classifier::new(path), Classifier::new(path));
    for l in lines {
        let o = l.old.is_some() && old.is_comment(&l.text);
        let n = l.new.is_some() && new.is_comment(&l.text);
        l.comment = match l.kind {
            Kind::Del => o,
            _ => n,
        };
    }
}

fn is_binary(b: &[u8]) -> bool {
    b[..b.len().min(8000)].contains(&0)
}

pub fn diff_lines(old: &str, new: &str) -> Vec<Line> {
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .timeout(Duration::from_secs(2))
        .diff_lines(old, new);
    diff.iter_all_changes()
        .map(|c| Line {
            kind: match c.tag() {
                ChangeTag::Equal => Kind::Ctx,
                ChangeTag::Insert => Kind::Add,
                ChangeTag::Delete => Kind::Del,
            },
            old: c.old_index().map(|i| i as u32 + 1),
            new: c.new_index().map(|i| i as u32 + 1),
            text: c.value().trim_end_matches('\n').trim_end_matches('\r').to_string(),
            comment: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_view_keeps_both_sides() {
        let lines = diff_lines("a\nb\nc\n", "a\nB\nc\nd\n");
        let kinds: Vec<_> = lines.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [Kind::Ctx, Kind::Del, Kind::Add, Kind::Ctx, Kind::Add]);
        assert_eq!(lines[1].old, Some(2));
        assert_eq!(lines[2].new, Some(2));
        assert_eq!(lines[4].new, Some(4));
        assert_eq!(lines[4].text, "d");
    }

    #[test]
    fn comments_are_counted_and_never_form_hunks() {
        let f = ChangedFile {
            path: "a.rs".into(), old_path: None, status: "M".into(), old_blob: None, new_blob: None,
            old_mode: "100644".into(), new_mode: "100644".into(), additions: None, deletions: None,
            comment_additions: None, comment_deletions: None, binary: false,
        };
        let d = build(&f, b"fn a() {}\n", b"// AI says hi\n/* block\n   more */\nfn a() {}\nfn b() {}\n");
        let c = &d.counts;
        assert_eq!((c.additions, c.comment_additions, c.deletions), (4, 3, 0));
        assert_eq!(d.hunks.len(), 1);
        assert_eq!(d.hunks[0].new_start, 5);
    }

    #[test]
    fn nearby_changes_form_one_hunk() {
        let old: String = (1..=30).map(|i| format!("l{i}\n")).collect();
        let new = old.replace("l2\n", "L2\n").replace("l5\n", "L5\n").replace("l20\n", "L20\n");
        let h = hunks(&diff_lines(&old, &new));
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].new_start, h[0].new_end), (2, 5));
        assert_eq!((h[1].new_start, h[1].new_end), (20, 20));
    }
}

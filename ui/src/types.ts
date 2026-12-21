export type ChangedFile = {
  path: string;
  old_path: string | null;
  status: string; // A M D R C T
  old_blob: string | null;
  new_blob: string | null;
  old_mode: string;
  new_mode: string;
  additions: number | null;
  deletions: number | null;
  comment_additions: number | null;
  comment_deletions: number | null;
  binary: boolean;
};

export type Session = {
  repo_root: string;
  repo_name: string;
  feature: string;
  base: string;
  feature_sha: string;
  base_sha: string;
  merge_base: string;
  /** Reviewing the working tree (`purr -u`); feature_sha is then a tree id. */
  uncommitted: boolean;
  files: ChangedFile[];
  exclude: string[];
  cli_exclude: string[];
  context_lines: number;
  hide_removed: boolean;
  wrap: boolean;
  full_file: boolean;
  hide_comments: boolean;
  appearance: "dark" | "light" | "auto";
  dark_theme: string;
  light_theme: string;
  editor: string;
  explain_label: string;
  explain_open: boolean;
  explain_section_lines: number;
};

export type Line = {
  kind: "ctx" | "add" | "del";
  old: number | null;
  new: number | null;
  text: string;
  /** The whole line is a comment. */
  comment: boolean;
};

export type FileDiff = {
  path: string;
  old_path: string | null;
  status: string;
  binary: boolean;
  too_large: boolean;
  lines: Line[];
  hunks: Hunk[];
  counts: { additions: number; deletions: number; comment_additions: number; comment_deletions: number };
};

/** A block of nearby changes; start/end index into FileDiff.lines (inclusive). */
export type Hunk = { start: number; end: number; new_start: number; new_end: number };

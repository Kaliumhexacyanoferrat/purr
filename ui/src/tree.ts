// Folder tree for the file list, like GitHub's PR file tree: folders first,
// then files, both alphabetical; folders with a single subfolder and no files
// are merged into one row ("src/components").

export type TreeRow<F> =
  | { kind: "dir"; path: string; name: string; depth: number; files: F[] }
  | { kind: "file"; path: string; name: string; depth: number; file: F };

type Dir<F> = { dirs: Map<string, Dir<F>>; files: { name: string; file: F }[] };

/** Compare paths in tree order: at each level a folder sorts before a file. */
export function treeOrder(a: string, b: string): number {
  const x = a.split("/"), y = b.split("/");
  for (let i = 0; ; i++) {
    const xDir = i < x.length - 1, yDir = i < y.length - 1;
    if (xDir !== yDir) return xDir ? -1 : 1;
    if (x[i] !== y[i]) return x[i] < y[i] ? -1 : 1;
    if (!xDir) return 0;
  }
}

/** Every row of the tree, in display order, collapsed or not. */
export function buildTree<F>(files: F[], pathOf: (f: F) => string): TreeRow<F>[] {
  const root: Dir<F> = { dirs: new Map(), files: [] };
  for (const f of files) {
    const parts = pathOf(f).split("/");
    let d = root;
    for (const p of parts.slice(0, -1)) {
      let next = d.dirs.get(p);
      if (!next) d.dirs.set(p, (next = { dirs: new Map(), files: [] }));
      d = next;
    }
    d.files.push({ name: parts[parts.length - 1], file: f });
  }

  const rows: TreeRow<F>[] = [];
  const all = (d: Dir<F>): F[] => [...[...d.dirs.values()].flatMap(all), ...d.files.map((x) => x.file)];
  const walk = (d: Dir<F>, prefix: string, depth: number) => {
    for (const name of [...d.dirs.keys()].sort()) {
      let label = name, sub = d.dirs.get(name)!;
      while (sub.files.length === 0 && sub.dirs.size === 1) {
        const [n, s] = [...sub.dirs][0];
        label += "/" + n;
        sub = s;
      }
      const path = prefix + label + "/";
      rows.push({ kind: "dir", path, name: label, depth, files: all(sub) });
      walk(sub, path, depth + 1);
    }
    for (const { name, file } of [...d.files].sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))) {
      rows.push({ kind: "file", path: prefix + name, name, depth, file });
    }
  };
  walk(root, "", 0);
  return rows;
}

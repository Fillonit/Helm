import type { DiffStat, FileChange } from "./protocol";

export interface FileGroup {
  dir: string;
  files: FileChange[];
}

/**
 * Group changed files by their parent directory, preserving the backend's
 * path ordering. Root-level files land in a group whose `dir` is "" (rendered
 * as a "root" header by the panel). Because the backend returns files sorted by
 * path, same-directory files are contiguous and groups appear in path order.
 */
export function groupByDirectory(files: FileChange[]): FileGroup[] {
  const groups: FileGroup[] = [];
  const byDir = new Map<string, FileGroup>();
  for (const file of files) {
    const slash = file.path.lastIndexOf("/");
    const dir = slash === -1 ? "" : file.path.slice(0, slash);
    let group = byDir.get(dir);
    if (!group) {
      group = { dir, files: [] };
      byDir.set(dir, group);
      groups.push(group);
    }
    group.files.push(file);
  }
  return groups;
}

/** The filename (last path segment) of a changed file. */
export function fileName(path: string): string {
  const slash = path.lastIndexOf("/");
  return slash === -1 ? path : path.slice(slash + 1);
}

/** Sum additions/deletions across a set of changed files. */
export function diffTotals(files: FileChange[]): DiffStat {
  return files.reduce<DiffStat>(
    (acc, f) => ({
      additions: acc.additions + f.additions,
      deletions: acc.deletions + f.deletions,
    }),
    { additions: 0, deletions: 0 },
  );
}

/**
 * Truncate a long string with an ellipsis in the middle, keeping both the
 * leading context and the trailing (most-specific) segment visible. Used for
 * directory-group headers so a deep path stays recognisable at both ends.
 */
export function middleEllipsis(value: string, max = 36): string {
  if (value.length <= max) return value;
  const keep = max - 1; // room for the ellipsis
  const head = Math.ceil(keep / 2);
  const tail = Math.floor(keep / 2);
  return `${value.slice(0, head)}…${value.slice(value.length - tail)}`;
}

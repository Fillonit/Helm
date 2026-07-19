//! Discovery of slash commands and skills for the composer autocomplete.
//!
//! Scans a workspace's worktree and the user's home directory for custom
//! commands (`*.md` under `.claude/commands/`, recursive) and skills
//! (`.claude/skills/<name>/SKILL.md`), merges them with a curated list of
//! built-ins, dedupes by name (worktree > home > built-in), and sorts by name.
//! Every filesystem access is best-effort: a missing or unreadable directory
//! contributes nothing rather than failing the whole scan.

use helm_protocol::SlashCommand;
use std::collections::BTreeMap;
use std::path::Path;

/// Built-in commands that ship with the agent CLIs and can't be enumerated from
/// the filesystem, so they're a static curated list.
const BUILTINS: &[&str] = &[
    "init",
    "review",
    "compact",
    "clear",
    "help",
    "model",
    "agents",
    "mcp",
    "cost",
    "resume",
    "release-notes",
    "config",
    "doctor",
    "skills",
];

/// Scan the given worktree and home directory for slash commands and skills.
///
/// Precedence (highest wins on a name collision): worktree > home > built-in.
/// `home` is optional so callers that can't resolve a home dir still get the
/// worktree entries and built-ins.
pub fn scan(worktree: &Path, home: Option<&Path>) -> Vec<SlashCommand> {
    // Insert in ascending-precedence order into a name-keyed map so later
    // inserts overwrite earlier ones; BTreeMap keeps the result sorted by name.
    let mut by_name: BTreeMap<String, SlashCommand> = BTreeMap::new();

    for name in BUILTINS {
        by_name.insert(
            (*name).to_string(),
            SlashCommand {
                name: (*name).to_string(),
                kind: "builtin".into(),
                description: None,
            },
        );
    }

    for base in home.into_iter().chain(std::iter::once(worktree)) {
        let claude = base.join(".claude");
        for cmd in scan_commands(&claude.join("commands")) {
            by_name.insert(cmd.name.clone(), cmd);
        }
        for skill in scan_skills(&claude.join("skills")) {
            by_name.insert(skill.name.clone(), skill);
        }
    }

    by_name.into_values().collect()
}

/// Recursively collect `*.md` files under `commands/`. The command name is the
/// path relative to `commands/` without the `.md` suffix, with path separators
/// replaced by `:` (e.g. `db/migrate.md` -> `db:migrate`).
fn scan_commands(commands_dir: &Path) -> Vec<SlashCommand> {
    let mut out = Vec::new();
    collect_commands(commands_dir, commands_dir, &mut out, 0);
    out
}

/// Defense-in-depth cap on how deep the command walk recurses. Real command
/// trees are shallow; anything deeper is almost certainly pathological.
const MAX_COMMAND_DEPTH: usize = 16;

fn collect_commands(root: &Path, dir: &Path, out: &mut Vec<SlashCommand>, depth: usize) {
    if depth > MAX_COMMAND_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // Never follow symlinks: a symlink cycle in `.claude/commands`
        // (e.g. `loop -> ..`) would otherwise recurse without bound and
        // overflow the stack, crashing helmd. `file_type()` reports the
        // link itself (like `symlink_metadata`), not its target.
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_commands(root, &path, out, depth + 1);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel = rel.with_extension("");
        let name = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join(":");
        if name.is_empty() {
            continue;
        }
        out.push(SlashCommand {
            name,
            kind: "command".into(),
            description: parse_description(&path),
        });
    }
}

/// Collect skills: each immediate subdirectory of `skills/` containing a
/// `SKILL.md` file. The skill name is the subdirectory name.
fn scan_skills(skills_dir: &Path) -> Vec<SlashCommand> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(skills_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        out.push(SlashCommand {
            name: name.to_string(),
            kind: "skill".into(),
            description: parse_description(&skill_md),
        });
    }
    out
}

/// Best-effort parse of a `description:` field from a leading YAML frontmatter
/// block (`---` ... `description: X` ... `---`) at the top of the file. Returns
/// `None` if the file can't be read, has no frontmatter, or has no description.
fn parse_description(path: &Path) -> Option<String> {
    use std::io::Read;
    // Read only a bounded prefix: frontmatter lives at the very top, so a
    // huge/malicious `.md` under a scanned `.claude/` must not be slurped
    // whole into memory. 4 KiB comfortably covers any real frontmatter block.
    const MAX_BYTES: u64 = 4096;
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    let content = String::from_utf8_lossy(&buf);
    let mut lines = content.lines();
    if lines.next().map(str::trim) != Some("---") {
        return None;
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("description:") {
            let value = rest.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_finds_commands_and_skills_with_builtins_and_dedup() {
        let worktree = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();

        // A worktree command with a frontmatter description.
        let cmds = worktree.path().join(".claude/commands");
        std::fs::create_dir_all(cmds.join("db")).unwrap();
        std::fs::write(
            cmds.join("foo.md"),
            "---\ndescription: Do the foo thing\n---\nbody\n",
        )
        .unwrap();
        // A nested command exercising the `:` name derivation.
        std::fs::write(cmds.join("db/migrate.md"), "no frontmatter here\n").unwrap();

        // A worktree skill.
        let skill = worktree.path().join(".claude/skills/bar");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: bar\ndescription: The bar skill\n---\n",
        )
        .unwrap();

        // A home command whose name collides with a built-in ("review") — the
        // home entry must win over the built-in.
        let home_cmds = home.path().join(".claude/commands");
        std::fs::create_dir_all(&home_cmds).unwrap();
        std::fs::write(
            home_cmds.join("review.md"),
            "---\ndescription: Custom review\n---\n",
        )
        .unwrap();

        let result = scan(worktree.path(), Some(home.path()));

        let get = |n: &str| result.iter().find(|c| c.name == n);

        let foo = get("foo").expect("foo command present");
        assert_eq!(foo.kind, "command");
        assert_eq!(foo.description.as_deref(), Some("Do the foo thing"));

        let migrate = get("db:migrate").expect("nested command present");
        assert_eq!(migrate.kind, "command");
        assert_eq!(migrate.description, None);

        let bar = get("bar").expect("bar skill present");
        assert_eq!(bar.kind, "skill");
        assert_eq!(bar.description.as_deref(), Some("The bar skill"));

        // Built-ins are present.
        assert_eq!(get("clear").map(|c| c.kind.as_str()), Some("builtin"));

        // Home command overrides the built-in of the same name.
        let review = get("review").expect("review present");
        assert_eq!(review.kind, "command");
        assert_eq!(review.description.as_deref(), Some("Custom review"));

        // Sorted by name.
        let mut sorted = result.clone();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(result, sorted);
    }

    // A symlink cycle inside `.claude/commands` must not send the walk into
    // unbounded recursion (stack overflow → helmd crash). The scan must
    // terminate and still surface the real command.
    #[cfg(unix)]
    #[test]
    fn scan_skips_symlinked_command_dirs() {
        let worktree = tempfile::tempdir().unwrap();
        let cmds = worktree.path().join(".claude/commands");
        std::fs::create_dir_all(&cmds).unwrap();
        std::fs::write(cmds.join("real.md"), "body\n").unwrap();
        // `loop -> ..` is a cycle: following it would recurse without bound.
        std::os::unix::fs::symlink("..", cmds.join("loop")).unwrap();

        let result = scan(worktree.path(), None);

        assert!(result.iter().any(|c| c.name == "real"));
        // The symlinked dir contributes nothing.
        assert!(!result.iter().any(|c| c.name.starts_with("loop")));
    }

    #[test]
    fn scan_missing_claude_dir_yields_only_builtins() {
        let worktree = tempfile::tempdir().unwrap();
        let result = scan(worktree.path(), None);
        assert_eq!(result.len(), BUILTINS.len());
        assert!(result.iter().all(|c| c.kind == "builtin"));
    }
}

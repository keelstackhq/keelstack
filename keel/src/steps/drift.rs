//! `keel migrate --drift seed|take|keep`: settle the owned files the owner edited or deleted
//! before the update, so `splice check` ends clean and no local line is lost (spec §5 migrate).
//!
//! The splice calls live in `migrate.rs`; this file holds the decisions and the text work.
use serde::Serialize;

/// What `--drift` does with a drifted path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Seed,
    Take,
    Keep,
}

impl Mode {
    /// An empty string is the default (`seed`); clap already rejects anything else.
    pub fn parse(s: &str) -> Mode {
        match s {
            "take" => Mode::Take,
            "keep" => Mode::Keep,
            _ => Mode::Seed,
        }
    }
}

/// One settled path, listed in the JSON `drift` array and the PR body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Moved {
    pub path: String,
    /// `moved` (local lines went to the seed file, the owned file is the template's),
    /// `restored` (a deleted owned file came back), `excluded` (channel file left to the owner),
    /// `taken` (template side forced).
    pub action: String,
    pub moved_lines: usize,
    /// The seed file that received the lines (only for `moved`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<String>,
}

/// The seed file the template names for an owned file: `<dir>/CLAUDE.md` (`CLAUDE.md` at the root).
pub fn seed_path(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/CLAUDE.md"),
        None => "CLAUDE.md".into(),
    }
}

/// Only Markdown files are seeded: their added lines are notes that fit under a heading of the
/// seed file. A drifted file of any other kind (a workflow, source, TOML) cannot be moved line by
/// line, so `--drift seed` leaves every owned main file to the owner then.
pub fn seedable(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".md")
}

/// The lines of `local` that the template's `restored` text does not have and that `seed` does
/// not hold yet: what must move so none is lost. A real line diff (longest common subsequence of
/// the trimmed, non-blank lines), so a line the owner added that also exists elsewhere in the
/// template, or a second copy of one, still moves; blank lines are ignored.
pub fn lines_to_move(local: &str, restored: &str, seed: &str) -> Vec<String> {
    let norm = |t: &'_ str| -> Vec<(String, String)> {
        t.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| (l.trim().to_string(), l.to_string()))
            .collect()
    };
    let (a, b) = (norm(local), norm(restored));
    // lcs[i][j]: length of the LCS of a[i..] and b[j..].
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i].0 == b[j].0 {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut added: Vec<&(String, String)> = Vec::new();
    while i < a.len() {
        if j < b.len() && a[i].0 == b[j].0 {
            i += 1;
            j += 1;
        } else if j < b.len() && lcs[i][j + 1] >= lcs[i + 1][j] {
            j += 1;
        } else {
            added.push(&a[i]);
            i += 1;
        }
    }
    let in_seed = |l: &str| seed.lines().any(|t| t.trim() == l);
    let mut out: Vec<String> = Vec::new();
    for (t, raw) in added {
        if in_seed(t) || out.iter().any(|o| o.trim() == t) {
            continue;
        }
        out.push(raw.clone());
    }
    out
}

/// The seed text with the moved lines appended under a heading naming their origin.
pub fn append_to_seed(seed: &str, from: &str, lines: &[String]) -> String {
    let mut s = seed.to_string();
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    if !s.is_empty() {
        s.push('\n');
    }
    s.push_str(&format!("## Local notes moved from {from}\n\n"));
    for l in lines {
        s.push_str(l);
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seed_file_is_next_to_the_owned_one() {
        assert_eq!(seed_path("AGENTS.md"), "CLAUDE.md");
        assert_eq!(seed_path("a/b/AGENTS.md"), "a/b/CLAUDE.md");
    }

    #[test]
    fn only_lines_the_template_and_the_seed_lack_move() {
        let local = "# t\nrule\n\nmine\n  mine  \nalready\n";
        let got = lines_to_move(local, "# t\nrule\n", "already\n");
        assert_eq!(got, vec!["mine".to_string()]);
    }

    #[test]
    fn a_line_diff_keeps_an_added_copy_of_a_template_line() {
        // "rule" is in the template once; the owner's second copy and the line they added after
        // the template's last line are both new, in a whole-line lookup neither would move.
        let local = "# t
rule
note
rule
";
        let got = lines_to_move(
            local,
            "# t
rule
",
            "",
        );
        assert_eq!(got, vec!["note".to_string(), "rule".to_string()]);
        let local = "# t
rule
rule
extra
";
        // Dedup is by text: one "rule" is the template's, the other moves once.
        assert_eq!(
            lines_to_move(
                local,
                "# t
rule
",
                ""
            ),
            vec!["rule".to_string(), "extra".to_string()]
        );
    }

    #[test]
    fn only_markdown_is_seeded() {
        assert!(seedable("AGENTS.md") && seedable("docs/A.MD"));
        for p in [".github/workflows/ci.yml", "src/main.rs", "Makefile"] {
            assert!(!seedable(p), "{p}");
        }
    }

    #[test]
    fn append_keeps_the_seed_and_names_the_origin() {
        let t = append_to_seed("# seed", "x/AGENTS.md", &["a".into(), "b".into()]);
        assert_eq!(
            t,
            "# seed\n\n## Local notes moved from x/AGENTS.md\n\na\nb\n"
        );
        assert!(append_to_seed("", "A", &["a".into()]).starts_with("## Local"));
    }

    #[test]
    fn the_mode_defaults_to_seed() {
        assert_eq!(Mode::parse(""), Mode::Seed);
        assert_eq!(Mode::parse("take"), Mode::Take);
        assert_eq!(Mode::parse("keep"), Mode::Keep);
    }
}

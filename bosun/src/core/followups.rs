//! The rolling follow-ups issue (D-028, spec section 19): the non-blocking findings of review
//! verdicts, one unchecked item each, in the body of one open issue labelled `bosun:followups`.
//! Pure text logic; `cli::followups` does the GitHub I/O.

use crate::core::verdict::{Finding, Verdict};

/// Label of the one rolling issue.
pub const LABEL: &str = "bosun:followups";
/// Title of the rolling issue.
pub const TITLE: &str = "Follow-ups (non-blocking findings)";
/// Opening text of a new rolling issue.
pub const HEADER: &str = "Non-blocking review findings (D-028), one item per finding. The next PR in the area picks an item up and ticks it; the next `bosun followups add` drops ticked items and appends new ones. Do not delete open items (a removed item is added again when its verdict is added again).\n\n";

const OPEN: &str = "- [ ] ";
const DONE: &str = "- [x] ";
const DONE_UPPER: &str = "- [X] ";

fn is_done(line: &str) -> bool {
    line.starts_with(DONE) || line.starts_with(DONE_UPPER)
}
const MAX_CLAIM: usize = 200;
/// The longest body bosun writes (GitHub's limit is 65536 characters).
pub const MAX_BODY: usize = 60_000;

/// The rank of a severity: blocker 3, major 2, minor 1, nit 0.
fn rank(severity: &str) -> u8 {
    match severity {
        "blocker" => 3,
        "major" => 2,
        "minor" => 1,
        _ => 0,
    }
}

/// The findings of `v` below the blocking level: with `block_on_blocker` everything but a
/// blocker, else minor and nit only.
pub fn non_blocking(v: &Verdict, block_on_blocker: bool) -> Vec<&Finding> {
    let level = if block_on_blocker { 3 } else { 2 };
    v.findings
        .iter()
        .filter(|f| rank(&f.severity) < level)
        .collect()
}

/// One line of text from untrusted finding text: no newline, no marker, no backtick fence.
fn one_line(text: &str, max: usize) -> String {
    let flat: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("<!--", "<!-\u{200b}-")
        .replace("-->", "-\u{200b}->")
        // A zero-width space after `@` keeps a finding from notifying a user or team.
        .replace('@', "@\u{200b}");
    flat.chars().take(max).collect()
}

/// The text of an item (what dedupe compares): `#PR file:line [severity] claim`.
pub fn item_text(pr: u64, f: &Finding) -> String {
    let at = match (f.file.trim(), f.line) {
        ("", _) => "-".to_string(),
        (file, Some(line)) => format!("{}:{line}", one_line(file, 120)),
        (file, None) => one_line(file, 120),
    };
    format!(
        "#{pr} {at} [{}] {}",
        f.severity,
        one_line(&f.claim, MAX_CLAIM)
    )
}

/// The item texts already in `body`, ticked or not.
pub fn existing(body: &str) -> Vec<&str> {
    body.lines()
        .filter_map(|l| {
            l.strip_prefix(OPEN)
                .or_else(|| l.strip_prefix(DONE))
                .or_else(|| l.strip_prefix(DONE_UPPER))
        })
        .collect()
}

/// The unchecked items of `body`, in order.
pub fn open_items(body: &str) -> Vec<&str> {
    body.lines().filter_map(|l| l.strip_prefix(OPEN)).collect()
}

/// The PR an item text starts with (`#12 ...`).
pub fn item_pr(text: &str) -> Option<u64> {
    text.strip_prefix('#')?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The path of an item text (`#PR path[:line] [severity] claim`), or `None` when it names none (`-`).
pub fn item_path(text: &str) -> Option<&str> {
    let at = text.split_whitespace().nth(1)?;
    if at == "-" {
        return None;
    }
    // `path:line`: drop the line when what follows the last colon is a number.
    Some(match at.rsplit_once(':') {
        Some((p, l)) if !l.is_empty() && l.bytes().all(|b| b.is_ascii_digit()) => p,
        _ => at,
    })
}

/// A short stable id of an item: 8 hex digits (FNV-1a) of its text without the zero-width
/// spaces that neutralise `@`, so the id does not change with that escaping.
pub fn item_id(text: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in text.replace('\u{200b}', "").bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

/// Whether `path` is the folder `area` or lies under it (`bosun` matches `bosun/a.rs`, not `bosunx/a.rs`).
pub fn in_area(path: &str, area: &str) -> bool {
    let area = area.trim_end_matches('/');
    area.is_empty() || path == area || path.starts_with(&format!("{area}/"))
}

/// The top-level folder of a path (the whole name for a root file).
pub fn top_area(path: &str) -> &str {
    path.split('/').next().unwrap_or(path)
}

/// `body` with the item `id` ticked (`- [x]`, with ` (done in #N)` when `pr` is given): the new
/// body and whether it changed. `None` when no item (open or ticked) has that id. A ticked item
/// is left as is.
pub fn tick(body: &str, id: &str, pr: Option<u64>) -> Option<(String, bool)> {
    let mut found = false;
    let mut changed = false;
    let mut out: Vec<String> = Vec::new();
    for line in body.lines() {
        let open = line.strip_prefix(OPEN);
        let item = open
            .or_else(|| line.strip_prefix(DONE))
            .or_else(|| line.strip_prefix(DONE_UPPER));
        match item {
            Some(t) if !changed && item_id(t.split(" (done in #").next().unwrap_or(t)) == id => {
                found = true;
                if open.is_some() {
                    changed = true;
                    let note = pr.map(|n| format!(" (done in #{n})")).unwrap_or_default();
                    out.push(format!("{DONE}{t}{note}"));
                    continue;
                }
                out.push(line.to_string());
            }
            _ => out.push(line.to_string()),
        }
    }
    if !found {
        return None;
    }
    let mut text = out.join("\n");
    if body.ends_with('\n') {
        text.push('\n');
    }
    Some((text, changed))
}

/// `body` with the ticked items dropped and the items of `texts` not yet open in it appended,
/// and the texts that were new. A ticked item is done: adding its verdict again re-adds it.
pub fn append(body: &str, texts: &[String]) -> (String, Vec<String>) {
    let kept: Vec<&str> = body.lines().filter(|l| !is_done(l)).collect();
    let body = kept.join("\n");
    let body = body.as_str();
    // Items written before `@` was neutralised hold a raw `@name`: compare without the spaces.
    let plain = |s: &str| s.replace('\u{200b}', "");
    let have: Vec<String> = open_items(body).into_iter().map(plain).collect();
    let mut fresh: Vec<String> = Vec::new();
    for t in texts {
        if !have.contains(&plain(t)) && !fresh.iter().any(|f| plain(f) == plain(t)) {
            fresh.push(t.clone());
        }
    }
    let mut out = body.trim_end().to_string();
    for t in &fresh {
        out.push_str(&format!("\n{OPEN}{t}"));
    }
    out.push('\n');
    (out, fresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_skips_an_already_ticked_duplicate() {
        let id = item_id("same");
        let body = format!("{DONE}same\n{OPEN}same\n");
        let (out, changed) = tick(&body, &id, None).unwrap();
        assert!(changed);
        assert_eq!(out, format!("{DONE}same\n{DONE}same\n"));
    }

    fn f(sev: &str, claim: &str) -> Finding {
        Finding {
            severity: sev.into(),
            file: "a.rs".into(),
            line: Some(3),
            claim: claim.into(),
            evidence: "e".into(),
        }
    }

    fn v(findings: Vec<Finding>) -> Verdict {
        Verdict {
            pr: 5,
            head_sha: "h".into(),
            verdict: "approve".into(),
            confidence: 0.9,
            findings,
            lessons_hit: vec![],
            escalate_risk: false,
            chunks_reviewed: vec![],
        }
    }

    #[test]
    fn the_blocking_level_follows_block_on() {
        let x = v(vec![
            f("blocker", "a"),
            f("major", "b"),
            f("minor", "c"),
            f("nit", "d"),
        ]);
        let sev = |b| {
            non_blocking(&x, b)
                .iter()
                .map(|f| f.severity.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(sev(false), ["minor", "nit"]);
        assert_eq!(sev(true), ["major", "minor", "nit"]);
    }

    #[test]
    fn items_are_one_line_and_cannot_carry_a_marker() {
        let t = item_text(5, &f("minor", "line one\nline <!-- bosun:x --> two"));
        assert!(
            !t.contains('\n') && !t.contains("<!--") && !t.contains("-->"),
            "{t}"
        );
        assert!(t.starts_with("#5 a.rs:3 [minor] line one line"), "{t}");
        assert_eq!(item_pr(&t), Some(5));
    }

    #[test]
    fn mentions_are_neutralised() {
        let t = item_text(5, &f("minor", "ask @octocat and @org/team"));
        assert!(!t.contains("@o") && !t.contains("@o"), "{t}");
        assert!(t.contains("@\u{200b}octocat"), "{t}");
    }

    #[test]
    fn append_drops_ticked_items_and_dedupes_open_and_repeated_ones() {
        let body = "head\n\n- [x] #5 a.rs:3 [minor] done\n- [ ] #5 a.rs:3 [nit] open\n";
        let texts: Vec<String> = [
            "#5 a.rs:3 [nit] open",
            "#6 b.rs:1 [nit] new",
            "#6 b.rs:1 [nit] new",
        ]
        .map(String::from)
        .into();
        let body = format!("{body}- [X] #7 up.rs:1 [nit] upper\n");
        let (out, fresh) = append(&body, &texts);
        assert_eq!(fresh, ["#6 b.rs:1 [nit] new"]);
        assert!(!out.contains("[x]") && out.starts_with("head"), "{out}");
        assert_eq!(
            open_items(&out),
            ["#5 a.rs:3 [nit] open", "#6 b.rs:1 [nit] new"]
        );
        assert_eq!(append(&out, &texts).1.len(), 0);
    }
}

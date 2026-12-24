//! Which places of interpreter code are straight-line: statements that run once, in the order
//! they are written. Everything it is not sure of (indented lines, brackets, strings, comments,
//! a line with a keyword of a loop, branch or function, and what follows a block whose end it
//! cannot see) is not, and the reader then counts every value of a name.

use std::sync::LazyLock;

use regex::Regex;

/// Where the code starts in a command: `-c '`, `-e "`, a heredoc.
static OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"\s-{1,2}(?:[A-Za-z]*[cep]|eval|print)[ \t=]*(['"])|<<-?\s*['"\\]?[A-Za-z_]\w*['"]?[^\n]*\n"#,
    )
    .expect("static regex")
});
const BLOCKS: &str = "for|foreach|while|until|if|unless|else|elif|elsif|elseif|do|switch|match|case|when|\
    try|except|catch|rescue|finally|ensure|begin|with|def|class|module|function|func|fn|sub|loop";
/// A line whose statements may run never, later or more than once.
static BRANCHES: LazyLock<Regex> = LazyLock::new(|| {
    let words = "lambda|proc|and|or|async|each|map|forEach|then";
    Regex::new(&format!(r"\b(?:{BLOCKS}|{words})\b|=>|->|\?|&&|\|\|")).expect("static regex")
});
/// A line that opens a block.
static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^\W*(?:async\s+)?(?:{BLOCKS})\b|\bdo\b")).expect("static regex")
});

#[derive(Clone, Copy, PartialEq)]
enum Place {
    No,
    /// Inside the parentheses of a statement: a call there runs with it.
    Inner,
    Statement,
}

pub(super) struct Straight(Vec<Place>);

impl Straight {
    pub(super) fn new(code: &str) -> Straight {
        let mut places = vec![Place::No; code.len()];
        let mut opens = OPEN.captures_iter(code);
        let (from, quote) = match (opens.next(), opens.next()) {
            (None, _) => (0, None),
            (Some(m), None) => (
                m.get(0).map_or(0, |m| m.end()),
                m.get(1).map(|q| q.as_str()),
            ),
            // Which program a place is in is not told apart.
            _ => return Straight(places),
        };
        scan(code.as_bytes(), from, quote == Some("'"), &mut places);
        Straight(places)
    }

    /// Whether the statement at `at` runs once and in order.
    pub(super) fn statement(&self, at: usize) -> bool {
        self.0.get(at) == Some(&Place::Statement)
    }

    /// The same for a call, which may be an argument of its statement.
    pub(super) fn call(&self, at: usize) -> bool {
        self.0.get(at).is_some_and(|p| *p != Place::No)
    }
}

/// Marks the places of the code from `i` on. `single`: a shell word in single quotes, which end
/// it (`'\''` is a quote of the code).
fn scan(b: &[u8], mut i: usize, single: bool, places: &mut [Place]) {
    // The brackets open, the lines of the statement without strings, and where it starts.
    let (mut open, mut line, mut start) = (Vec::new(), String::new(), i);
    let has = |i: usize, s: &[u8]| b[i.min(b.len())..].starts_with(s);
    // Ends a statement; whether later ones can be told.
    let flush = |places: &mut [Place], line: &mut String, from: usize, to: usize, closed: bool| {
        let indented = b.get(from).is_some_and(|c| matches!(c, b' ' | b'\t'));
        if indented || !closed || BRANCHES.is_match(line) {
            places[from..to].fill(Place::No);
        }
        let ends = line.trim_end().ends_with([':', '}']);
        let clear = line.trim().is_empty() || ends || !BLOCK.is_match(line);
        line.clear();
        closed && clear
    };
    while i < b.len() {
        let c = b[i];
        let quote = match c {
            b'\'' if single && has(i, b"'\\''") => 4,
            b'\'' if single => break,
            b'"' | b'`' | b'\'' => 1,
            _ => 0,
        };
        if quote > 0 {
            let one = &b[i..i + quote];
            let triple = one.repeat(3);
            let end = if has(i, &triple) { &triple[..] } else { one };
            line.push('"');
            i += end.len();
            while i < b.len() && !has(i, end) {
                let over = end.len() == quote && c != b'`' && b[i] == b'\n';
                if over || single && b[i] == b'\'' && !has(i, b"'\\''") {
                    // No string of this code: nothing after it can be told.
                    flush(places, &mut line, start, i, open.is_empty());
                    return;
                }
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += end.len();
            continue;
        }
        if c == b'#' || has(i, b"//") {
            while i < b.len() && b[i] != b'\n' && !(single && b[i] == b'\'') {
                i += 1;
            }
            continue;
        }
        if has(i, b"/*") {
            let end = b[i..].windows(2).position(|w| w == b"*/");
            i = end.map_or(b.len(), |n| i + n + 2);
            continue;
        }
        match c {
            b'\\' => {
                i += 2;
                continue;
            }
            b'\n' if open.is_empty() => {
                if !flush(places, &mut line, start, i, true) {
                    return;
                }
                (i, start) = (i + 1, i + 1);
                continue;
            }
            b'(' | b'[' | b'{' => open.push(c),
            b')' | b']' | b'}' => {
                open.pop();
            }
            _ => {}
        }
        places[i] = match open.as_slice() {
            [] => Place::Statement,
            all if all.iter().all(|c| *c == b'(') => Place::Inner,
            _ => Place::No,
        };
        line.push(if c.is_ascii() { c as char } else { 'x' });
        i += 1;
    }
    flush(places, &mut line, start, i.min(b.len()), open.is_empty());
}

//! Reading `NAME=value` files without running them (spec §19.3). Two dialects: [`Dialect::Shell`]
//! for files that a shell sources (`ee`), where anything whose value only a shell could work out is
//! an error, and [`Dialect::Dotenv`] for `.env` files. Errors name the line, never its text.

use crate::auth::Secret;
use std::collections::BTreeMap;
use std::ops::Range;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Shell,
    Dotenv,
}

struct Parser<'t> {
    text: &'t str,
    at: usize,
    dialect: Dialect,
    /// Where each value stands in `text`, with its quotes.
    spans: Vec<(String, Range<usize>)>,
}

type Failed = (usize, &'static str);

/// Every variable of `text`; the last assignment of a name wins, as in a shell.
pub fn parse(text: &str, dialect: Dialect) -> Result<BTreeMap<String, Secret>, String> {
    scan(text, dialect).map(|(values, _)| values)
}

type Scanned = (BTreeMap<String, Secret>, Vec<(String, Range<usize>)>);

fn scan(text: &str, dialect: Dialect) -> Result<Scanned, String> {
    let mut p = Parser {
        text: text.strip_prefix(BOM).unwrap_or(text),
        at: 0,
        dialect,
        spans: Vec::new(),
    };
    let mut out = BTreeMap::new();
    while p.at < p.text.len() {
        p.line(&mut out)
            .map_err(|(at, why)| format!("line {}: {why}", line_of(p.text, at)))?;
    }
    Ok((out, p.spans))
}

/// `text` with new values: each in place of the old one, or on a line of its own at the end.
/// Everything else stays as it is.
pub fn set(
    text: &str,
    dialect: Dialect,
    pairs: &[(String, Secret)],
) -> Result<Zeroizing<String>, String> {
    let (_, spans) = scan(text, dialect)?;
    let body = text.strip_prefix(BOM).unwrap_or(text);
    let quoted: Vec<(&str, Zeroizing<String>)> = pairs
        .iter()
        .map(|(k, v)| Ok((k.as_str(), quote(k, v.expose(), dialect)?)))
        .collect::<Result<_, String>>()?;
    let new = |name: &str| quoted.iter().find(|(k, _)| *k == name).map(|(_, q)| q);
    // Room for all of it: a value may stand on several lines.
    let more: usize = spans
        .iter()
        .filter_map(|(n, _)| new(n))
        .chain(quoted.iter().map(|(_, q)| q))
        .map(|q| q.len())
        .sum();
    let names: usize = quoted.iter().map(|(k, _)| k.len() + 16).sum();
    let mut out = Zeroizing::new(String::with_capacity(text.len() + more + names));
    out.push_str(&text[..text.len() - body.len()]);
    let mut at = 0;
    for (name, span) in &spans {
        if let Some(q) = new(name) {
            out.push_str(&body[at..span.start]);
            out.push_str(q);
            at = span.end;
        }
    }
    out.push_str(&body[at..]);
    for (key, q) in &quoted {
        if spans.iter().any(|(n, _)| n == key) {
            continue;
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if dialect == Dialect::Shell {
            out.push_str("export ");
        }
        for part in [key, "=", q, "\n"] {
            out.push_str(part);
        }
    }
    // Nobody can look at the file through hoist, so hoist checks its own work.
    let after = parse(&out, dialect)?;
    match pairs
        .iter()
        .all(|(k, v)| after.get(k).is_some_and(|a| a.expose() == v.expose()))
    {
        true => Ok(out),
        false => Err("the new value does not fit into this file".into()),
    }
}

/// A value as one word of the file; it holds in a shell or in a `.env` file whatever is in it.
fn quote(key: &str, v: &str, dialect: Dialect) -> Result<Zeroizing<String>, String> {
    if v.contains('\0') {
        return Err(format!("the new value of `{key}` has a NUL character"));
    }
    let mut out = Zeroizing::new(String::with_capacity(v.len() * 4 + 2));
    if dialect == Dialect::Shell || !v.contains(['\'', '\n', '\r']) {
        out.push('\'');
        for c in v.chars() {
            match c {
                '\'' => out.push_str("'\\''"),
                c => out.push(c),
            }
        }
        out.push('\'');
        return Ok(out);
    }
    out.push('"');
    for c in v.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

/// A mark some editors put at the start of a file.
const BOM: char = '\u{feff}';

fn line_of(text: &str, at: usize) -> usize {
    crate::secrets::line_at(text, at)
}

const NOT_ASSIGNMENT: &str = "not a `NAME=value` line; hoist reads the file, it never runs it";
const EXPANSION: &str = "the value needs a shell (`$`, a backtick or `~`), and hoist never runs \
                         the file; put the literal value in single quotes";
const UNQUOTED: &str = "the value has a space or a shell character outside quotes; put the value \
                        in single quotes";
const OPEN_QUOTE: &str = "a quote is never closed";

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn blanks(&mut self) {
        // `\r` before a newline: a file saved on Windows.
        while matches!(self.peek(), Some(' ' | '\t')) || self.text[self.at..].starts_with("\r\n") {
            self.at += 1;
        }
    }

    fn skip_line(&mut self) {
        let rest = &self.text[self.at..];
        self.at += rest.find('\n').map_or(rest.len(), |n| n + 1);
    }

    /// `word` followed by a blank: skip both.
    fn word(&mut self, word: &str) -> bool {
        let rest = &self.text[self.at..];
        let hit = rest
            .strip_prefix(word)
            .is_some_and(|r| r.starts_with([' ', '\t']));
        if hit {
            self.at += word.len();
            self.blanks();
        }
        hit
    }

    /// A variable name directly followed by `=`: skip both.
    fn name(&mut self) -> Option<String> {
        let rest = &self.text[self.at..];
        let (name, after) = rest.split_at(
            rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len()),
        );
        // `.env` files may have blanks around `=`; in a shell that is another command.
        let gap = match self.dialect {
            Dialect::Dotenv => after.len() - after.trim_start_matches([' ', '\t']).len(),
            Dialect::Shell => 0,
        };
        let ok = !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && after[gap..].starts_with('=');
        ok.then(|| {
            self.at += name.len() + gap + 1;
            name.to_string()
        })
    }

    fn line(&mut self, out: &mut BTreeMap<String, Secret>) -> Result<(), Failed> {
        self.blanks();
        if matches!(self.peek(), None | Some('\n' | '#')) {
            self.skip_line();
            return Ok(());
        }
        let start = self.at;
        if self.dialect == Dialect::Shell {
            let rest = &self.text[self.at..];
            let line = rest.lines().next().unwrap_or_default().trim_end();
            // Changes what the shell exports, not the values.
            if ["set -a", "set +a", "set -o allexport", "set +o allexport"].contains(&line) {
                self.skip_line();
                return Ok(());
            }
        }
        let exported = self.word("export");
        loop {
            let Some(name) = self.name() else {
                // `export NAME` marks a variable set on another line.
                if exported && self.dialect == Dialect::Shell && self.bare_name() {
                    match self.line_done(true)? {
                        true => return Ok(()),
                        false => continue,
                    }
                }
                return Err((start, NOT_ASSIGNMENT));
            };
            let from = self.at;
            let value = match self.dialect {
                Dialect::Shell => self.shell_value()?,
                Dialect::Dotenv => self.dotenv_value()?,
            };
            // An unquoted `.env` value was read up to its comment: the blanks before it stay.
            let end = match self.dialect {
                Dialect::Shell => self.at,
                Dialect::Dotenv => from + self.text[from..self.at].trim_end().len(),
            };
            self.spans.push((name.clone(), from..end));
            out.insert(name, Secret::from(value.as_str()));
            if self.line_done(false)? {
                return Ok(());
            }
        }
    }

    fn bare_name(&mut self) -> bool {
        let rest = &self.text[self.at..];
        let len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        self.at += len;
        len > 0 && !rest.starts_with(|c: char| c.is_ascii_digit())
    }

    /// After a value: the end of the line (skipped), or, in a shell, another assignment. `names`:
    /// after `export NAME`, where another bare name may follow too (after a value it is more likely
    /// a blank that needed quotes).
    fn line_done(&mut self, names: bool) -> Result<bool, Failed> {
        let before = self.at;
        self.blanks();
        match self.peek() {
            None | Some('\n') => {}
            // A comment needs a blank before it.
            Some('#') if self.at > before || self.dialect == Dialect::Dotenv => {}
            Some(_) if self.dialect == Dialect::Shell && self.at > before => {
                // `A=hello world` runs `world`; only another assignment may follow.
                let here = self.at;
                let more = self.name().is_some() || (names && self.bare_name());
                self.at = here;
                return match more {
                    true => Ok(false),
                    false => Err((before, UNQUOTED)),
                };
            }
            Some(_) => return Err((before, UNQUOTED)),
        }
        self.skip_line();
        Ok(true)
    }

    /// Room for the longest value there can be, so it never grows and leaves a copy behind.
    fn buffer(&self) -> Zeroizing<String> {
        Zeroizing::new(String::with_capacity(self.text.len() - self.at))
    }

    /// One shell word: unquoted, single-quoted and double-quoted parts, joined.
    fn shell_value(&mut self) -> Result<Zeroizing<String>, Failed> {
        let start = self.at;
        let mut v = self.buffer();
        if self.peek() == Some('~') {
            return Err((start, EXPANSION));
        }
        loop {
            if self.text[self.at..].starts_with("\r\n") {
                return Ok(v);
            }
            let Some(c) = self.peek().filter(|c| !" \t\n".contains(*c)) else {
                return Ok(v);
            };
            let at = self.at;
            self.next();
            match c {
                '\'' => self.single(&mut v).ok_or((at, OPEN_QUOTE))?,
                '"' => self.shell_double(&mut v, at)?,
                '\\' => match self.next() {
                    Some('\n') => {}
                    Some(c) => v.push(c),
                    None => return Err((at, OPEN_QUOTE)),
                },
                '$' | '`' => return Err((at, EXPANSION)),
                '~' if v.ends_with(':') => return Err((at, EXPANSION)),
                ';' | '&' | '|' | '<' | '>' | '(' | ')' => return Err((at, UNQUOTED)),
                c => v.push(c),
            }
        }
    }

    fn single(&mut self, v: &mut String) -> Option<()> {
        let rest = &self.text[self.at..];
        let end = rest.find('\'')?;
        v.push_str(&rest[..end]);
        self.at += end + 1;
        Some(())
    }

    fn shell_double(&mut self, v: &mut String, open: usize) -> Result<(), Failed> {
        loop {
            let at = self.at;
            match self.next().ok_or((open, OPEN_QUOTE))? {
                '"' => return Ok(()),
                '$' | '`' => return Err((at, EXPANSION)),
                '\\' => match self.next().ok_or((open, OPEN_QUOTE))? {
                    c @ ('"' | '\\' | '$' | '`') => v.push(c),
                    '\n' => {}
                    c => {
                        v.push('\\');
                        v.push(c);
                    }
                },
                c => v.push(c),
            }
        }
    }

    /// A `.env` value: quoted, or the rest of the line up to ` #`. `$` is an ordinary character.
    fn dotenv_value(&mut self) -> Result<Zeroizing<String>, Failed> {
        self.blanks();
        let open = self.at;
        let mut v = self.buffer();
        match self.peek() {
            Some('\'') => {
                self.next();
                self.single(&mut v).ok_or((open, OPEN_QUOTE))?;
            }
            Some('"') => {
                self.next();
                loop {
                    match self.next().ok_or((open, OPEN_QUOTE))? {
                        '"' => break,
                        '\\' => match self.next().ok_or((open, OPEN_QUOTE))? {
                            'n' => v.push('\n'),
                            'r' => v.push('\r'),
                            't' => v.push('\t'),
                            c @ ('"' | '\\') => v.push(c),
                            c => {
                                v.push('\\');
                                v.push(c);
                            }
                        },
                        c => v.push(c),
                    }
                }
            }
            _ => {
                let rest = &self.text[self.at..];
                let line = rest.split('\n').next().unwrap_or_default();
                let comment = line
                    .char_indices()
                    .find(|(i, c)| *c == '#' && (*i == 0 || line[..*i].ends_with([' ', '\t'])))
                    .map_or(line.len(), |(i, _)| i);
                v.push_str(line[..comment].trim_end());
                self.at += comment;
            }
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(text: &str, dialect: Dialect) -> Vec<(String, String)> {
        parse(text, dialect)
            .unwrap()
            .into_iter()
            .map(|(k, v)| (k, v.expose().to_string()))
            .collect()
    }

    fn one(text: &str, dialect: Dialect) -> String {
        let all = got(text, dialect);
        assert_eq!(all.len(), 1, "{text:?}");
        all[0].1.clone()
    }

    #[test]
    fn new_values_replace_the_old_ones_and_leave_the_rest_alone() {
        let odd = "it's \"a\" $x \\ `b`\nline 2 # no";
        for (text, dialect, want) in [
            (
                "# top\nexport A='old' # why\nB=2\nA=older",
                Dialect::Shell,
                "# top\nexport A='new' # why\nB=2\nA='new'\nexport C='c'\n",
            ),
            (
                "\u{feff}A = old # why\r\nB=2\n",
                Dialect::Dotenv,
                "\u{feff}A ='new' # why\r\nB=2\nC='c'\n",
            ),
            ("", Dialect::Dotenv, "A='new'\nC='c'\n"),
        ] {
            let pair = |k: &str, v: &str| (k.to_string(), Secret::from(v));
            let out = set(text, dialect, &[pair("A", "new"), pair("C", "c")]).unwrap();
            assert_eq!(out.as_str(), want);
            let out = set(&out, dialect, &[pair("A", odd)]).unwrap();
            let all = parse(&out, dialect).unwrap();
            assert_eq!(all["A"].expose(), odd);
            assert_eq!(all["C"].expose(), "c");
            assert!(set(text, dialect, &[pair("A", "a\0b")]).is_err());
        }
    }

    /// `(line, value)`; the shell cases are compared with a real `sh` below.
    const SHELL: [(&str, &str); 15] = [
        ("A=plain", "plain"),
        ("export A=plain # note", "plain"),
        ("A=with#hash", "with#hash"),
        ("A=", ""),
        ("A='it is $HOME `x`'", "it is $HOME `x`"),
        ("A=\"a \\\"b\\\" \\$c \\n\"", "a \"b\" $c \\n"),
        ("A='one\ntwo'\n", "one\ntwo"),
        ("A=\"one\ntwo\"", "one\ntwo"),
        ("A=a'b c'\"d e\"f", "ab cd ef"),
        ("A=a\\ b", "a b"),
        ("A=old\nA=new", "new"),
        ("set -a\nA=x\nset +a", "x"),
        ("A=x\nexport B A # both", "x"),
        ("A=x\nexport A", "x"),
        ("A=postgres://u:p@h/db?x=1", "postgres://u:p@h/db?x=1"),
    ];

    #[test]
    fn shell_values() {
        for (text, want) in SHELL {
            assert_eq!(one(text, Dialect::Shell), want, "{text:?}");
        }
        let two = got("export A=1 B='2 3'\r\nC=4\r\n", Dialect::Shell);
        assert_eq!(
            two,
            [("A", "1"), ("B", "2 3"), ("C", "4")].map(|(k, v)| (k.into(), v.into()))
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_real_shell_reads_the_same_values() {
        for (text, want) in SHELL {
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", &format!("{text}\nprintf %s \"$A\"")])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{text:?}");
        }
    }

    #[test]
    fn what_only_a_shell_can_work_out_is_an_error_with_its_line_and_no_text() {
        for bad in [
            "A=hunter2$X",
            "A=\"hunter2 $(x)\"",
            "A=`hunter2`",
            "A=~/hunter2",
            "A=hunter2 word",
            "A=hunter2;B=1",
            "A='hunter2",
            "A=\"hunter2",
            "source hunter2",
            "A = hunter2",
            "if hunter2; then",
        ] {
            let err = parse(&format!("OK=1\n{bad}\n"), Dialect::Shell).unwrap_err();
            assert!(err.starts_with("line 2: "), "{bad}: {err}");
            assert!(!err.contains("hunter2"), "{err}");
        }
    }

    #[test]
    fn dotenv_values() {
        for (text, want) in [
            ("A=hello world # note", "hello world"),
            ("A = spaced", "spaced"),
            ("A=pa$$word`x", "pa$$word`x"),
            ("A=\"one\\ntwo\"", "one\ntwo"),
            ("A='one\\ntwo'", "one\\ntwo"),
            ("export A=\"x\" # note", "x"),
            ("A=", ""),
            ("A=#note", ""),
            ("A=x#y\r\n", "x#y"),
        ] {
            assert_eq!(one(text, Dialect::Dotenv), want, "{text:?}");
        }
        for bad in ["A=\"hunter2", "hunter2", "A='x' hunter2"] {
            let err = parse(bad, Dialect::Dotenv).unwrap_err();
            assert!(
                err.starts_with("line 1: ") && !err.contains("hunter2"),
                "{err}"
            );
        }
    }
}

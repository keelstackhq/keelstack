//! Reading `NAME=value` files without running them (spec §19.3). Two dialects: [`Dialect::Shell`]
//! for files that a shell sources (`ee`), where anything whose value only a shell could work out is
//! an error, and [`Dialect::Dotenv`] for `.env` files. Errors name the line, never its text.

use crate::auth::Secret;
use std::collections::BTreeMap;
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
}

type Failed = (usize, &'static str);

/// Every variable of `text`; the last assignment of a name wins, as in a shell.
pub fn parse(text: &str, dialect: Dialect) -> Result<BTreeMap<String, Secret>, String> {
    let mut p = Parser {
        text: text.strip_prefix('\u{feff}').unwrap_or(text),
        at: 0,
        dialect,
    };
    let mut out = BTreeMap::new();
    while p.at < p.text.len() {
        p.line(&mut out)
            .map_err(|(at, why)| format!("line {}: {why}", line_of(p.text, at)))?;
    }
    Ok(out)
}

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
            let value = match self.dialect {
                Dialect::Shell => self.shell_value()?,
                Dialect::Dotenv => self.dotenv_value()?,
            };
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

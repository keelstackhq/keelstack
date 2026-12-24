//! What a variable in an API call holds, as far as the same command tells: the assignments of
//! the text are put into the words of each call, and a call is refused when any reading of it
//! is. Expansion only adds refusals; what it cannot read stays [`DYN`] for the rules of `api`.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use super::api::{API, DYN, Parsed, Span, Word, commands, norm};
use super::room::{self, HOLE, WORD};
use super::{WRAPPERS, assigned, base, split_heredocs};

/// Nested values and substitutions followed, and values kept per variable.
const DEPTH: usize = 8;
const ROUNDS: usize = 32;
/// Longest value `+=` builds.
const LONG: usize = 8192;

const GITHUB: &str = "https://api.github.com";
const DECLARE: &[&str] = &["export", "declare", "typeset", "local", "readonly"];
/// Commands that fill the variables they name with text the guard does not follow.
const FILL: &[&str] = &["read", "mapfile", "readarray", "getopts", "printf"];

#[derive(Clone, Default)]
struct Value {
    words: Vec<Word>,
    array: bool,
    /// Its text names the GitHub API.
    api: bool,
}

pub(super) struct Vars {
    values: HashMap<String, Vec<Value>>,
    /// Filled by a command of [`FILL`]: may hold any text of the command.
    filled: HashSet<String>,
    /// Some value names the GitHub API.
    api: HashSet<String>,
    /// The text names the GitHub API anywhere.
    named: bool,
    /// The text sets a `*_proxy` variable.
    pub(super) proxy: bool,
    /// Of the command being read: the most values a variable in it has, and whether the room of
    /// the judgement ran out.
    most: Cell<usize>,
    short: Cell<bool>,
}

/// Whether a text names the GitHub API host or the variable Actions keeps its URL in.
fn names_api(text: &str) -> bool {
    let t = norm(text).to_ascii_lowercase();
    t.contains("api.github.com") || t.contains("github_api_url")
}

/// The commands of `text` and of the substitutions in its words, which see its variables.
pub(super) fn all_commands(text: &str, depth: usize) -> Vec<Parsed> {
    let mut out = commands(&split_heredocs(text).0);
    if depth == 0 {
        return out;
    }
    let mut inner = Vec::new();
    for w in out.iter().flat_map(|c| &c.words) {
        for s in &w.spans {
            let sub = (s.src.strip_prefix("$(").or(s.src.strip_prefix("<(")))
                .and_then(|r| r.strip_suffix(')'))
                .or_else(|| s.src.strip_prefix('`')?.strip_suffix('`'));
            if let Some(sub) = sub {
                inner.extend(all_commands(sub, depth - 1));
            }
        }
    }
    out.extend(inner);
    out
}

/// The variable a hole reads and the rest of its `${..}` (`[@]`, `:-x`), if it is a variable.
fn variable(src: &str) -> Option<(&str, &str)> {
    let s = src.strip_prefix('$')?;
    let s = match s.strip_prefix('{') {
        Some(b) => b.strip_suffix('}').unwrap_or(b),
        None => s,
    };
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    match end {
        0 => s.starts_with(['@', '*']).then(|| s.split_at(1)),
        _ => Some(s.split_at(end)),
    }
}

impl Vars {
    pub(super) fn new(cmds: &[Parsed], text: &str) -> Vars {
        let mut v = Vars {
            values: HashMap::new(),
            filled: HashSet::new(),
            api: HashSet::from(["GITHUB_API_URL".to_string()]),
            named: names_api(text),
            proxy: false,
            most: Cell::new(1),
            short: Cell::new(false),
        };
        let mut url = Word::default();
        GITHUB.chars().for_each(|c| url.push(c));
        v.set("GITHUB_API_URL", vec![url], false, false);
        cmds.iter().for_each(|c| v.read(c));
        // A value may name another variable: until nothing new names the API.
        for _ in 0..64 {
            let new: Vec<String> = (v.values.iter())
                .filter(|(n, _)| !v.api.contains(*n))
                .filter(|(_, vals)| {
                    let mut spans = vals.iter().flat_map(|x| &x.words).flat_map(|w| &w.spans);
                    vals.iter().any(|x| x.api) || spans.any(|s| v.span_api(s))
                })
                .map(|(n, _)| n.clone())
                .collect();
            if new.is_empty() {
                break;
            }
            v.api.extend(new);
        }
        v
    }

    fn set(&mut self, name: &str, words: Vec<Word>, array: bool, append: bool) {
        self.proxy |= name.to_ascii_lowercase().ends_with("_proxy");
        let vals = self.values.entry(name.to_string()).or_default();
        let api = words.iter().any(|w| names_api(&w.text));
        let mut value = Value { words, array, api };
        // The last place is used again when all are taken.
        let last = if vals.len() < ROUNDS {
            append.then(|| vals.last().cloned()).flatten()
        } else {
            vals.pop()
        };
        if let Some(last) = last.as_ref().filter(|_| !append)
            && (last.api || last.words.iter().any(|w| !w.spans.is_empty()))
        {
            self.filled.insert(name.to_string());
        }
        if append && let Some(last) = last {
            let new = std::mem::replace(&mut value, last);
            let size: usize = value.words.iter().map(|w| w.text.len() + 1).sum();
            if size > LONG {
                self.filled.insert(name.to_string());
            } else if new.array || value.array {
                value.words.extend(new.words);
                value.array = true;
            } else if let (Some(w), Some(n)) = (value.words.first_mut(), new.words.first()) {
                w.append(n);
            }
            // `api.git` and `hub.com` name it only when joined.
            value.api |= new.api || value.words.iter().any(|w| names_api(&w.text));
        }
        vals.push(value);
    }

    /// The assignments of one command.
    fn read(&mut self, cmd: &Parsed) {
        for (name, append, words) in &cmd.arrays {
            self.set(name, words.clone(), true, *append);
        }
        let mut declare = false;
        for (i, w) in cmd.words.iter().enumerate() {
            let rest = &cmd.words[i + 1..];
            if let Some(name) = assigned(&w.text) {
                let eq = w.text.find('=').unwrap_or(0);
                let value = Word {
                    text: w.text[eq + 1..].to_string(),
                    spans: w.spans.clone(),
                };
                self.set(name, vec![value], false, w.text[..eq].ends_with('+'));
                continue;
            }
            let word = base(&w.text);
            if declare || WRAPPERS.contains(&word) || w.text.starts_with('-') {
                continue;
            }
            match word {
                _ if DECLARE.contains(&word) => declare = true,
                "for" | "select" => {
                    if let Some((name, values)) = rest.split_first() {
                        for x in values.iter().skip(1) {
                            self.set(&name.text, vec![x.clone()], false, false);
                        }
                    }
                    return;
                }
                "set" => {
                    let at = rest
                        .iter()
                        .position(|w| w.text == "--")
                        .map_or(0, |p| p + 1);
                    for n in ["@", "*"] {
                        self.set(n, rest[at..].to_vec(), true, false);
                    }
                    return;
                }
                _ if FILL.contains(&word) => {
                    let names = rest.iter().map(|w| w.text.clone());
                    self.filled.extend(names);
                    let unnamed = ["REPLY", "MAPFILE", "OPTARG"];
                    self.filled.extend(unnamed.map(String::from));
                    return;
                }
                _ => return,
            }
        }
    }

    /// Whether the text a hole stands for may name the GitHub API.
    fn span_api(&self, s: &Span) -> bool {
        if names_api(&s.src) {
            return true;
        }
        match variable(&s.src) {
            Some((n, _)) => {
                let outside = n.starts_with(['@', '*']) || n.bytes().all(|b| b.is_ascii_digit());
                self.api.contains(n) || self.named && (outside || self.filled.contains(n))
            }
            // A name used anywhere in a substitution.
            None => s.src.split('$').skip(1).any(|r| {
                let r = r.strip_prefix('{').unwrap_or(r);
                let end = r.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
                self.api.contains(&r[..end.unwrap_or(r.len())])
            }),
        }
    }

    /// The words of a command as text; a hole that may name the API is followed by [`API`].
    pub(super) fn text(&self, words: &[Word]) -> Vec<String> {
        let fixed = self
            .values
            .get("GITHUB_API_URL")
            .is_some_and(|v| v.len() == 1);
        let one = |w: &Word| {
            let (mut out, mut spans) = (String::new(), w.spans.iter());
            for c in w.text.chars() {
                let span = if c == DYN { spans.next() } else { None };
                // Known unless the text sets it: Actions keeps the API's URL in it.
                if fixed && span.is_some_and(|s| variable(&s.src) == Some(("GITHUB_API_URL", ""))) {
                    out.push_str(GITHUB);
                    continue;
                }
                out.push(c);
                if span.is_some_and(|s| self.span_api(s)) {
                    out.push(API);
                }
            }
            out
        };
        words.iter().map(one).collect()
    }

    /// What `judge` says of the first reading of `words` it refuses: one for each value of the
    /// variable in them that has the most. `None` when the room for them ran out before.
    pub(super) fn readings(
        &self,
        words: &[Word],
        judge: &dyn Fn(&[Word]) -> Option<String>,
    ) -> Option<Option<String>> {
        self.most.set(1);
        self.short.set(false);
        let mut round = 0;
        while round < self.most.get() {
            let read = self.expand(words, round);
            // What was read before the room ran out may be refused for its own reason.
            if let Some(why) = read.and_then(|w| judge(&w)) {
                return Some(Some(why));
            }
            if self.short.get() {
                return None;
            }
            round += 1;
        }
        Some(None)
    }

    /// Takes room for `n` units of expanded text.
    fn spend(&self, n: usize) -> bool {
        let ok = room::spend(n);
        self.short.set(self.short.get() || !ok);
        ok
    }

    /// The words with the values of reading `round` put in; `None` when nothing was.
    fn expand(&self, words: &[Word], round: usize) -> Option<Vec<Word>> {
        let mut out = Vec::new();
        let mut any = false;
        for w in words {
            any |= self.fill(w, round, DEPTH, &mut out);
        }
        any.then_some(out)
    }

    /// Appends the words `w` becomes; whether a hole was filled.
    fn fill(&self, w: &Word, round: usize, depth: usize, out: &mut Vec<Word>) -> bool {
        let (mut cur, mut any, mut spans) = (Word::default(), false, w.spans.iter());
        for c in w.text.chars() {
            let span = if c == DYN { spans.next() } else { None };
            let Some(s) = span else {
                cur.push(c);
                continue;
            };
            let Some(pieces) = self.pieces(s, round, depth) else {
                cur.hole(&s.src, s.quoted);
                continue;
            };
            any = true;
            for (i, p) in pieces.iter().enumerate() {
                if i > 0 {
                    out.push(std::mem::take(&mut cur));
                }
                cur.append(p);
            }
        }
        // An unquoted empty value leaves no word.
        if !(any && cur.text.is_empty()) {
            out.push(cur);
        }
        any
    }

    /// The words a hole becomes, or `None` when the text does not say.
    fn pieces(&self, s: &Span, round: usize, depth: usize) -> Option<Vec<Word>> {
        let depth = depth.checked_sub(1)?;
        let (name, rest) = variable(&s.src)?;
        let vals = self.values.get(name).filter(|v| !v.is_empty());
        let default = [":-", ":=", "-", "="]
            .iter()
            .find_map(|p| rest.strip_prefix(p));
        let made;
        let value = match (vals, default) {
            (Some(v), _) if default.is_some() || matches!(rest, "" | "[@]" | "[*]") => {
                self.most.set(self.most.get().max(v.len()));
                &v[round.min(v.len() - 1)]
            }
            (None, Some(d)) if self.spend(d.len()) => {
                made = Value {
                    words: commands(d).into_iter().flat_map(|c| c.words).collect(),
                    ..Value::default()
                };
                &made
            }
            _ => return None,
        };
        if !self.spend(HOLE) {
            return None;
        }
        let whole = rest.starts_with('[') || matches!(name, "@" | "*");
        let take = if value.array && !whole { 1 } else { usize::MAX };
        let mut out = Vec::new();
        for w in value.words.iter().take(take) {
            if !self.spend(w.text.len() + WORD) {
                return None;
            }
            let mut filled = Vec::new();
            self.fill(w, round, depth, &mut filled);
            for f in filled {
                if s.quoted {
                    out.push(f);
                } else {
                    let had = out.len();
                    f.split(&mut out);
                    if !self.spend(WORD * (out.len() - had).saturating_sub(1)) {
                        return None;
                    }
                }
            }
        }
        Some(out)
    }
}

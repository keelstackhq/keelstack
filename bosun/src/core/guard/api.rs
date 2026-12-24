//! The merge-lock over the GitHub API (spec §4): `gh api`, `gh pr review`, `curl`-like clients
//! and the GitHub MCP tools. Commands are split with shell quoting, so a quoted `;` or a body
//! that only mentions a call is data, and every path is judged after [`norm`]: spelling
//! (`mer""ge`, `%6derge`) hides nothing. Reads always pass. A guard, not a sandbox.

use serde_json::Value;

use super::api_vars::{Vars, all_commands};
use super::room;
use super::{RUNNERS, WRAPPERS, assigned, base, names_default, unwrap_runners};

/// Stands for text the shell puts in (`$x`, `$( )`, a backtick span, `$'..'`, `{a,b}`, `*`).
pub(super) const DYN: char = '\u{1}';
/// Follows a [`DYN`] whose text may name the GitHub API.
pub(super) const API: char = '\u{2}';

const UNREAD_PATH: &str = "a write to a GitHub API path the shell builds, which the guard cannot \
    read: write the path out (a `$` in a field value is fine)";
pub(super) const OWNER_STEP: &str = "this GitHub API write merges, releases, starts a workflow or changes \
    secrets, variables, rules or environments: those are the owner's or the release workflow's";
pub(super) const CONTENTS: &str = "a contents write needs one literal `branch` that is not the default \
    branch: commit and push your branch, or name it, as in `-f branch=claude/fix-1`";
pub(super) const APPROVE: &str = "agents do not approve pull requests: post the review as COMMENT or \
    REQUEST_CHANGES, with the event written out (no `$`, file or `--input`)";
const HIDDEN_QUERY: &str = "a GraphQL query the guard cannot see";
pub(super) const OWNER_MUTATION: &str = "this GraphQL mutation merges, moves a ref, deploys or changes \
    rules, which agents may not do";

/// GraphQL twins of the endpoints in [`OWNER_SEGMENTS`], besides [`super::GRAPHQL_WRITES`].
pub(super) const OWNER_MUTATIONS: &[&str] = &[
    "approveDeployments",
    "createCommitOnBranch",
    "createRepositoryRuleset",
    "updateRepositoryRuleset",
    "deleteRepositoryRuleset",
    "createBranchProtectionRule",
    "updateBranchProtectionRule",
    "deleteBranchProtectionRule",
    "createEnvironment",
    "updateEnvironment",
    "deleteEnvironment",
];

/// Path segments (after `repos/o/r`, `orgs/o`) that no agent may write to.
const OWNER_SEGMENTS: &[&str] = &[
    "merge",
    "merges",
    "merge-upstream",
    "auto_merge",
    "automerge",
    "releases",
    "dispatches",
    "pending_deployments",
    "deployment_protection_rule",
    "secrets",
    "variables",
    "rulesets",
    "protection",
    "environments",
];

/// Text as the shell and GitHub read it: no quotes or backslashes, percent-decoded until
/// nothing changes (`%256d`). The one normaliser of every API match.
pub(super) fn norm(s: &str) -> String {
    let s = s.replace(['\'', '"', '\\'], "");
    if !s.contains('%') {
        return s;
    }
    let hex = |b: u8| (b as char).to_digit(16);
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    for b in s.bytes() {
        out.push(b);
        // A decoded byte may end another `%XX`.
        while let [.., b'%', h, l] = out[..]
            && let (Some(h), Some(l)) = (hex(h), hex(l))
        {
            out.truncate(out.len() - 3);
            out.push((h * 16 + l) as u8);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One simple command: its words without quotes, and whether a pipe or `<` feeds it.
struct Command {
    words: Vec<String>,
    fed: bool,
}

/// The source of one [`DYN`] (empty for a glob, a brace list or `$'..'`).
#[derive(Clone)]
pub(super) struct Span {
    pub(super) src: String,
    pub(super) quoted: bool,
}

/// A word without quotes: each [`DYN`] in `text` has its [`Span`].
#[derive(Clone, Default)]
pub(super) struct Word {
    pub(super) text: String,
    pub(super) spans: Vec<Span>,
}

impl Word {
    pub(super) fn push(&mut self, c: char) {
        // A typed control character is no hole.
        if c != DYN && c != API {
            self.text.push(c);
        }
    }

    pub(super) fn hole(&mut self, src: &str, quoted: bool) {
        self.text.push(DYN);
        let src = src.to_string();
        self.spans.push(Span { src, quoted });
    }

    pub(super) fn append(&mut self, w: &Word) {
        self.text.push_str(&w.text);
        self.spans.extend(w.spans.iter().cloned());
    }

    /// The words the shell splits an unquoted value into.
    pub(super) fn split(&self, out: &mut Vec<Word>) {
        let mut spans = self.spans.iter().cloned();
        for part in self.text.split_whitespace() {
            let n = part.matches(DYN).count();
            out.push(Word {
                text: part.to_string(),
                spans: spans.by_ref().take(n).collect(),
            });
        }
    }
}

/// A command as read, before its variables are filled in.
#[derive(Default)]
pub(super) struct Parsed {
    pub(super) words: Vec<Word>,
    /// `a=( .. )` and `a+=( .. )`: name, whether it appends, elements.
    pub(super) arrays: Vec<(String, bool, Vec<Word>)>,
    fed: bool,
}

/// The end of the group that `c[from]` is inside of (after its opener), quote-aware.
fn group_end(c: &[char], from: usize, open: char, close: char) -> Option<usize> {
    let (mut level, mut quote, mut i) = (1, None, from);
    while i < c.len() {
        match (quote, c[i]) {
            (Some(q), x) if x == q => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => i += 1,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c[i]),
            (None, x) if x == close => {
                level -= 1;
                if level == 0 {
                    return Some(i);
                }
            }
            (None, x) if x == open => level += 1,
            _ => {}
        }
        i += 1;
    }
    None
}

/// The simple commands of a shell text (heredoc bodies already removed). Redirects and comments
/// are dropped, `( )` splits, and text the shell puts in becomes [`DYN`].
pub(super) fn commands(text: &str) -> Vec<Parsed> {
    parse(text, true)
}

/// [`commands`]; `arrays`: whether array assignments are read (their elements hold none).
fn parse(text: &str, arrays: bool) -> Vec<Parsed> {
    let c: Vec<char> = text.chars().collect();
    let src = |a: usize, b: usize| c[a..b.min(c.len())].iter().collect::<String>();
    let (mut out, mut cmd) = (Vec::new(), Parsed::default());
    let (mut cur, mut quote, mut skip) = (None::<Word>, None::<char>, false);
    // The end of the word last searched for a brace list, and whether it has one; whether some
    // `$( )` was left open (then no later one is searched for, so long inputs stay fast).
    let (mut braces, mut open) = ((0, false), false);
    let mut group = |from: usize, o: char, e: char| {
        let end = (!open).then(|| group_end(&c, from, o, e)).flatten();
        open |= end.is_none();
        end.map_or(from, |j| j + 1)
    };
    let mut i = 0;
    // `skip`: the next word is the target of a redirect.
    fn end(cur: &mut Option<Word>, skip: &mut bool, cmd: &mut Parsed) {
        if let Some(w) = cur.take()
            && !std::mem::take(skip)
        {
            cmd.words.push(w);
        }
    }
    while i < c.len() {
        let (x, next) = (c[i], c.get(i + 1).copied());
        i += 1;
        match (quote, x) {
            (Some(q), _) if x == q => quote = None,
            (Some('\''), _) => cur.get_or_insert_default().push(x),
            (q, '\\') => {
                let w = cur.get_or_insert_default();
                match next {
                    Some('\n') => {
                        if w.text.is_empty() && q.is_none() {
                            cur = None;
                        }
                    }
                    Some(n) => {
                        if q.is_some() && !matches!(n, '$' | '`' | '"' | '\\') {
                            w.push('\\');
                        }
                        w.push(n);
                    }
                    None => {}
                }
                i += 1;
            }
            (_, '`') => {
                let (from, w) = (i - 1, cur.get_or_insert_default());
                let close = (i..c.len()).find(|&j| c[j] == '`' && c[j - 1] != '\\');
                i = close.map_or(i, |j| j + 1);
                w.hole(&src(from, i), quote.is_some());
            }
            (q, '$') => {
                let w = cur.get_or_insert_default();
                match next {
                    Some(o @ ('(' | '{')) => {
                        let from = i - 1;
                        i = group(i + 1, o, if o == '(' { ')' } else { '}' });
                        w.hole(&src(from, i), q.is_some());
                    }
                    Some('\'' | '"') if q.is_none() => w.hole("", false),
                    Some(n) if n.is_alphanumeric() || "_@*#?!$-".contains(n) => {
                        let from = i - 1;
                        i += 1;
                        let name = |x: &char| x.is_ascii_alphanumeric() || *x == '_';
                        while (n.is_ascii_alphabetic() || n == '_') && c.get(i).is_some_and(name) {
                            i += 1;
                        }
                        w.hole(&src(from, i), q.is_some());
                    }
                    _ => w.push('$'),
                }
            }
            (Some(_), _) => cur.get_or_insert_default().push(x),
            (None, '\'' | '"') => {
                quote = Some(x);
                cur.get_or_insert_default();
            }
            (None, '#') if cur.is_none() => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            (None, '<' | '>') => {
                // `<( )` is a file the shell makes; `2>` and `>&1` are parts of a redirect.
                if next == Some('(') {
                    let from = i - 1;
                    i = group(i + 1, '(', ')');
                    cur.get_or_insert_default().hole(&src(from, i), true);
                    continue;
                }
                if cur
                    .as_ref()
                    .is_some_and(|w| w.text.bytes().all(|b| b.is_ascii_digit()))
                {
                    cur = None;
                }
                end(&mut cur, &mut skip, &mut cmd);
                cmd.fed |= x == '<';
                while i < c.len() && matches!(c[i], '<' | '>' | '&' | '|') {
                    i += 1;
                }
                // `2>&-` closes a descriptor and has no target; `<<-` does.
                let dash = c.get(i) == Some(&'-');
                skip = !(dash && c[i - 1] == '&');
                i += usize::from(dash && matches!(c[i - 1], '&' | '<'));
            }
            (None, '&') if next == Some('>') => end(&mut cur, &mut skip, &mut cmd),
            (None, ';' | '&' | '|' | '\n' | '(' | ')') => {
                // `a=( .. )`: the elements are kept; they are judged as a command too.
                if let Some(w) = cur.take_if(|w| {
                    x == '(' && arrays && w.text.ends_with('=') && assigned(&w.text).is_some()
                }) {
                    let name = w.text.trim_end_matches('=');
                    let (text, to) = (name.trim_end_matches('+'), group(i, '(', ')'));
                    let inner = parse(&src(i, to.saturating_sub(1).max(i)), false);
                    let words = inner.into_iter().flat_map(|p| p.words).collect();
                    let append = name.ends_with('+');
                    cmd.arrays.push((text.to_string(), append, words));
                }
                end(&mut cur, &mut skip, &mut cmd);
                skip = false;
                let piped = x == '|' && next != Some('|') && (i < 2 || c[i - 2] != '|');
                out.push(std::mem::take(&mut cmd));
                cmd.fed = piped;
            }
            (None, _) if x.is_whitespace() => end(&mut cur, &mut skip, &mut cmd),
            (None, '*') => cur.get_or_insert_default().hole("", false),
            (None, '{') => {
                // One look per word: `{a,b}` and `{a..b}` expand, `{owner}` does not.
                if i > braces.0 {
                    let word = c[i..].split(|n| n.is_whitespace()).next().unwrap_or(&[]);
                    let list = word.contains(&',') || word.windows(2).any(|w| w == ['.', '.']);
                    braces = (i + word.len(), list && word.contains(&'}'));
                }
                let w = cur.get_or_insert_default();
                if braces.1 {
                    w.hole("", false);
                } else {
                    w.push('{');
                }
            }
            (None, _) => cur.get_or_insert_default().push(x),
        }
    }
    end(&mut cur, &mut skip, &mut cmd);
    out.push(cmd);
    out
}

/// What a request sends, as far as the guard can read it.
#[derive(Default)]
struct Body {
    fields: Vec<(String, String)>,
    /// Part of it cannot be read (`--input`, `-d @file`, a key or JSON the shell builds).
    opaque: bool,
}

impl Body {
    fn field(&mut self, word: &str) {
        match word.split_once('=') {
            Some((k, v)) if !k.contains(DYN) => self.fields.push((k.into(), v.into())),
            _ => self.opaque = true,
        }
    }

    fn json(&mut self, text: &str) {
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(m)) if !text.contains(DYN) => {
                self.fields.extend(m.into_iter().map(|(k, v)| match v {
                    Value::String(s) => (k, s),
                    v => (k, v.to_string()),
                }));
            }
            _ => self.opaque = true,
        }
    }

    /// The values under `key` in any spelling: for a key whose value may be refused.
    fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.fields
            .iter()
            .filter(move |(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    /// Whether GitHub finds `key`: it reads keys exactly, so `Branch` names nothing.
    fn has(&self, key: &str) -> bool {
        self.fields.iter().any(|(k, _)| k == key)
    }
}

/// `X-HTTP-Method-Override: PUT` turns a request into another method.
fn override_header(value: &str) -> bool {
    norm(value).to_ascii_lowercase().contains("method-override")
}

fn reads(method: &str) -> bool {
    method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD")
}

/// Whether a review event is one an agent may post.
fn event_ok(event: &str) -> bool {
    let e = event.trim();
    e.eq_ignore_ascii_case("COMMENT") || e.eq_ignore_ascii_case("REQUEST_CHANGES")
}

/// The part of a path's segments after `repos/o/r`, `repositories/1` or `orgs/o`. A segment
/// that is put in at run time may stand for `o/r`.
pub(super) fn tail<'a>(segs: &'a [&'a str]) -> &'a [&'a str] {
    let after = |name: &str, n: usize| {
        let at = segs.iter().position(|s| *s == name)? + 1;
        let built = |s: &&str| s.contains([DYN, '{', '$']);
        let dynamic = (at..at + n).find(|&i| segs.get(i).is_some_and(built));
        Some(dynamic.map_or(at + n, |i| i + 1))
    };
    let from = after("repos", 2)
        .or_else(|| after("repositories", 1))
        .or_else(|| after("orgs", 1))
        .unwrap_or(0);
    segs.get(from..).unwrap_or_default()
}

/// The segments of a normalised path, `.` and `..` resolved and each cut at `.json` or `?`.
pub(super) fn segments(path: &str) -> Vec<&str> {
    let mut segs: Vec<&str> = Vec::new();
    for s in path.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            s => segs.push(s.split(['.', '?', '#', ';']).next().unwrap_or(s)),
        }
    }
    segs
}

/// Whether writes to the endpoint `tail` are the owner's or the release workflow's.
pub(super) fn owner_tail(tail: &[&str]) -> bool {
    matches!(tail, ["git", "refs" | "ref" | "tags", ..])
        || tail.iter().any(|s| OWNER_SEGMENTS.contains(s))
}

/// The rule for one write to `path` (an endpoint or a URL without its host).
fn write_rule(path: &str, body: &mut Body, default_branch: &str) -> Option<&'static str> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    // Rails reads parameters from the query too.
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        body.field(&norm(pair));
    }
    let mut path = norm(path).to_ascii_lowercase();
    for p in ["owner", "repo", "branch"] {
        path = path.replace(&format!("{{{p}}}"), "x");
    }
    if path.contains([DYN, '{']) {
        return Some(UNREAD_PATH);
    }
    let segs = segments(&path);
    if segs.last() == Some(&"graphql") {
        return graphql_rule(body);
    }
    match tail(&segs) {
        ["contents", ..] => {
            let named = body.has("branch")
                && body.all("branch").all(|b| {
                    let b = b.trim();
                    !b.is_empty()
                        && !b.starts_with('@')
                        && !b.contains([DYN, '$', '{', '`'])
                        && !names_default(b, default_branch)
                });
            (body.opaque || !named).then_some(CONTENTS)
        }
        ["pulls", _, "reviews", rest @ ..] => {
            let submits = rest.last() == Some(&"events");
            let bad = body.opaque
                || !body.all("event").all(event_ok)
                || submits && body.all("event").next().is_none();
            bad.then_some(APPROVE)
        }
        tail => owner_tail(tail).then_some(OWNER_STEP),
    }
}

/// The names and signs of a GraphQL document, without strings, comments and commas.
fn graphql_tokens(query: &str) -> Vec<String> {
    let c: Vec<char> = query.chars().collect();
    let (mut out, mut i) = (Vec::new(), 0);
    let is = |i: usize, s: &str| s.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x));
    while i < c.len() {
        if is(i, "\"\"\"") {
            i += 3;
            while i < c.len() && !is(i, "\"\"\"") {
                i += if is(i, "\\\"\"\"") { 4 } else { 1 };
            }
            i += 3;
        } else if c[i] == '"' {
            i += 1;
            while i < c.len() && c[i] != '"' {
                i += if c[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
        } else if c[i] == '#' {
            while i < c.len() && !matches!(c[i], '\n' | '\r') {
                i += 1;
            }
        } else if c[i].is_whitespace() || c[i] == ',' {
            i += 1;
        } else {
            let start = i;
            i += 1;
            let word = |x: char| x.is_alphanumeric() || x == '_';
            if word(c[start]) || c[start] == '$' {
                while i < c.len() && word(c[i]) {
                    i += 1;
                }
            }
            out.push(c[start..i].iter().collect());
        }
    }
    out
}

fn graphql_rule(body: &Body) -> Option<&'static str> {
    if body.opaque {
        return Some(HIDDEN_QUERY);
    }
    let mut review = None;
    for query in body.all("query") {
        if query.starts_with('@') || query.contains(DYN) {
            return Some(HIDDEN_QUERY);
        }
        let t = graphql_tokens(query);
        let has = |n: &str| t.iter().any(|w| w == n);
        if super::GRAPHQL_WRITES
            .iter()
            .chain(OWNER_MUTATIONS)
            .any(|m| has(m))
        {
            return Some(OWNER_MUTATION);
        }
        let submits = has("submitPullRequestReview");
        if !submits && !has("addPullRequestReview") {
            continue;
        }
        let value = |key: &'static str| {
            t.windows(3)
                .filter(move |w| w[0] == key && w[1] == ":")
                .map(|w| w[2].as_str())
        };
        // `event:$e`: the variable must be sent, with an allowed value.
        let ok = |e: &str| match e.strip_prefix('$') {
            Some(var) => {
                let sent = variable(body, var);
                !sent.is_empty() && sent.iter().all(|v| event_ok(v))
            }
            None => event_ok(e),
        };
        let bad = has("APPROVE")
            || value("input").any(|v| v.starts_with('$'))
            || !value("event").all(ok)
            || submits && value("event").next().is_none();
        if bad {
            review = Some(APPROVE);
        }
    }
    review
}

/// The values sent for a GraphQL variable: a `gh api` field, or `variables` in a JSON body.
fn variable(body: &Body, name: &str) -> Vec<String> {
    let mut out: Vec<String> = body.all(name).map(str::to_string).collect();
    for v in body.all("variables") {
        let v: Value = serde_json::from_str(v).unwrap_or_default();
        out.extend(v.get(name).map(|v| match v {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        }));
    }
    out
}

/// Options read as pflag and getopt do: calls `on(name, value)` for each option and returns the
/// operands. `short` holds the letters that take a value, `long` says which long options do.
fn options<'a>(
    args: &[&'a str],
    short: &str,
    long: &dyn Fn(&str) -> bool,
    on: &mut dyn FnMut(&'a str, &'a str),
) -> Vec<&'a str> {
    let (mut operands, mut i) = (Vec::new(), 0);
    while let Some(&a) = args.get(i) {
        i += 1;
        if a == "--" {
            operands.extend(&args[i..]);
            break;
        }
        if let Some(l) = a.strip_prefix("--") {
            let (name, value) = match l.split_once('=') {
                Some((n, v)) => (n, v),
                None if long(l) => {
                    i += 1;
                    (l, args.get(i - 1).copied().unwrap_or(""))
                }
                None => (l, ""),
            };
            on(name, value);
        } else if a.len() > 1 && a.starts_with('-') {
            for (k, x) in a.char_indices().skip(1) {
                let (name, rest) = a[k..].split_at(x.len_utf8());
                if !short.contains(x) {
                    on(name, "");
                    continue;
                }
                let value = if rest.is_empty() {
                    i += 1;
                    args.get(i - 1).copied().unwrap_or("")
                } else {
                    rest.strip_prefix('=').unwrap_or(rest)
                };
                on(name, value);
                break;
            }
        } else {
            operands.push(a);
        }
    }
    operands
}

/// `gh ARGS`. In interpreter `code` the words are a rough cut of a statement, so only the first
/// word that looks like an endpoint is one.
fn gh(args: &[&str], code: bool, default_branch: &str) -> Option<&'static str> {
    let mut group = Vec::new();
    let mut i = 0;
    // `-R o/r` may stand before or after the group word.
    while let Some(&a) = args.get(i).filter(|_| group.len() < 2) {
        i += 1;
        if matches!(a, "-R" | "--repo") {
            i += 1;
        } else if !a.starts_with('-') {
            group.push(a);
            if a == "api" {
                break;
            }
        }
    }
    let rest = &args[i.min(args.len())..];
    match group.as_slice() {
        ["pr", "review"] => {
            let (mut approve, mut other) = (false, false);
            let long = |n: &str| matches!(n, "body" | "body-file" | "repo");
            let operands = options(rest, "bFR", &long, &mut |n, _| {
                approve |= matches!(n, "a" | "approve");
                other |= matches!(n, "c" | "comment" | "r" | "request-changes");
            });
            let unread = !other && operands.iter().any(|o| o.contains(DYN));
            (approve || unread).then_some(APPROVE)
        }
        ["api"] => {
            let (mut method, mut write, mut body) = (None, false, Body::default());
            let (mut overrides, mut built) = (false, false);
            let long = |n: &str| {
                let takes =
                    "method field raw-field header jq template preview input hostname cache";
                takes.split(' ').any(|t| t == n)
            };
            let operands = options(rest, "XfFHqtp", &long, &mut |n, v| match n {
                "X" | "method" => method = Some(v),
                "f" | "F" | "field" | "raw-field" => {
                    write = true;
                    body.field(v);
                }
                "input" => (write, body.opaque) = (true, true),
                "H" | "header" => overrides |= override_header(v),
                _ => built |= n.contains(DYN),
            });
            if !overrides && method.map_or(!write, reads) {
                // A word the shell adds beside the endpoint (`$ARGS`) may be `-XPOST`.
                let holes = operands.iter().filter(|o| o.contains(DYN)).count();
                return (operands.iter())
                    .filter(|o| built || holes > usize::from(o.contains(DYN)))
                    .filter_map(|p| write_rule(p, &mut Body::default(), default_branch))
                    .find(|why| *why == OWNER_STEP);
            }
            let endpoint = |o: &&str| {
                let o = o.trim_start_matches('/');
                !code
                    || o == "graphql"
                    || ["repos/", "repositories/", "orgs/", "https://api."]
                        .iter()
                        .any(|p| o.starts_with(p))
            };
            let found: Vec<&str> = operands.into_iter().filter(endpoint).collect();
            let found = if code {
                &found[..found.len().min(1)]
            } else {
                &found[..]
            };
            (found.iter()).find_map(|p| write_rule(p, &mut body, default_branch))
        }
        _ => None,
    }
}

/// Whether interpreter code can run a command or send a request at all: a heredoc that only
/// writes a text naming `gh pr review --approve` does neither. Shell code is judged by
/// [`shell_rule`] without this.
pub(super) fn code_calls(code: &str) -> bool {
    const CALLS: &[&str] = &[
        "run(",
        "call(",
        "system",
        "exec",
        "spawn",
        "popen",
        "check_output",
        "sh(",
        "fetch(",
        "graphql(",
        "request",
        "axios",
        "urlopen",
        ".post(",
        ".put(",
        ".patch(",
        ".delete(",
    ];
    let low = code.to_ascii_lowercase();
    CALLS.iter().any(|c| low.contains(c))
}

/// A `gh` word in interpreter code, with the words after it.
pub(super) fn code_gh(args: &[&str], default_branch: &str) -> Option<&'static str> {
    gh(args, true, default_branch)
}

/// The path of a GitHub API URL (`api.github.com`, or any host with `/repos/`).
pub(super) fn github_path(url: &str) -> Option<String> {
    let (head, query) = url.split_once('?').unwrap_or((url, ""));
    let n = norm(head).to_ascii_lowercase();
    let host = "api.github.com";
    let path = match n.find(host) {
        Some(at) => &n[at + host.len()..],
        None => &n[n.find("/repos/")?..],
    };
    Some(format!("{path}?{query}"))
}

/// The host part of a URL, with user and port.
fn authority(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Whether a URL is written out for a server on this machine, which is not GitHub: exactly
/// `localhost`, `127.0.0.1` or `[::1]` and a port (no user part, no variable).
pub(super) fn local(url: &str) -> bool {
    let host = authority(url).to_ascii_lowercase();
    let port = (["localhost", "127.0.0.1", "[::1]"].iter()).find_map(|h| host.strip_prefix(h));
    let port = port.is_some_and(|p| match p.strip_prefix(':') {
        Some(n) => n.bytes().all(|b| b.is_ascii_digit()),
        None => p.is_empty(),
    });
    // A local proxy that takes the target in its path or query is GitHub again, and so may a
    // tunnel be (`ssh -L 8080:api.github.com:443`).
    port && !room::names_host()
        && !url.contains([DYN, API])
        && !norm(url).to_ascii_lowercase().contains("github.com")
}

/// An option that sends a request for one host to another (`-x`, `--connect-to`, `Host:`), also
/// by a prefix of its name, as curl takes it.
fn reroutes(tool: &str, name: &str, value: &str) -> bool {
    const LONG: &[&str] = &[
        "connect-to",
        "resolve",
        "proxy",
        "preproxy",
        "socks",
        "config",
        "unix-socket",
        "abstract-unix-socket",
        "doh-url",
    ];
    let long = |o: &&str| name.len() > 2 && (name.starts_with(*o) || o.starts_with(name));
    LONG.iter().any(long)
        || name.contains(DYN)
        || tool == "curl" && matches!(name, "x" | "K")
        || tool == "wget" && matches!(name, "e" | "execute")
        || matches!(name, "H" | "header") && {
            let v = value.trim_start().to_ascii_lowercase();
            v.starts_with("host") || v.starts_with(DYN) || v.starts_with('@')
        }
}

/// `curl`, `wget`, `http`, `https`, `xh`. `proxy`: the command sets a `*_proxy` variable.
fn http(
    cmd: &Command,
    name: &str,
    args: &[&str],
    proxy: bool,
    default: &str,
) -> Option<&'static str> {
    let httpie = !matches!(name, "curl" | "wget");
    let (mut method, mut write, mut body) = (None::<bool>, false, Body::default());
    let (mut get, mut datas, mut urls) = (false, Vec::new(), Vec::new());
    // A long option also by a prefix, as curl and wget take it (`--req PUT`, `--meth=PUT`).
    let is = |n: &str, full: &str| n.len() > 2 && full.starts_with(n);
    let takes = |n: &str| {
        let l = "request method data data-raw data-binary data-ascii data-urlencode json form \
                 form-string upload-file header output user url config post-data post-file \
                 body-data body-file user-agent referer cookie cookie-jar write-out proxy \
                 max-time connect-timeout retry cacert cert key raw auth session timeout";
        // httpie's `--form` and `--json` and curl's `--raw` take no value.
        let flag = if httpie {
            matches!(n, "form" | "json")
        } else {
            n == "raw"
        };
        !flag && l.split_whitespace().any(|t| t == n) || is(n, "request") || is(n, "method")
    };
    let short = match name {
        "curl" => "AbcCdDeEFhHKmoPQrtTuUwxXyYz",
        "wget" => "aBDeIiloOPQRTtUwX",
        _ => "aAop",
    };
    let mut rerouted = proxy;
    let operands = options(args, short, &takes, &mut |n, v| {
        rerouted |= reroutes(name, n, v);
        if (n == "X" && name == "curl") || is(n, "request") || is(n, "method") {
            // Any write among several (`--next`) counts.
            method = Some(method.unwrap_or(true) && reads(v));
            return;
        }
        let curl = name == "curl";
        match n {
            "G" | "get" if curl => get = true,
            "url" => urls.push(v),
            "H" | "header" if override_header(v) => method = Some(false),
            "d" | "json" if curl => datas.push(v),
            _ if n.starts_with("data") || is(n, "post-data") || is(n, "body-data") => {
                datas.push(v);
            }
            "F" | "T" | "K" if curl => (write, body.opaque) = (true, true),
            "raw" if httpie => (write, body.opaque) = (true, true),
            "form" if httpie => {}
            _ if ["form", "upload-file", "post-file", "body-file", "config"]
                .iter()
                .any(|o| n.len() > 3 && (n.starts_with(o) || o.starts_with(n))) =>
            {
                (write, body.opaque) = (true, true);
            }
            _ => {}
        }
    });
    if httpie {
        let mut it = operands.into_iter().peekable();
        if let Some(m) =
            it.next_if(|m| m.bytes().all(|b| b.is_ascii_alphabetic()) && *m != "localhost")
        {
            method = Some(method.unwrap_or(true) && reads(m));
        }
        urls.extend(it.next());
        for item in it {
            if let Some((k, v)) = item.split_once(":=") {
                write = true;
                body.field(&format!("{k}={}", v.trim_matches('"')));
            } else if item.contains('=') {
                write |= !item.contains("==");
                body.field(&item.replacen("==", "=", 1));
            } else if item.contains(':') {
                rerouted |= item.to_ascii_lowercase().starts_with("host");
            } else {
                (write, body.opaque) = (true, true);
            }
        }
        if cmd.fed {
            (write, body.opaque) = (true, true);
        }
    } else {
        urls.extend(operands);
        write |= !datas.is_empty() && !(get && !args.contains(&"--next") && !args.contains(&"-:"));
        match datas.as_slice() {
            [] => {}
            [one] => body.json(one),
            _ => body.opaque = true,
        }
    }
    if method.unwrap_or(!write) {
        return None;
    }
    // A word that is all variable may be such an option.
    rerouted |= urls.iter().any(|u| u.starts_with(DYN));
    urls.into_iter().find_map(|u| match github_path(u) {
        _ if !rerouted && local(u) => None,
        // curl expands `[1-3]` itself.
        Some(_) if u.contains('[') => Some(UNREAD_PATH),
        Some(p) => write_rule(&p, &mut body, default),
        None => authority(u).contains(API).then_some(UNREAD_PATH),
    })
}

/// Judges every command a shell runs in `text` (its nested groups are judged on their own).
pub(super) fn shell_rule(text: &str, default_branch: &str) -> Option<String> {
    let cmds = all_commands(text, 8);
    let vars = Vars::new(&cmds, text);
    let judge = |words: &[Word], fed: bool| {
        let words = vars.text(words);
        command_rule(&Command { words, fed }, vars.proxy, default_branch)
    };
    // As written, then with each value the text gives its variables.
    cmds.iter().find_map(|c| {
        let why = judge(&c.words, c.fed);
        let holes = || c.words.iter().any(|w| !w.spans.is_empty());
        if why.is_some() || !holes() || !may_call(&c.words) {
            return why;
        }
        vars.readings(&c.words, &|words| judge(words, c.fed))
            .unwrap_or_else(|| {
                calls_http(text).then(|| {
                    format!(
                        "a GitHub API or HTTP call here is refused ({})",
                        room::TOO_LONG
                    )
                })
            })
    })
}

/// The commands [`command_rule`] has a rule for.
const HTTP: &[&str] = &["gh", "curl", "wget", "http", "https", "xh", "xhs"];
const FIND: &[&str] = &["find", "fd", "fdfind"];

/// Whether values put into these words could make a call of them: not when the command word is
/// written out and is another command, or when they only assign.
fn may_call(words: &[Word]) -> bool {
    let runner = |w: &str| RUNNERS.iter().any(|r| r.0 == base(w));
    let lead = |w: &str| assigned(w).is_some() || WRAPPERS.contains(&w) && !runner(w);
    let first = words.iter().find(|w| !lead(&w.text));
    first.is_some_and(|w| {
        let name = base(&w.text);
        !w.spans.is_empty() || runner(name) || HTTP.contains(&name) || FIND.contains(&name)
    })
}

/// Whether a text names a command that sends requests.
fn calls_http(text: &str) -> bool {
    let cut = |c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'));
    norm(text).split(cut).any(|w| HTTP.contains(&w))
}

fn command_rule(cmd: &Command, proxy: bool, default_branch: &str) -> Option<String> {
    let all: Vec<&str> = cmd.words.iter().map(String::as_str).collect();
    let mut words = &all[..];
    // Assignments, wrappers and runners before the command, in any order.
    loop {
        let runner = |w: &str| RUNNERS.iter().any(|r| r.0 == base(w));
        let lead = words
            .iter()
            .take_while(|w| assigned(w).is_some() || WRAPPERS.contains(w) && !runner(w))
            .count();
        let (rest, _, _) = unwrap_runners(&words[lead..]);
        if rest.len() == words.len() {
            break;
        }
        words = rest;
    }
    let (&first, args) = words.split_first()?;
    let name = base(first);
    let why = match name {
        "gh" => gh(args, false, default_branch),
        _ if HTTP.contains(&name) => http(cmd, name, args, proxy, default_branch),
        _ if FIND.contains(&name) => {
            let at = args.iter().position(|a| {
                matches!(
                    *a,
                    "-exec" | "-execdir" | "-ok" | "-okdir" | "-x" | "-X" | "--exec"
                )
            })?;
            let run = Command {
                words: args[at + 1..].iter().map(|w| w.to_string()).collect(),
                fed: cmd.fed,
            };
            return command_rule(&run, proxy, default_branch);
        }
        _ => None,
    }?;
    Some(format!("this `{name}` call is refused ({why})"))
}

/// The workflow `bosun approve --via-signer` asks a session to start (spec §8). It signs nothing
/// the gates do not allow, and only the default branch's copy of the file may run.
const SIGNER: &str = "signer.yml";

/// The GitHub MCP twins of the writes above; `name` without `mcp__github__`, read-only tools
/// already skipped.
pub(super) fn mcp_rule(name: &str, input: &Value, default_branch: &str) -> Option<&'static str> {
    let text = |k: &str| input.get(k).and_then(Value::as_str).map(str::trim);
    if name.contains("review") {
        let bad = input
            .get("event")
            .filter(|e| !e.is_null())
            .is_some_and(|e| !e.as_str().is_some_and(|e| e.is_empty() || event_ok(e)));
        return bad.then_some(APPROVE);
    }
    let read = ["get_", "list_", "search_"]
        .iter()
        .any(|p| name.starts_with(p));
    match name {
        _ if name.contains("release") && !read => Some(OWNER_STEP),
        "push_files" | "create_or_update_file" | "delete_file" => {
            let ok =
                text("branch").is_some_and(|b| !b.is_empty() && !names_default(b, default_branch));
            (!ok).then_some(CONTENTS)
        }
        "run_workflow" | "trigger_workflow" | "create_workflow_dispatch" => Some(OWNER_STEP),
        "actions_run_trigger" => {
            let ok = match text("method") {
                Some("rerun_failed_jobs" | "rerun_workflow_run") => true,
                Some("cancel_workflow_run" | "delete_workflow_run_logs") => true,
                Some("run_workflow") => {
                    text("workflow_id") == Some(SIGNER)
                        && text("ref").is_some_and(|r| names_default(r, default_branch))
                }
                _ => false,
            };
            (!ok).then_some(OWNER_STEP)
        }
        _ => None,
    }
}

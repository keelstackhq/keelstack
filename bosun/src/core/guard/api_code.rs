//! GitHub API writes in interpreter code (`requests.post`, `fetch`, `urlopen`): the URL of each
//! write call is read through the literals and assignments of the whole program, then judged by
//! the endpoint lists of `api`. In straight-line code a name has the value last given to it, in a
//! loop, branch or function any of them ([`super::straight`]). A URL built any other way (from a
//! parameter, `API + path`) is a known miss.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::api::{
    APPROVE, CONTENTS, DYN, OWNER_MUTATION, OWNER_MUTATIONS, OWNER_STEP, github_path, local, norm,
    owner_tail, segments, tail,
};
use super::room::{self, HOLE, TOO_LONG};
use super::straight::Straight;
use super::{GRAPHQL_WRITES, names_default};

/// Longest expression read, longest text built, nesting followed and values tried per variable.
const EXPR: usize = 8_000;
const TEXT: usize = 4_000;
const DEPTH: usize = 6;
const ROUNDS: usize = 16;

fn re(text: &str) -> Regex {
    Regex::new(text).expect("static regex")
}

/// `recv.post(`, `fetch(`, `Request(`, .. ; 1: a definition, 2: the receiver, 3: the name.
static CALL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(\b(?:def|function|func|fn)\s+)?(?:([A-Za-z_$][\w$]*)\s*\.\s*)?\b(post|put|patch|delete|graphql|[Rr]equest|fetch|urlopen|axios|got|ky|ajax)\s*(?:<[^<>()]{0,80}>)?\(",
    )
});
/// `name =`, `name: type =`, `name +=`, `name["key"] =`.
static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"([A-Za-z_$][\w$]*)(?:\s*\[\s*\\?["'](\w+)\\?["']\s*\]|\s*:\s*[A-Za-z][\w.\[\]]{0,40})?\s*([+:]?)="#,
    )
});
/// `method: X`, or 1: the JS shorthand `{method}`.
static METHOD: LazyLock<Regex> =
    LazyLock::new(|| re(r#"\bmethod["']?\s*[:=]\s*|[{,]\s*(method)\s*[,}]"#));
static URL_KEY: LazyLock<Regex> =
    LazyLock::new(|| re(r#"\b(?:url|uri|path|pathname)["']?\s*[:=]\s*"#));
static DATA: LazyLock<Regex> =
    LazyLock::new(|| re(r#"\b(?:data|json|body)["']?\s*[:=]\s*(None\b|null\b|undefined\b)?"#));
static BRANCH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"["'{,(\s]branch["']?\s*[:=]\s*(?:["']([^"']*)["']\s*(.?))?"#));
/// `-f branch=x` as one string of an argument list.
static BRANCH_WORD: LazyLock<Regex> = LazyLock::new(|| re(r#"["']branch=([^"'\s]*)["']"#));
static MUTATION: LazyLock<Regex> = LazyLock::new(|| {
    let names: Vec<&str> = GRAPHQL_WRITES
        .iter()
        .chain(OWNER_MUTATIONS)
        .copied()
        .collect();
    re(&format!(r"\b(?:{})\s*\(", names.join("|")))
});
static REVIEW: LazyLock<Regex> = LazyLock::new(|| re(r"\b(?:add|submit)PullRequestReview\s*\("));
static APPROVES: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i:event\W{0,6}approve\b)|["']\s*(?i:approve)\s*["']"#));
/// Receivers a web server registers its own routes on.
static ROUTE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"\b(?:app|router|server|fastify|routes?)\s*\.\s*(?:post|put|patch|delete)\s*\(")
});
/// Request settings that send a request for one host to another.
static REROUTE: LazyLock<Regex> = LazyLock::new(|| re(r#"(?i)prox(?:y|ies)|["']host["']\s*[:=,]"#));
/// The quotes of code inside a double-quoted shell word (`-c "f(\"x\")"`).
static ESCAPED: LazyLock<Regex> = LazyLock::new(|| re(r#"[(\[{=:,+]\s*\\["']"#));

/// Whether a text names the GitHub API, so a relative path or an unknown host may be its own.
fn names_api(text: &str) -> bool {
    let t = norm(text).to_ascii_lowercase();
    [
        "api.github.com",
        "github_api_url",
        "octokit",
        "baseurl",
        "base_url",
    ]
    .iter()
    .any(|n| t.contains(n))
}

/// The end of the expression at the start of `s`: a closing bracket of an outer group, or, when
/// `stops`, a comma, `;` or line end outside brackets. Quote-aware.
fn end_of(s: &str, stops: bool) -> usize {
    let (mut depth, mut quote, mut last) = (0usize, None::<char>, '=');
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if i > EXPR {
            return i;
        }
        match (quote, c) {
            (_, '\\') => {
                chars.next();
            }
            (Some(q), _) => {
                if c == q {
                    quote = None;
                }
            }
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return i,
            },
            (None, ',' | ';') if stops && depth == 0 => return i,
            // A line that ends in an operator goes on.
            (None, '\n') if stops && depth == 0 && !matches!(last, '+' | '=') => return i,
            _ => {}
        }
        if !c.is_whitespace() {
            last = c;
        }
    }
    s.len()
}

/// The arguments of a call, from after its `(`.
fn arguments(s: &str) -> Vec<&str> {
    let s = &s[..end_of(s, false)];
    let (mut out, mut at) = (Vec::new(), 0);
    while at < s.len() {
        let end = at + end_of(&s[at..], true);
        if !s[at..end].trim().is_empty() {
            out.push(s[at..end].trim());
        }
        // Past the comma or line end.
        at = end + s[end..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// A plain name or attribute chain (`u`, `self.url`): its last part.
fn name_of(expr: &str) -> Option<&str> {
    let e = expr.trim();
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    let plain = !e.is_empty() && e.chars().all(word) && !e.starts_with(|c: char| c.is_numeric());
    plain.then(|| e.rsplit('.').next().unwrap_or(e))
}

struct Assign<'a> {
    /// Where the statement starts, and the expression as written there.
    at: usize,
    own: &'a str,
    /// `+=`: joined to the value before.
    adds: bool,
    /// The value for a reader that does not know the order: `own`, joined to the one before.
    expr: std::borrow::Cow<'a, str>,
    /// A keyword argument (or a later name of a declaration in a block), not a statement.
    keyword: bool,
}

/// The assignments of one name, in order.
#[derive(Default)]
struct Name<'a> {
    list: Vec<Assign<'a>>,
    /// One of them is not in straight-line code, or sets an attribute, a key or a keyword.
    mixed: bool,
}

/// Which values the names of an expression have: the last ones before `at` where the order is
/// known, else those of the reading `round`.
#[derive(Clone, Copy)]
struct Reading {
    round: usize,
    at: Option<usize>,
}

struct Program<'a> {
    code: &'a str,
    assigns: HashMap<&'a str, Name<'a>>,
    straight: Straight,
    named: bool,
    rerouted: bool,
    default_branch: &'a str,
    /// Bytes of code that may still be cut into expressions (nested ones are cut again).
    cuts: Cell<usize>,
    /// Some value was not read: the room of the judgement or `cuts` ran out.
    short: Cell<bool>,
    /// Of the expression being read: the most values one of its names has.
    most: Cell<usize>,
}

impl<'a> Program<'a> {
    fn new(code: &'a str, default_branch: &'a str) -> Self {
        let mut assigns: HashMap<&str, Name> = HashMap::new();
        let straight = Straight::new(code);
        let mut cuts = 16 * code.len() + 64 * 1024;
        let mut short = false;
        for m in ASSIGN.captures_iter(code) {
            let (Some(all), Some(name)) = (m.get(0), m.get(1)) else {
                continue;
            };
            let rest = &code[all.end()..];
            if rest.starts_with(['=', '>', '~']) {
                continue;
            }
            let own = rest[..end_of(rest, true)].trim();
            let entry = assigns.entry(name.as_str()).or_default();
            let expr: std::borrow::Cow<str> = match (m.get(2), &m[3], entry.list.last()) {
                (Some(key), ..) => format!("{{\"{}\": {own}}}", key.as_str()).into(),
                (None, "+", Some(last)) if last.expr.len() < EXPR => {
                    format!("{} + {own}", last.expr).into()
                }
                _ => own.into(),
            };
            let before = code[..name.start()].trim_end();
            let keyword = before.ends_with(['(', ',']);
            let statement = straight.statement(name.start());
            entry.mixed |= keyword
                || before.ends_with('.')
                || m.get(2).is_some()
                || &m[3] == ":"
                || !statement;
            let size = expr.len();
            entry.list.push(Assign {
                at: name.start(),
                own,
                adds: &m[3] == "+",
                expr,
                keyword: keyword && !statement,
            });
            match cuts.checked_sub(size) {
                Some(left) => cuts = left,
                None => {
                    short = true;
                    break;
                }
            }
        }
        Program {
            code,
            assigns,
            straight,
            named: names_api(code),
            rerouted: REROUTE.is_match(code),
            default_branch,
            cuts: Cell::new(cuts),
            short: Cell::new(short),
            most: Cell::new(1),
        }
    }

    /// Notes a value the guard has no room for.
    fn fits(&self, ok: bool) -> bool {
        self.short.set(self.short.get() || !ok);
        ok
    }

    /// Takes `n` bytes of `cuts`.
    fn cut(&self, n: usize) -> bool {
        let left = self.cuts.get().checked_sub(n);
        self.cuts.set(left.unwrap_or(0));
        self.fits(left.is_some())
    }

    /// The text of the name or attribute `chain` in the reading `r`, or [`DYN`].
    fn value(&self, chain: &str, r: Reading, depth: usize, out: &mut String) {
        let n = chain.rsplit('.').next().unwrap_or(chain);
        let Some(v) = self.assigns.get(n).filter(|_| depth > 0) else {
            out.push(DYN);
            return;
        };
        let add = |expr: &str, r: Reading, out: &mut String| {
            if self.fits(room::spend(expr.len() + HOLE)) {
                self.text(expr, r, depth - 1, out);
            } else {
                out.push(DYN);
            }
        };
        // Straight-line code: the last value before the reader, each part as of its own place.
        let set = r.at.filter(|_| !v.mixed && !chain.contains('.'));
        let set = set.map_or(0, |at| v.list.partition_point(|a| a.at < at));
        if set > 0 {
            let first = v.list[..set].iter().rposition(|a| !a.adds).unwrap_or(0);
            for a in &v.list[first..set] {
                let at = Some(a.at);
                add(a.own, Reading { at, ..r }, out);
            }
            return;
        }
        self.most.set(self.most.get().max(v.list.len()));
        let a = &v.list[r.round.min(v.list.len() - 1)];
        add(&a.expr, Reading { at: None, ..r }, out);
    }

    /// The text an expression builds: literals and known names joined, [`DYN`] for the rest and
    /// a space where elements are apart.
    fn text(&self, expr: &str, r: Reading, depth: usize, out: &mut String) {
        /// Calls whose result holds their arguments.
        const KEEP: &[&str] = &[
            "request", "url", "uri", "urljoin", "join", "parse", "str", "string",
        ];
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
        let mut at = 0;
        while let Some(c) = expr[at..].chars().next() {
            if out.len() > TEXT {
                out.push(DYN);
                return;
            }
            let rest = &expr[at..];
            at += c.len_utf8();
            match c {
                '"' | '\'' | '`' => {
                    let mut esc = false;
                    let end = expr[at..].find(|x| {
                        let hit = x == c && !esc;
                        esc = x == '\\' && !esc;
                        hit
                    });
                    let end = end.map_or(expr.len(), |e| at + e);
                    self.literal(&expr[at..end], r, depth, out);
                    at = (end + 1).min(expr.len());
                }
                // `%` formats the literal before it.
                ',' | ':' | '%' => out.push(' '),
                _ if word(c) => {
                    let len = rest.find(|x| !word(x)).unwrap_or(rest.len());
                    let (chain, after) = rest.split_at(len);
                    at += len - c.len_utf8();
                    let last = chain.rsplit('.').next().unwrap_or(chain);
                    let next = after.trim_start();
                    if after.starts_with(['"', '\'']) && len <= 2 {
                        // A string prefix (`f"`, `rb'`).
                    } else if next.starts_with('(') {
                        if !KEEP.contains(&last.to_ascii_lowercase().as_str()) {
                            if !chain.starts_with('.') {
                                out.push(DYN);
                            }
                            let open = at + (after.len() - next.len()) + 1;
                            at = (open + end_of(&expr[open..], false) + 1).min(expr.len());
                        }
                    } else if matches!(last, "await" | "new" | "if" | "else" | "or" | "and") {
                        out.push(' ');
                    } else if !next.starts_with('=') {
                        self.value(chain, r, depth, out);
                    }
                    if !expr.is_char_boundary(at) {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// The text of a string literal: `{x}`, `${x}` and `%s` are filled in or [`DYN`].
    fn literal(&self, s: &str, r: Reading, depth: usize, out: &mut String) {
        let s = s.replace("%s", "{}");
        let mut rest = s.as_str();
        while let Some(open) = rest.find('{') {
            out.push_str(rest[..open].trim_end_matches(['$', '#']));
            rest = &rest[open + 1..];
            let Some(close) = rest.find('}') else { break };
            let inner = rest[..close].split([':', '!']).next().unwrap_or("");
            match name_of(inner) {
                Some(_) => self.value(inner.trim(), r, depth, out),
                None => out.push(DYN),
            }
            rest = &rest[close + 1..];
        }
        out.push_str(rest);
    }

    /// An expression in every reading of its names, or as read `at` a place in straight-line
    /// code.
    fn texts(&self, expr: &str, at: Option<usize>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        self.most.set(1);
        for round in 0..ROUNDS {
            let mut t = String::new();
            self.text(expr, Reading { round, at }, DEPTH, &mut t);
            if !out.contains(&t) {
                out.push(t);
            }
            if round + 1 >= self.most.get() || self.short.get() {
                break;
            }
        }
        out
    }

    /// The arguments with the values of the names in them (not of other calls' keywords).
    fn closure(&self, args: &[&str]) -> String {
        static NAME: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z_$][\w$]*"));
        let mut out = args.join(", ");
        let (mut seen, mut from) = (HashSet::new(), 0);
        while from < out.len() && out.len() < 4 * EXPR {
            let part = out[from..].to_string();
            from = out.len();
            for m in NAME.find_iter(&part) {
                let next = part[m.end()..].trim_start();
                if m.as_str() == "json"
                    || next.starts_with(['=', ':'])
                    || !seen.insert(m.as_str().to_string())
                {
                    continue;
                }
                let list = self.assigns.get(m.as_str()).map(|v| &v.list);
                for a in list.into_iter().flatten() {
                    if !a.keyword && self.fits(room::spend(a.expr.len() + HOLE)) {
                        out.push_str(" , ");
                        out.push_str(&a.expr);
                    }
                }
            }
        }
        out
    }

    /// The URL words the program holds, for a call whose URL is a name nothing assigns (a
    /// parameter, a loop variable).
    fn all_urls(&self) -> Vec<String> {
        let cut = |c: char| c.is_whitespace() || "\"'`,()[]<>|".contains(c);
        let words = self.code.split(cut);
        let url = |w: &&str| w.contains("api.github.com") || w.contains("/repos/");
        words.filter(url).map(str::to_string).collect()
    }

    /// The rule for a write to `url` with the arguments `args`.
    fn judge(&self, url: &str, route: bool, args: &[&str]) -> Option<&'static str> {
        if !self.rerouted && local(url) || route && !self.named && url.starts_with('/') {
            return None;
        }
        let path = github_path(url).or_else(|| {
            // An unknown host, or a relative path, in a program that names the API.
            let rest = url.split_once("://").map_or(url, |(_, r)| r);
            let (host, path) = rest.split_once('/')?;
            (self.named && (host.is_empty() || host.contains(DYN))).then(|| path.to_string())
        })?;
        let path = path
            .split('?')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let segs = segments(&path);
        if segs.last() == Some(&"graphql") {
            return if MUTATION.is_match(self.code) {
                Some(OWNER_MUTATION)
            } else {
                (REVIEW.is_match(self.code) && APPROVES.is_match(self.code)).then_some(APPROVE)
            };
        }
        match tail(&segs) {
            ["contents", ..] => {
                (!branch_ok(&self.closure(args), self.default_branch)).then_some(CONTENTS)
            }
            ["pulls", _, "reviews", ..] => APPROVES.is_match(self.code).then_some(APPROVE),
            t => owner_tail(t).then_some(OWNER_STEP),
        }
    }

    /// The rule for the call `m` of [`CALL`].
    fn call(&self, m: &regex::Captures) -> Option<&'static str> {
        if m.get(1).is_some() {
            return None;
        }
        let all = m.get(0)?;
        let args = arguments(&self.code[all.end()..]);
        if !self.cut(args.iter().map(|a| a.len()).sum()) {
            return None;
        }
        let at = Some(all.start()).filter(|at| self.straight.call(*at));
        let route = ROUTE.is_match(all.as_str());
        let name = m[3].to_ascii_lowercase();
        let first = args.first().copied().unwrap_or("");
        let keyword = args.iter().find_map(|a| {
            let k = URL_KEY.find(a).filter(|k| k.start() <= 1)?;
            Some(&a[k.end()..])
        });
        // The place its names are read at: the call, or none for text out of other statements.
        let (url, at) = match name.as_str() {
            "post" | "put" | "patch" | "delete" => (keyword.unwrap_or(first).to_string(), at),
            "graphql" => ("'https://api.github.com/graphql'".to_string(), at),
            _ => {
                // The options as written, with those a name holds.
                let options = self.closure(&args);
                let written = args.join(", ").len();
                let place = |from: usize| at.filter(|_| from < written);
                let lead = self.texts(first, at).swap_remove(0);
                let lead = lead.trim();
                let verb = lead.split(' ').next().unwrap_or("").to_ascii_uppercase();
                let known = ["GET", "HEAD", "OPTIONS", "POST", "PUT", "PATCH", "DELETE"];
                let (write, url, at) = if known.contains(&verb.as_str()) {
                    // `request("POST", url)`, `octokit.request("POST /repos/..")`.
                    let rest = lead[verb.len()..].trim();
                    let url = if rest.is_empty() {
                        keyword.or(args.get(1).copied()).unwrap_or("").to_string()
                    } else {
                        format!("'{rest}'")
                    };
                    (
                        !matches!(verb.as_str(), "GET" | "HEAD" | "OPTIONS"),
                        url,
                        at,
                    )
                } else {
                    let mut methods = METHOD.captures_iter(&options).filter_map(|k| {
                        let value = match k.get(1) {
                            Some(name) => name.as_str(),
                            None => {
                                let rest = &options[k.get(0)?.end()..];
                                &rest[..end_of(rest, true)]
                            }
                        };
                        Some((value, place(k.get(0)?.start())))
                    });
                    let write = match methods.next() {
                        Some(m) => std::iter::once(m).chain(methods).any(|(m, at)| {
                            let read = |t: &String| {
                                let t = t.trim().to_ascii_uppercase();
                                matches!(t.as_str(), "GET" | "HEAD" | "OPTIONS")
                            };
                            !self.texts(m, at).iter().all(read)
                        }),
                        None => {
                            let positional = args.get(1).is_some_and(|a| {
                                !a.contains('=') && !matches!(*a, "None" | "null")
                            });
                            DATA.captures_iter(&options).any(|d| d.get(1).is_none())
                                || name == "urlopen" && positional
                        }
                    };
                    // `request({method, path})`, also with the object in a name.
                    let object = first.starts_with('{')
                        || name_of(first)
                            .and_then(|n| self.assigns.get(n))
                            .is_some_and(|v| v.list.iter().any(|a| a.expr.starts_with('{')));
                    let key = URL_KEY.find(&options).filter(|_| object);
                    let (url, at) = match key {
                        Some(k) => {
                            let u = &options[k.end()..];
                            (&u[..end_of(u, true)], place(k.start()))
                        }
                        None => (keyword.unwrap_or(first), at),
                    };
                    (write, url.to_string(), at)
                };
                if !write {
                    return None;
                }
                (url, at)
            }
        };
        let unbound = |n: &str| !self.assigns.contains_key(n) && !url.contains("env.");
        let urls = if name_of(&url).is_some_and(unbound) {
            let urls = self.all_urls();
            if !self.cut(urls.iter().map(String::len).sum()) {
                return None;
            }
            urls
        } else {
            let urls = self.texts(&url, at);
            // A text cut at its limit does not show where it goes.
            self.fits(urls.iter().all(|u| u.len() <= TEXT));
            urls
        };
        urls.iter()
            .flat_map(|u| u.split_whitespace())
            .find_map(|u| self.judge(u, route, &args))
    }
}

/// Whether a text names one literal `branch`, and only ones that are not the default branch.
fn branch_ok(text: &str, default_branch: &str) -> bool {
    let fine = |b: &str| {
        let b = b.trim();
        !b.is_empty() && !b.contains(['{', '$', '\\', DYN]) && !names_default(b, default_branch)
    };
    let mut keys = BRANCH.captures_iter(text).peekable();
    let mut words = BRANCH_WORD.captures_iter(text).peekable();
    (keys.peek().is_some() || words.peek().is_some())
        && keys.all(|c| {
            // A joined, formatted or indexed literal is not the whole name.
            let alone = c
                .get(2)
                .is_some_and(|n| matches!(n.as_str(), "" | "," | "}" | ")" | "]"));
            alone && c.get(1).is_some_and(|b| fine(b.as_str()))
        })
        && words.all(|c| fine(&c[1]))
}

/// The writes a program makes through an HTTP library.
pub(super) fn program_rule(code: &str, default_branch: &str) -> Option<&'static str> {
    if !(names_api(code) || norm(code).contains("/repos/")) || !CALL.is_match(code) {
        return None;
    }
    let judge = |code: &str| {
        let p = Program::new(code, default_branch);
        let mut why = CALL.captures_iter(code).filter_map(|m| p.call(&m));
        why.next().or(p.short.get().then_some(TOO_LONG))
    };
    if ESCAPED.is_match(code) {
        let plain = code.replace("\\\"", "\"").replace("\\'", "'");
        // The escaped text cannot tell a branch; every other rule counts in both.
        return judge(&plain).or_else(|| judge(code).filter(|w| *w != CONTENTS));
    }
    judge(code)
}

/// A statement that writes to an owner endpoint in words of its own (`["curl", "-X", "PUT", ..]`,
/// `.post("https://api.github.com/..")`) or approves a review. `program`: the code around it.
pub(super) fn code_http(
    statement: &str,
    program: &str,
    default_branch: &str,
) -> Option<&'static str> {
    let s = norm(statement).to_ascii_lowercase();
    if !s.contains("api.github.com") && !s.contains("/repos/") {
        return None;
    }
    let verbs = ["post", "put", "patch", "delete"];
    let words: Vec<&str> = s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let write = verbs.iter().any(|v| s.contains(&format!(".{v}(")))
        || words
            .windows(2)
            .any(|w| matches!(w[0], "method" | "x" | "request") && verbs.contains(&w[1]));
    if !write {
        return None;
    }
    // A route of a web server, in a program that does not name the API.
    let route = ROUTE.is_match(statement) && !names_api(program);
    let rerouted = REROUTE.is_match(program);
    s.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | '`'))
        .filter(|w| w.contains("api.github.com") || w.contains("/repos/"))
        .filter(|w| !(route && w.starts_with('/') || !rerouted && local(w)))
        .find_map(|w| {
            let path = github_path(w)?;
            let segs = segments(path.split('?').next().unwrap_or_default());
            match tail(&segs) {
                // A call of a library is judged with its arguments by [`program_rule`].
                ["contents", ..] => (!CALL.is_match(statement)
                    && !branch_ok(statement, default_branch))
                .then_some(CONTENTS),
                t if t.contains(&"reviews") => words.contains(&"approve").then_some(APPROVE),
                t => owner_tail(t).then_some(OWNER_STEP),
            }
        })
}

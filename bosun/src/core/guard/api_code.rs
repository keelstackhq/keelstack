//! GitHub API writes in interpreter code (`requests.post`, `fetch`, `urlopen`): the URL of each
//! write call is read through the literals and assignments of the whole program, then judged by
//! the endpoint lists of `api`. A URL built any other way (from a
//! parameter, `API + path`) is a known miss.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::api::{
    APPROVE, CONTENTS, DYN, OWNER_MUTATION, OWNER_MUTATIONS, OWNER_STEP, github_path, local, norm,
    owner_tail, segments, tail,
};
use super::{GRAPHQL_WRITES, names_default};

/// Longest expression read, longest text built, nesting followed and values tried per variable.
const EXPR: usize = 8_000;
const TEXT: usize = 4_000;
const DEPTH: usize = 6;
const ROUNDS: usize = 16;
const FUEL: usize = 50_000;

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
static METHOD: LazyLock<Regex> = LazyLock::new(|| re(r#"\bmethod["']?\s*[:=]\s*"#));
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
    expr: std::borrow::Cow<'a, str>,
    /// A keyword argument or a later name of a declaration, not a statement of its own.
    keyword: bool,
}

struct Program<'a> {
    code: &'a str,
    assigns: HashMap<&'a str, Vec<Assign<'a>>>,
    named: bool,
    rerouted: bool,
    default_branch: &'a str,
    /// Names that may still be filled in: a program of thousands of calls stays fast.
    fuel: Cell<usize>,
}

impl<'a> Program<'a> {
    fn new(code: &'a str, default_branch: &'a str) -> Self {
        let mut assigns: HashMap<&str, Vec<Assign>> = HashMap::new();
        for m in ASSIGN.captures_iter(code) {
            let (Some(all), Some(name)) = (m.get(0), m.get(1)) else {
                continue;
            };
            let rest = &code[all.end()..];
            if rest.starts_with(['=', '>', '~']) {
                continue;
            }
            let expr = rest[..end_of(rest, true)].trim();
            let list = assigns.entry(name.as_str()).or_default();
            let expr = match (m.get(2), &m[3], list.last()) {
                (Some(key), ..) => format!("{{\"{}\": {expr}}}", key.as_str()).into(),
                (None, "+", Some(last)) if last.expr.len() < EXPR => {
                    format!("{} + {expr}", last.expr).into()
                }
                _ => expr.into(),
            };
            let keyword = code[..name.start()].trim_end().ends_with(['(', ',']);
            list.push(Assign { expr, keyword });
        }
        Program {
            code,
            assigns,
            named: names_api(code),
            rerouted: REROUTE.is_match(code),
            default_branch,
            fuel: Cell::new(FUEL),
        }
    }

    /// The text of name `n` in reading `round`, or [`DYN`].
    fn value(&self, n: &str, round: usize, depth: usize, out: &mut String) {
        match self
            .assigns
            .get(n)
            .and_then(|v| v.get(round.min(v.len() - 1)))
        {
            Some(a) if depth > 0 && self.fuel.get() > 0 => {
                self.fuel.set(self.fuel.get() - 1);
                self.text(&a.expr, round, depth - 1, out);
            }
            _ => out.push(DYN),
        }
    }

    /// The text an expression builds: literals and known names joined, [`DYN`] for the rest and
    /// a space where elements are apart.
    fn text(&self, expr: &str, round: usize, depth: usize, out: &mut String) {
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
                    self.literal(&expr[at..end], round, depth, out);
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
                        self.value(last, round, depth, out);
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
    fn literal(&self, s: &str, round: usize, depth: usize, out: &mut String) {
        let s = s.replace("%s", "{}");
        let mut rest = s.as_str();
        while let Some(open) = rest.find('{') {
            out.push_str(rest[..open].trim_end_matches(['$', '#']));
            rest = &rest[open + 1..];
            let Some(close) = rest.find('}') else { break };
            let inner = rest[..close].split([':', '!']).next().unwrap_or("");
            match name_of(inner) {
                Some(n) => self.value(n, round, depth, out),
                None => out.push(DYN),
            }
            rest = &rest[close + 1..];
        }
        out.push_str(rest);
    }

    /// An expression in every reading of the program.
    fn texts(&self, expr: &str) -> Vec<String> {
        let most = self.assigns.values().map(Vec::len).max().unwrap_or(1);
        let mut out: Vec<String> = Vec::new();
        for round in 0..most.min(ROUNDS) {
            let mut t = String::new();
            self.text(expr, round, DEPTH, &mut t);
            if !out.contains(&t) {
                out.push(t);
            }
        }
        if out.is_empty() {
            let mut t = String::new();
            self.text(expr, 0, DEPTH, &mut t);
            out.push(t);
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
                for a in self.assigns.get(m.as_str()).into_iter().flatten() {
                    if !a.keyword {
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
        let route = ROUTE.is_match(all.as_str());
        let name = m[3].to_ascii_lowercase();
        let first = args.first().copied().unwrap_or("");
        let keyword = args.iter().find_map(|a| {
            let k = URL_KEY.find(a).filter(|k| k.start() <= 1)?;
            Some(&a[k.end()..])
        });
        let url = match name.as_str() {
            "post" | "put" | "patch" | "delete" => keyword.unwrap_or(first).to_string(),
            "graphql" => "'https://api.github.com/graphql'".to_string(),
            _ => {
                // The options as written, with those a name holds.
                let options = self.closure(&args);
                let lead = self.texts(first).swap_remove(0);
                let lead = lead.trim();
                let verb = lead.split(' ').next().unwrap_or("").to_ascii_uppercase();
                let known = ["GET", "HEAD", "OPTIONS", "POST", "PUT", "PATCH", "DELETE"];
                let (write, url) = if known.contains(&verb.as_str()) {
                    // `request("POST", url)`, `octokit.request("POST /repos/..")`.
                    let rest = lead[verb.len()..].trim();
                    let url = if rest.is_empty() {
                        keyword.or(args.get(1).copied()).unwrap_or("").to_string()
                    } else {
                        format!("'{rest}'")
                    };
                    (!matches!(verb.as_str(), "GET" | "HEAD" | "OPTIONS"), url)
                } else {
                    let mut methods = METHOD.find_iter(&options).map(|k| &options[k.end()..]);
                    let write = match methods.next() {
                        Some(m) => std::iter::once(m).chain(methods).any(|m| {
                            let read = |t: &String| {
                                let t = t.trim().to_ascii_uppercase();
                                matches!(t.as_str(), "GET" | "HEAD" | "OPTIONS")
                            };
                            !self.texts(&m[..end_of(m, true)]).iter().all(read)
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
                            .is_some_and(|v| v.iter().any(|a| a.expr.starts_with('{')));
                    let key = URL_KEY.find(&options).filter(|_| object);
                    let url = match key {
                        Some(k) => {
                            let u = &options[k.end()..];
                            &u[..end_of(u, true)]
                        }
                        None => keyword.unwrap_or(first),
                    };
                    (write, url.to_string())
                };
                if !write {
                    return None;
                }
                url
            }
        };
        let unbound = |n: &str| !self.assigns.contains_key(n) && !url.contains("env.");
        let urls = if name_of(&url).is_some_and(unbound) {
            self.all_urls()
        } else {
            self.texts(&url)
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
        why.next()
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

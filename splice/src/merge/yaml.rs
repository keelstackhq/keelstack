//! YAML merge on `yaml_serde`. Multi-document files and anything that does not map onto JSON
//! values (tags, non-string keys) are parse errors, so `merge3` falls back to the text merge.
//! Comments and layout are lost on a real merge; indentation is yaml_serde's two spaces.

use super::keypath::{Conflict, Tree, merge_tree};
use super::value::Value;
use super::{Merged, ParseError};

pub fn merge_yaml(base: &str, ours: &str, theirs: &str) -> Result<Merged, ParseError> {
    let b = if base.trim().is_empty() {
        Tree::empty_map()
    } else {
        parse(base)?
    };
    let (o, t) = (parse(ours)?, parse(theirs)?);
    let mut conflicts = Vec::new();
    let merged = merge_tree(&b, &o, &t, &mut Vec::new(), &mut conflicts);
    let details: Vec<String> = conflicts.iter().map(Conflict::describe).collect();
    let paths: Vec<String> = conflicts.iter().map(|c| c.path.clone()).collect();
    // Only conflicting keys differ from ours: nothing merged, so ours stays byte for byte
    // (comments and flow style kept).
    if !conflicts.is_empty() && merged == o {
        return Ok(Merged {
            text: ours.to_string(),
            conflicts: paths,
            details,
        });
    }
    let merged = merged.into_value();
    let mut text = yaml_serde::to_string(&merged).map_err(|e| ParseError(e.to_string()))?;
    let seq = sequence_indent(ours);
    if seq > 0 {
        text = indent_sequences(&text, seq);
    }
    // Drop only the final line break: further ones belong to a `|+` body.
    if !ours.ends_with('\n') && !text.ends_with("\n\n") && text.ends_with('\n') {
        text.pop();
    }
    if ours.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    }
    Ok(Merged {
        text,
        conflicts: paths,
        details,
    })
}

/// Parse one document into a tree. Every mapping key must be a string: yaml_serde would
/// otherwise coerce `1: a` to `"1"` and the merge would rewrite the user's key.
pub(super) fn parse(s: &str) -> Result<Tree, ParseError> {
    let err = |e: yaml_serde::Error| ParseError(e.to_string());
    let strict = yaml_serde::from_str::<yaml_serde::Value>(s).map_err(err)?;
    if !string_keys(&strict) {
        return Err(ParseError("non-string mapping key".to_string()));
    }
    yaml_serde::from_str::<Value>(s)
        .map(Tree::from_value)
        .map_err(err)
}

fn string_keys(value: &yaml_serde::Value) -> bool {
    match value {
        yaml_serde::Value::Mapping(m) => m.iter().all(|(k, v)| k.is_string() && string_keys(v)),
        yaml_serde::Value::Sequence(s) => s.iter().all(string_keys),
        _ => true,
    }
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Which lines belong to a literal (`|`) or folded (`>`) block scalar, including the blank lines
/// inside and after its body. Those lines are content: no pass over YAML text may read them as
/// structure or edit them.
fn block_body<S: AsRef<str>>(lines: &[S]) -> Vec<bool> {
    let mut body = vec![false; lines.len()];
    let mut i = 0;
    while i < lines.len() {
        let header = block_header(lines[i].as_ref().trim_end());
        i += 1;
        let Some((parent, indicator)) = header else {
            continue;
        };
        let mut content = indicator.map(|n| parent.max(0) + n);
        while i < lines.len() {
            let line = lines[i].as_ref();
            if !line.trim().is_empty() {
                let indent = indent_of(line) as isize;
                if indent <= parent || indent < *content.get_or_insert(indent) {
                    break;
                }
            }
            body[i] = true;
            i += 1;
        }
    }
    body
}

/// If `line` opens a block scalar: the indentation of the node that holds it (-1 for the
/// document itself) and the explicit indentation indicator.
fn block_header(line: &str) -> Option<(isize, Option<isize>)> {
    let mut rest = line.trim_start_matches(' ');
    let mut col = line.len() - rest.len();
    let mut parent = col as isize - 1;
    if rest.starts_with('#') {
        return None;
    }
    if let Some(r) = rest.strip_prefix("--- ") {
        (rest, parent) = (r, -1);
    }
    while let Some(r) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("? ")) {
        parent = col as isize;
        let next = r.trim_start_matches(' ');
        col += rest.len() - next.len();
        rest = next;
    }
    let value = if let Some(after) = after_quoted(rest) {
        parent = col as isize;
        after.trim_start().strip_prefix(": ")?
    } else if let Some((key, value)) = rest.split_once(": ") {
        if key.contains(" #") {
            return None;
        }
        parent = col as isize;
        value
    } else {
        rest
    };
    let mut value = value.trim_start();
    // Anchors and tags may sit between the key and the indicator.
    while value.starts_with(['&', '!']) {
        value = value.split_once(' ')?.1.trim_start();
    }
    let tail = value.strip_prefix(['|', '>'])?;
    let end = tail
        .find(|c: char| !(c == '+' || c == '-' || c.is_ascii_digit()))
        .unwrap_or(tail.len());
    let (indicators, comment) = tail.split_at(end);
    let comment_ok = comment.is_empty()
        || (comment.starts_with([' ', '\t']) && comment.trim_start().starts_with('#'));
    let digit = indicators.chars().find_map(|c| c.to_digit(10));
    comment_ok.then_some((parent, digit.map(|d| d as isize)))
}

/// What follows the quoted scalar that `s` starts with, if it starts with a closed one.
fn after_quoted(s: &str) -> Option<&str> {
    let quote = s.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let mut chars = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\\' && quote == '"' {
            chars.next();
        } else if c == quote {
            // `''` is an escaped quote inside a single-quoted scalar.
            if quote == '\'' && chars.peek().is_some_and(|&(_, n)| n == '\'') {
                chars.next();
            } else {
                return Some(&s[i + 1..]);
            }
        }
    }
    None
}

/// How far ours indents a sequence under its key: 0 for `key:\n- a`, 2 for `key:\n  - a`.
fn sequence_indent(ours: &str) -> usize {
    let lines: Vec<&str> = ours.lines().collect();
    let body = block_body(&lines);
    lines
        .windows(2)
        .enumerate()
        .find_map(|(i, w)| {
            if body[i] || body[i + 1] {
                return None;
            }
            let key = w[0].trim_end();
            let is_key = key.ends_with(':') && !key.trim_start().starts_with(['#', '-']);
            let next = w[1].trim_start();
            (is_key && (next.starts_with("- ") || next == "-"))
                .then(|| indent_of(w[1]).saturating_sub(indent_of(w[0])))
        })
        .unwrap_or(0)
}

/// Shift every sequence that sits flush under its key (yaml_serde's style) right by `by`.
fn indent_sequences(text: &str, by: usize) -> String {
    let lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let body = block_body(&lines);
    shift(&lines, &body, by).concat()
}

/// `body` marks block-scalar lines (see [`block_body`]): they move with the sequence that holds
/// them and are otherwise left alone.
fn shift(lines: &[String], body: &[bool], by: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        out.push(line.clone());
        i += 1;
        if body[i - 1] {
            continue;
        }
        let key = line.trim_end();
        if !key.ends_with(':') || key.trim_start().starts_with('#') {
            continue;
        }
        let col = indent_of(line)
            + if key.trim_start().starts_with("- ") {
                2
            } else {
                0
            };
        let is_item = |l: &String| indent_of(l) == col && l.trim_start().starts_with('-');
        if !lines.get(i).is_some_and(is_item) {
            continue;
        }
        let len = lines[i..]
            .iter()
            .zip(&body[i..])
            .take_while(|&(l, &b)| b || indent_of(l) > col || is_item(l))
            .count();
        for l in shift(&lines[i..i + len], &body[i..i + len], by) {
            // An empty line stays empty: padding it would edit a block-scalar body.
            let pad = if l.trim_end_matches(['\r', '\n']).is_empty() {
                0
            } else {
                by
            };
            out.push(format!("{}{l}", " ".repeat(pad)));
        }
        i += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_by_key_path() {
        let m = merge_yaml("a: 1\nb: 1\n", "a: 2\nb: 1\n", "a: 1\nb: 3\n").unwrap();
        assert_eq!(m.text, "a: 2\nb: 3\n");
        assert!(m.conflicts.is_empty());
    }

    #[test]
    fn multi_document_is_a_parse_error() {
        assert!(merge_yaml("a: 1\n", "---\na: 1\n---\nb: 2\n", "a: 1\n").is_err());
    }

    #[test]
    fn sequences_are_values() {
        let m = merge_yaml("s: [1]\n", "s: [1, 2]\n", "s: [1, 3]\n").unwrap();
        assert_eq!(m.conflicts, ["s"]);
    }

    /// Merge a disjoint key change on the structured path; `ours` indents sequences by 2.
    fn remerge(ours: &str) -> String {
        let theirs = ours.replace("z: 1\n", "z: 2\n");
        let ours_changed = format!("added: 1\n{ours}");
        merge_yaml(ours, &ours_changed, &theirs).unwrap().text
    }

    fn value(s: &str) -> yaml_serde::Value {
        yaml_serde::from_str(s).unwrap()
    }

    fn assert_bodies_survive(ours: &str, block: &str) {
        let out = remerge(ours);
        assert!(out.contains(block), "want:\n{block}\ngot:\n{out}");
        let mut want = value(ours);
        let got = value(&out);
        want["z"] = got["z"].clone();
        want["added"] = got["added"].clone();
        assert_eq!(got, want, "{out}");
    }

    #[test]
    fn sequence_reindent_leaves_block_scalar_bodies_alone() {
        let block = "script: |\n  steps:\n  - a\n\n  - b\n";
        assert_bodies_survive(&format!("s:\n  - x\n{block}z: 1\n"), block);
    }

    #[test]
    fn block_scalar_text_does_not_pick_the_sequence_indent() {
        let block = "script: |\n  steps:\n    - a\n";
        assert_bodies_survive(&format!("{block}s:\n- x\nz: 1\n"), "s:\n- x\n");
    }

    #[test]
    fn block_scalar_with_blank_line_inside_a_reindented_sequence() {
        let ours = "s:\n  - run: |\n      a:\n\n      - b\n  - c\nz: 1\n";
        assert_bodies_survive(ours, "  - run: |\n      a:\n\n      - b\n  - c\n");
    }

    #[test]
    fn block_scalar_headers() {
        let mask = |s: &str| {
            let lines: Vec<&str> = s.split_inclusive('\n').collect();
            block_body(&lines)
        };
        for header in [
            "k: |",
            "k: >",
            "k: |-",
            "k: >+",
            "k: |2-",
            "k: >-2",
            "k: | # note: here",
            "- |",
            "- k: |",
            "- - >",
            "\"a: b\": |",
            "k: &x !!str |",
            "--- |",
        ] {
            let s = format!("{header}\n     body\n\n     more\nnext: 1\n");
            assert_eq!(mask(&s), [false, true, true, true, false], "{header}");
        }
        for not_header in [
            "k: a | b",
            "k: \"x: |\"",
            "k: 'x: |'",
            "k: >=1",
            "k: a # see: |",
            "- plain # x: |",
            "# k: |",
        ] {
            let s = format!("{not_header}\n  body\n");
            assert_eq!(mask(&s), [false, false], "{not_header}");
        }
        // The body ends at the first line indented no further than the header's node.
        assert_eq!(mask("- k: |\n    a\n  j: 1\n"), [false, true, false]);
        assert_eq!(mask("k:\n  |\n  a\nj: 1\n"), [false, false, true, false]);
        // An explicit indicator: deeper first lines stay part of the body.
        assert_eq!(
            mask("k: |2\n    a\n  b\nj: 1\n"),
            [false, true, true, false]
        );
    }
}

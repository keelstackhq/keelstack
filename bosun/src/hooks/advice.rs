//! Agent advice in the hooks (spec "Enforcement" 1 and 2): the session-start block and the
//! rules pushed when a file of a use case is edited. Any problem means no text, never a failure.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Value, json};

use super::git_out;
use crate::cli::advice::{load_config, load_runtime, tracked};
use crate::core::advice::{Index, active_usecases, rules_for, selected_usecases};
use crate::core::guard::edited_path;

const MAX_BYTES: usize = 4 * 1024;
const MAX_IDS_BYTES: usize = 250;

fn root_of(dir: &Path) -> Option<std::path::PathBuf> {
    git_out(dir, &["rev-parse", "--show-toplevel"]).map(Into::into)
}

/// The session-start block; empty without an active rule.
pub fn block(dir: &Path) -> String {
    let try_block = || -> Option<String> {
        let root = root_of(dir)?;
        let index = load_runtime(&root).ok()?;
        if !index.rules.iter().any(|r| r.is_active()) {
            return None;
        }
        let config = load_config(&root).unwrap_or_default();
        let ids = active_usecases(&index, &config, &tracked(&root).ok()?);
        let mut list = String::new();
        for id in &ids {
            if list.len() + id.len() > MAX_IDS_BYTES {
                list.push_str(", ...");
                break;
            }
            if !list.is_empty() {
                list.push_str(", ");
            }
            list.push_str(id);
        }
        Some(format!(
            "\nAdvice: this repo has security and performance rules for agents.\n\
             Before changing code run `bosun advice show <paths>`.\n\
             MUST rules bind.\n\
             A rule that cannot hold needs a waiver in .bosun/advice.toml, never a silent skip.\n\
             Active use cases: {list}"
        ))
    };
    try_block().unwrap_or_default()
}

/// Add the rules of use cases not yet shown in this session to the hook output `out`.
pub fn push(dir: &Path, input: &Value, out: Option<String>) -> Option<String> {
    let text = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| new_rules(dir, input)));
    let Ok(Some(text)) = text else {
        return out;
    };
    let mut value: Value = match &out {
        Some(o) => match serde_json::from_str(o) {
            Ok(v) => v,
            Err(_) => return out,
        },
        None => json!({"hookSpecificOutput": {"hookEventName": "PreToolUse"}}),
    };
    let joined = match value["hookSpecificOutput"]["additionalContext"].as_str() {
        Some(before) => format!("{before}\n{text}"),
        None => text,
    };
    value["hookSpecificOutput"]["additionalContext"] = json!(joined);
    Some(value.to_string())
}

/// The text to add, after marking its use cases as shown.
fn new_rules(dir: &Path, input: &Value) -> Option<String> {
    let tool = input.get("tool_name")?.as_str()?;
    let path = edited_path(tool, input.get("tool_input")?)?;
    let session = input.get("session_id")?.as_str()?;
    if session.trim().is_empty() || super::session_start::unadopted(dir) {
        return None;
    }
    let root = root_of(dir)?;
    let rel = super::pre_tool_use::repo_relative(&root, dir, &path)?;
    let index = load_runtime(&root).ok()?;
    let selected = selected_usecases(&index, &load_config(&root).unwrap_or_default(), &[rel]);

    // A subagent has the parent's session id but its own context.
    let agent = input.get("agent_id").and_then(Value::as_str).unwrap_or("");
    let key = if agent.is_empty() {
        session.to_string()
    } else {
        format!("{session}-{agent}")
    };
    let name: String = key
        .chars()
        .take(128)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let common = git_out(dir, &["rev-parse", "--git-common-dir"])?;
    let file = dir.join(common).join(format!("bosun/advice/{name}.json"));
    let mut shown: BTreeSet<String> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let new: Vec<String> = selected
        .into_iter()
        .filter(|id| !shown.contains(id))
        .collect();
    if new.is_empty() {
        return None;
    }
    // Specific use cases first; the ones that did not fit come with the next edit.
    let (mut specific, always): (Vec<String>, Vec<String>) = new
        .into_iter()
        .partition(|id| !index.usecases.iter().any(|u| u.id == *id && u.always));
    specific.extend(always);
    let (text, pushed) = render(&index, &specific);
    shown.extend(pushed);
    std::fs::create_dir_all(file.parent()?).ok()?;
    std::fs::write(&file, serde_json::to_string(&shown).ok()?).ok()?;
    (!text.is_empty()).then_some(text)
}

fn also_read(ids: &[&str]) -> String {
    if ids.is_empty() {
        return String::new();
    }
    let flags: String = ids.iter().map(|id| format!(" --usecase {id}")).collect();
    format!("also read: `bosun advice show{flags}`")
}

/// One block per use case with its `must` rules, at most [`MAX_BYTES`] in all.
fn render(index: &Index, ids: &[String]) -> (String, Vec<String>) {
    let mut said: BTreeSet<&str> = BTreeSet::new();
    let mut blocks: Vec<(&str, String)> = Vec::new();
    for usecase in ids
        .iter()
        .filter_map(|id| index.usecases.iter().find(|u| u.id == *id))
    {
        let rules = rules_for(index, std::slice::from_ref(&usecase.id), None, true);
        let lines: String = rules
            .iter()
            .filter(|r| said.insert(&r.id))
            .map(|r| format!("\n- {}: {}", r.id, r.rule))
            .collect();
        if !lines.is_empty() {
            let header = format!("Advice for {} ({})", usecase.id, usecase.when);
            blocks.push((&usecase.id, header + &lines));
        }
    }
    let all: Vec<&str> = blocks.iter().map(|b| b.0).collect();
    // A use case without `must` rules has nothing to push: it counts as shown.
    let mut pushed: Vec<String> = ids
        .iter()
        .filter(|id| !all.contains(&id.as_str()))
        .cloned()
        .collect();
    let mut out = String::new();
    for (n, (id, block)) in blocks.iter().enumerate() {
        let rest = also_read(&all[n + 1..]);
        // Room for this block and for naming everything after it.
        if out.len() + block.len() + rest.len() + 2 > MAX_BYTES {
            let tail = also_read(&all[n..]);
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&tail);
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(block);
        pushed.push((*id).to_string());
    }
    (out, pushed)
}

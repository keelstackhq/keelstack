//! `looks_like_version` (via `ci_input_changed_patched`): only real dependency specs are skipped.
use bosun::gates::ci_ok::ci_input_changed_patched;

fn steered(line: &str) -> bool {
    let patch = format!("@@ -1,3 +1,3 @@\n+    {line}\n");
    ci_input_changed_patched([("package.json", None, Some(patch.as_str()))], &[]).is_some()
}

#[test]
fn bare_git_and_http_prefixes_are_commands() {
    assert!(steered(r#""test": "git diff --exit-code""#));
    assert!(steered(r#""test": "http-server . & vitest""#));
    assert!(steered(r#""test": """#));
}

#[test]
fn real_dependency_specs_are_not_steering() {
    for v in [
        "git+https://github.com/a/b.git",
        "git://github.com/a/b.git",
        "git@github.com:a/b.git",
        "http://example.com/a.tgz",
        "https://example.com/a.tgz",
        "^1.2.3",
        "workspace:*",
    ] {
        assert!(!steered(&format!(r#""dep": "{v}","#)), "{v}");
    }
}

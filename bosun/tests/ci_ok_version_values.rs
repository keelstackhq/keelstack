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

fn patch_steers(patch: &str) -> bool {
    ci_input_changed_patched([("package.json", None, Some(patch))], &[]).is_some()
}

#[test]
fn a_change_after_a_nested_block_inside_a_tool_block_still_steers() {
    // `"jest": {` is context, a nested block closes, then a non-string value changes.
    let patch = "@@ -1,6 +1,6 @@\n   \"jest\": {\n     \"coverageThreshold\": {\n       \"global\": {}\n     },\n+    \"bail\": true\n   }\n";
    assert!(patch_steers(patch));
}

#[test]
fn a_change_after_the_tool_block_closed_does_not_steer() {
    let patch = "@@ -1,6 +1,6 @@\n   \"jest\": {\n     \"a\": {}\n   },\n+  \"private\": true,\n";
    assert!(!patch_steers(patch));
}

//! A bind to the pseudo-task `P` (a plan's own issue) has no task entry: normal risk, no error.

mod common;

use common::fake::FakeGithub;
use common::run;

const NOW: &str = "2026-10-22T10:00:00Z";

#[test]
fn a_bind_to_pseudo_task_p_counts_as_normal_risk() {
    let fake = FakeGithub::start();
    fake.pull(1, "change", "feature", "Closes #7");
    fake.issue(7, "plan issue", &[], "Plan.");
    fake.pull_file(1, "docs/note.md", "modified", 1, 0, Some("@@ -1 +1 @@"));
    // The plan file is absent at the base: a real task bind would fail the check.
    fake.comment(
        7,
        r#"{"bosun":"bind","session":"s","plan":"plans/x.md","item":"M1","task":"P","epic":3}"#,
    );
    let (code, v) = run(&fake, "session_test", NOW, &["risk-check", "1"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["data"]["level"], "normal");
}

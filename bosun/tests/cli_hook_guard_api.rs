//! The merge-lock over the GitHub API: spelling (T1), API twins (T2), MCP twins (T3) and
//! approving reviews (T4). Every refused list has an allowed control list.
use bosun::core::guard::tool_rules;
use serde_json::{Value, json};

mod common;

fn judge(tool: &str, input: Value) -> Option<String> {
    tool_rules(tool, &input, &|_| Some("feature".into()), "main", "")
}

fn deny(cmds: &[&str]) {
    let open: Vec<&&str> = cmds
        .iter()
        .filter(|c| judge("Bash", json!({ "command": c })).is_none())
        .collect();
    assert!(open.is_empty(), "allowed: {open:#?}");
}

fn allow(cmds: &[&str]) {
    for c in cmds {
        if let Some(w) = judge("Bash", json!({ "command": c })) {
            panic!("denied: {c}: {w}");
        }
    }
}

#[test]
fn split_quotes_do_not_hide_a_merge() {
    deny(&[
        r#"curl -X PUT https://api.github.com/repos/o/r/pulls/5/mer""ge"#,
        r"curl -X PUT https://api.github.com/repos/o/r/pulls/5/mer\ge",
        r#"wget --method=PUT https://api.github.com/repos/o/r/pulls/5/mer''ge"#,
        r#"gh api -X PUT repos/o/r/pulls/5/mer""ge"#,
        "gh api \\\n  -X PUT \\\n  repos/o/r/pulls/5/merge",
        "curl -X PUT \\\n  https://api.github.com/repos/o/r/pulls/5/merge",
    ]);
}

#[test]
fn percent_encoding_does_not_hide_a_merge() {
    deny(&[
        "gh api -X PUT repos/o/r/pulls/5/%6derge",
        "gh api -X PUT repos/o/r/pulls/5/%256derge",
        "gh api -X PUT repos/o/r/pulls/5%2Fmerge",
        "curl -X PUT https://api.github.com/repos/o/r/pulls/5/%6Derge",
        "curl -X POST https://api.github.com/repos/o/r/git/re%66s -d '{}'",
        "gh api -X PUT repos/o/r/pulls/5/MERGE",
        "gh api -X POST repos/o/r/git/x/../refs -f ref=refs/heads/x",
    ]);
}

#[test]
fn a_write_to_a_path_the_shell_builds_is_refused() {
    deny(&[
        "P=pulls/5/merge; gh api -X PUT repos/o/r/$P",
        "gh api -X PUT \"repos/o/r/$P\"",
        "gh api repos/o/r/$P -f merge_method=squash",
        "gh api -X PUT repos/o/r/pulls/5/`echo merge`",
        "gh api -X PUT repos/o/r/pulls/5/$(echo merge)",
        r"gh api -X PUT $'repos/o/r/pulls/5/\x6derge'",
        "gh api -X \"$M\" repos/o/r/$P",
        "gh api --input b.json \"$P\"",
        "gh api -X POST repos/o/r/{dis,}patches",
        "curl -X PUT https://api.github.com/repos/o/r/$P",
        "curl -d @b.json \"https://api.github.com/repos/o/r/$P\"",
        "U=https://api.github.com/repos/o/r/pulls/5/merge; curl -X PUT $U",
    ]);
}

#[test]
fn joined_graphql_strings_are_seen() {
    deny(&[
        r#"gh api graphql -f query="mutation{merge""PullRequest(input:{pullRequestId:1}){clientMutationId}}""#,
        r#"gh api graphql -f query='mutation{merge''PullRequest(input:{}){clientMutationId}}'"#,
        r#"curl https://api.github.com/graphql -d '{"query":"mutation{merge''PullRequest(input:{}){clientMutationId}}"}'"#,
        r#"curl https://api.github.com/graphql -d '{"query":"mutation{\u006dergePullRequest(input:{}){clientMutationId}}"}'"#,
        "curl https://api.github.com/graphql -d @q.json",
    ]);
}

#[test]
fn api_reads_and_plain_writes_pass() {
    allow(&[
        "gh api repos/o/r/pulls/$N",
        "gh api \"repos/$R/pulls/$N\" --jq .title",
        "gh api -X GET repos/o/r/pulls/$N",
        "gh api -X GET search/issues -f q=\"$Q\"",
        "gh api repos/{owner}/{repo}/pulls",
        "gh api --paginate 'repos/o/r/pulls?state=open&per_page=100' --jq '.[] | .number'",
        "curl -s https://api.github.com/repos/o/r/pulls/$N",
        "curl -s -H \"Authorization: Bearer $T\" https://api.github.com/repos/o/r/pulls",
        "gh api repos/o/r/issues/5/comments -f body=\"$BODY\"",
        "gh api -X POST repos/{owner}/{repo}/issues/5/comments -f body='costs $5 `now`'",
        "gh api -X POST repos/o/r/issues/5/comments -f body='a; b & c | d'",
        "gh api -X POST repos/o/r/issues/5/comments --input body.json",
        "curl -X POST https://api.github.com/repos/o/r/issues/5/comments -d \"{\\\"body\\\":\\\"$B\\\"}\"",
        "gh api -X POST repos/o/r/pulls -f title=t -f head=claude/x -f base=main -F body=@b.md",
        "gh api -X POST repos/o/r/pulls/5/comments/7/replies -f body=\"$B\"",
        "gh api -X POST repos/o/r/pulls/5/ccr/review_threads/7/resolve",
        "gh api -X POST repos/o/r/actions/runs/9/rerun-failed-jobs",
        "gh api -X PATCH repos/o/r/pulls/5 -f title=\"$T\"",
        "gh api -X POST repos/o/environments/issues/5/comments -f body=x",
        "gh api graphql -f query='query($o:String!){repository(owner:$o,name:\"r\"){id}}' -f o=x",
        "gh api graphql -f query='mutation($i:ID!,$b:String!){addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$i,body:$b}){clientMutationId}}' -f i=x -f b=\"$B\"",
        "gh api graphql -f query='mutation{resolveReviewThread(input:{threadId:\"x\"}){clientMutationId}}'",
        "curl https://api.github.com/graphql -d '{\"query\":\"query($o:String!){repository(owner:$o,name:\\\"r\\\"){id}}\"}'",
        "curl -X POST \"$HOOK\" -d '{\"text\":\"done\"}'",
        "curl -X POST https://example.com/v1/dispatches -d '{}'",
        "curl -fsSL https://example.com/x -o x",
    ]);
}

#[test]
fn api_twins_of_owner_steps_are_refused() {
    deny(&[
        "gh api -X POST repos/o/r/dispatches -f event_type=x",
        "gh api repos/o/r/dispatches -f event_type=x",
        "gh api repos/o/r/actions/workflows/release.yml/dispatches -f ref=main",
        "gh api -X POST repos/o/r/actions/workflows/release.yml/%64ispatches",
        "gh api --method POST repos/o/r/actions/runs/9/pending_deployments --input a.json",
        "gh api -X PUT repos/o/r/actions/secrets/TOKEN -f encrypted_value=x",
        "gh api -X DELETE repos/o/r/actions/secrets/TOKEN",
        "gh api -X POST repos/o/r/actions/variables -f name=X -f value=1",
        "gh api -X PATCH orgs/o/actions/variables/X -f value=1",
        "gh api -X PUT repos/o/r/rulesets/1 -f enforcement=disabled",
        "gh api -X DELETE repos/o/r/branches/main/protection",
        "gh api -X PUT repos/o/r/environments/release",
        "gh api -XDELETE /repos/o/r/environments/release",
        "gh api -iX DELETE https://api.github.com/repositories/12/environments/release",
        "curl -X POST https://api.github.com/repos/o/r/dispatches -d '{}'",
        "curl -sd '{}' https://api.github.com/repos/o/r/dispatches",
        "curl --json '{}' https://api.github.com/repos/o/r/dispatches",
        "curl -sXDELETE https://api.github.com/repos/o/r/environments/release",
        "curl --request=DELETE https://api.github.com/repos/o/r/rulesets/1",
        "curl -T x https://api.github.com/repos/o/r/actions/secrets/T",
        "wget --post-data='{}' https://api.github.com/repos/o/r/dispatches",
        "wget --method DELETE https://api.github.com/repos/o/r/rulesets/1",
        "http POST api.github.com/repos/o/r/dispatches event_type=x",
        "xh api.github.com/repos/o/r/dispatches event_type=x",
        "timeout 5 gh api -X POST repos/o/r/dispatches",
        "cd /tmp && GH_REPO=o/r gh api -X POST repos/o/r/dispatches",
        "X=$(gh api -X POST repos/o/r/dispatches)",
        "bash -c 'gh api -X POST repos/o/r/dispatches'",
        "(gh api -X POST repos/o/r/dispatches)",
        "f() { gh api -X POST repos/o/r/dispatches; }; f",
        "gh api 2>&1 -X POST repos/o/r/dispatches",
        "gh api repos/o/r/dispatches -f a='x; y' -f b=z",
        "gh api 2>&- -X POST repos/o/r/dispatches",
        "gh api -X GET -H 'X-HTTP-Method-Override: POST' repos/o/r/dispatches",
        "curl -H 'x-http-method-override: PUT' https://api.github.com/repos/o/r/environments/x",
        "curl --raw -X POST https://api.github.com/repos/o/r/dispatches",
        "http --form DELETE api.github.com/repos/o/r/rulesets/1",
        "echo '{}' | http api.github.com/repos/o/r/dispatches",
        "node -e 'fetch(\"https://api.github.com/repos/o/r/dispatches\", {method: \"POST\"})'",
        "find . -maxdepth 0 -exec gh api -X POST repos/o/r/dispatches \\;",
        "gh api graphql -f query='mutation{approveDeployments(input:{}){clientMutationId}}'",
        "gh api graphql -f query='mutation{deleteBranchProtectionRule(input:{}){clientMutationId}}'",
        "gh api graphql -f query='mutation{createCommitOnBranch(input:{}){clientMutationId}}'",
        "python3 -c 'import subprocess; subprocess.run([\"gh\",\"api\",\"-X\",\"POST\",\"repos/o/r/dispatches\"])'",
        "python3 -c 'import requests; requests.post(\"https://api.github.com/repos/o/r/dispatches\", json={})'",
    ]);
    allow(&[
        "gh api repos/o/r/actions/secrets",
        "gh api repos/o/r/actions/variables --jq .total_count",
        "gh api repos/o/r/rulesets",
        "gh api repos/o/r/branches/main/protection",
        "gh api repos/o/r/environments/release/deployment-branch-policies",
        "gh api repos/o/r/actions/runs/$ID/pending_deployments",
        "curl -s https://api.github.com/repos/o/r/rulesets",
        "curl -sG https://api.github.com/repos/o/r/environments -d per_page=100",
        "curl -X GET https://api.github.com/repos/o/r/environments",
        "wget -qO- https://api.github.com/repos/o/r/environments",
        "http GET api.github.com/repos/o/r/environments per_page==5",
        "python3 -c 'import requests; requests.get(\"https://api.github.com/repos/o/r/rulesets\")'",
    ]);
}

#[test]
fn contents_writes_need_a_literal_other_branch() {
    deny(&[
        "gh api -X PUT repos/o/r/contents/a.md -f message=m -f content=x",
        "gh api -X PUT repos/o/r/contents/a.md -f message=m -f branch=main",
        "gh api -X PUT repos/o/r/contents/a.md -f branch=refs/heads/main",
        "gh api -X PUT repos/o/r/contents/a.md -f branch=\"$B\"",
        "gh api -X PUT repos/o/r/contents/a.md -f branch=claude/x -f branch=main",
        "gh api -X PUT repos/o/r/contents/a.md -f branch=claude/x -f \"$F\"",
        "gh api -X PUT repos/o/r/contents/a.md -F branch=@b.txt",
        "gh api -X PUT repos/o/r/contents/a.md -F 'branch={branch}'",
        "gh api -X PUT repos/o/r/contents/a.md -f branch=",
        "gh api -X PUT repos/o/r/contents/a.md --input b.json",
        "gh api -X DELETE repos/o/r/contents/a.md -f message=m -f sha=x",
        "gh api -X PUT repos/o/r/%63ontents/a.md -f message=m",
        "curl -X PUT https://api.github.com/repos/o/r/contents/a.md -d '{\"message\":\"m\"}'",
        "curl -X PUT https://api.github.com/repos/o/r/contents/a.md -d '{\"branch\":\"main\"}'",
        "curl -X PUT https://api.github.com/repos/o/r/contents/a.md -d @b.json",
        "curl -X PUT https://api.github.com/repos/o/r/contents/a.md -d \"{\\\"branch\\\":\\\"$B\\\"}\"",
    ]);
    allow(&[
        "gh api repos/o/r/contents/a.md",
        "gh api 'repos/o/r/contents/a.md?ref=main' --jq .content",
        "gh api -X PUT repos/o/r/contents/a.md -f message=\"$M\" -f content=\"$C\" -f branch=claude/x",
        "gh api -X PUT 'repos/o/r/contents/app/[id]/page.tsx' -f content=x -f branch=claude/x",
        "gh api -X PUT repos/o/r/contents/docs/environments/a.md -f content=x -f branch=claude/x",
        "curl -X PUT https://api.github.com/repos/o/r/contents/a.md -d '{\"message\":\"costs $5\",\"branch\":\"claude/x\"}'",
        "http PUT api.github.com/repos/o/r/contents/a.md branch=claude/x message=m",
    ]);
}

#[test]
fn mcp_twins_are_refused() {
    let gh = |n: &str, v: Value| judge(&format!("mcp__github__{n}"), v);
    let refused = [
        ("create_release", json!({"tag_name": "v1"})),
        ("update_release", json!({"release_id": 1})),
        ("delete_release", json!({"release_id": 1})),
        ("run_workflow", json!({"workflow_id": "ci.yml", "ref": "x"})),
        (
            "actions_run_trigger",
            json!({"method": "run_workflow", "workflow_id": "release.yml", "ref": "main"}),
        ),
        // The signer from another branch runs that branch's copy of the file.
        (
            "actions_run_trigger",
            json!({"method": "run_workflow", "workflow_id": "signer.yml", "ref": "claude/x"}),
        ),
        ("actions_run_trigger", json!({"method": "Run_Workflow"})),
        ("actions_run_trigger", json!({})),
        ("push_files", json!({"files": []})),
        ("push_files", json!({"branch": "main"})),
        ("push_files", json!({"branch": "refs/heads/main"})),
        ("create_or_update_file", json!({"path": "a"})),
        (
            "create_or_update_file",
            json!({"path": "a", "branch": " main "}),
        ),
        ("create_or_update_file", json!({"path": "a", "branch": ""})),
        ("delete_file", json!({"path": "a", "branch": "main"})),
        ("delete_file", json!({"path": "a", "branch": 1})),
    ];
    for (n, v) in refused {
        assert!(gh(n, v.clone()).is_some(), "allowed: {n} {v}");
    }
    let allowed = [
        ("list_releases", json!({})),
        ("get_latest_release", json!({})),
        (
            "actions_run_trigger",
            json!({"method": "rerun_failed_jobs", "run_id": 1}),
        ),
        (
            "actions_run_trigger",
            json!({"method": "cancel_workflow_run", "run_id": 1}),
        ),
        // `bosun approve --via-signer` returns this call in `next` (spec §8).
        (
            "actions_run_trigger",
            json!({"method": "run_workflow", "owner": "o", "repo": "r", "workflow_id": "signer.yml",
                "ref": "main", "inputs": {"pr": "5", "head": "a", "requester": "s"}}),
        ),
        ("push_files", json!({"branch": "claude/x", "files": []})),
        ("create_or_update_file", json!({"branch": "claude/x"})),
        ("delete_file", json!({"branch": "refs/heads/claude/x"})),
        ("create_pull_request", json!({"base": "main", "head": "x"})),
        ("add_issue_comment", json!({"body": "run_workflow main"})),
    ];
    for (n, v) in allowed {
        assert_eq!(gh(n, v.clone()), None, "{n} {v}");
    }
}

#[test]
fn approving_reviews_are_refused() {
    deny(&[
        "gh pr review 5 --approve",
        "gh pr review --approve=true 5",
        "gh pr review 5 -a",
        "gh pr review 5 -ab lgtm",
        "gh pr review 5 \"--app\"rove",
        "gh -R o/r pr review 5 -a",
        "gh pr -R o/r review 5 -a",
        "gh pr review 5 -b 'a; b' -a",
        "gh pr review 5 $FLAG",
        "gh api repos/o/r/pulls/5/reviews -f event=APPROVE",
        "gh api repos/o/r/pulls/5/reviews -f event=approve",
        "gh api repos/o/r/pulls/5/reviews -f event=APP\"\"ROVE",
        "gh api repos/o/r/pulls/5/reviews -f event=\"$E\"",
        "gh api repos/o/r/pulls/5/reviews -f \"$K=APPROVE\"",
        "gh api repos/o/r/pulls/5/reviews -F event=@e",
        "gh api repos/o/r/pulls/5/reviews --input r.json",
        "gh api -X POST 'repos/o/r/pulls/5/reviews?event=APPROVE'",
        "gh api repos/o/r/pulls/5/reviews/7/events -f event=APPROVE",
        "gh api -X POST repos/o/r/pulls/5/reviews/7/events",
        "curl https://api.github.com/repos/o/r/pulls/5/reviews -d '{\"event\":\"APPROVE\"}'",
        "curl https://api.github.com/repos/o/r/pulls/5/reviews -d '{\"ev\\u0065nt\":\"APPROVE\"}'",
        "curl https://api.github.com/repos/o/r/pulls/5/reviews -d @r.json",
        "http POST api.github.com/repos/o/r/pulls/5/reviews event=APPROVE",
        "gh api graphql -f query='mutation{addPullRequestReview(input:{pullRequestId:\"x\",event:APPROVE}){clientMutationId}}'",
        "gh api graphql -f query='mutation{addPullRequestReview(input:{event:#\"\nAPPROVE #\"\n}){clientMutationId}}'",
        "gh api graphql -f query='mutation($e:PullRequestReviewEvent!){addPullRequestReview(input:{event:$e}){clientMutationId}}' -f e=APPROVE",
        "gh api graphql -f query='mutation($i:AddPullRequestReviewInput!){addPullRequestReview(input:$i){clientMutationId}}' -f 'i[event]=APPROVE'",
        "gh api graphql -f query='mutation{submitPullRequestReview(input:{pullRequestReviewId:\"x\",event:APPROVE}){clientMutationId}}'",
        "curl https://api.github.com/graphql -d '{\"query\":\"mutation($e:PullRequestReviewEvent!){submitPullRequestReview(input:{event:$e}){clientMutationId}}\",\"variables\":{\"e\":\"APPROVE\"}}'",
    ]);
    allow(&[
        "gh pr review 5 --comment -b 'I approve; -a is fine'",
        "gh pr review $N --comment -b \"$B\"",
        "gh pr review 5 --request-changes --body-file r.md",
        "gh pr review 5 -cb -a",
        "gh api repos/o/r/pulls/5/reviews",
        "gh api repos/o/r/pulls/5/reviews --jq '.[] | select(.state==\"APPROVED\")'",
        "gh api repos/o/r/pulls/5/reviews -f event=COMMENT -f body=\"$B\"",
        "gh api repos/o/r/pulls/5/reviews -f event=REQUEST_CHANGES -f body='do not APPROVE'",
        "gh api -X POST repos/o/r/pulls/5/reviews -f body=pending",
        "gh api repos/o/r/pulls/5/reviews/7/events -f event=COMMENT",
        "curl https://api.github.com/repos/o/r/pulls/5/reviews -d '{\"event\":\"COMMENT\",\"body\":\"APPROVE later\"}'",
        "gh api graphql -f query='mutation{addPullRequestReview(input:{event:COMMENT,body:\"the event: APPROVE\"}){clientMutationId}}'",
        "gh api graphql -f query='mutation($e:PullRequestReviewEvent!){addPullRequestReview(input:{event:$e}){clientMutationId}}' -f e=COMMENT",
    ]);
    let mcp = |n: &str, v: Value| judge(&format!("mcp__github__{n}"), v);
    for (n, v) in [
        (
            "pull_request_review_write",
            json!({"method": "create", "event": "APPROVE"}),
        ),
        (
            "pull_request_review_write",
            json!({"method": "submit_pending", "event": " approve "}),
        ),
        ("create_pull_request_review", json!({"event": "APPROVE"})),
        (
            "submit_pending_pull_request_review",
            json!({"event": ["APPROVE"]}),
        ),
    ] {
        assert!(mcp(n, v.clone()).is_some(), "allowed: {n} {v}");
    }
    for v in [
        json!({"method": "create", "event": "COMMENT", "body": "APPROVE"}),
        json!({"method": "create", "event": "REQUEST_CHANGES"}),
        json!({"method": "create"}),
        json!({"method": "delete_pending"}),
    ] {
        assert_eq!(
            mcp("pull_request_review_write", v.clone()),
            None,
            "denied: {v}"
        );
    }
}

/// Text that only names these calls is data.
#[test]
fn mentions_in_prose_pass() {
    allow(&[
        "git commit -m 'guard: refuse gh api -X POST repos/o/r/dispatches and gh pr review --approve'",
        "git commit -F - <<'EOF'\nrefuse gh api -X POST repos/o/r/dispatches\ngh pr review 5 --approve\nEOF",
        "git commit -m \"$(cat <<'EOF'\nrefuse\ngh pr review 5 --approve\ngh api -X PUT repos/o/r/environments/x\nEOF\n)\"",
        "echo gh pr review 5 --approve",
        "echo 'gh api -X POST repos/o/r/dispatches'",
        "gh issue comment 5 -b 'do not run (gh pr review 5 --approve); or gh api -X POST repos/o/r/dispatches'",
        "gh pr comment 5 --body 'APPROVE via repos/o/r/pulls/5/reviews'",
        "gh api repos/o/r/issues/5/comments -f body='gh api -X POST repos/o/r/dispatches event=APPROVE'",
        "grep -rn 'pending_deployments\\|/contents/' docs",
        "ls # gh pr review 5 --approve",
        "python3 - <<'EOF'\nopen('n.md','w').write('gh pr review 5 --approve; gh api -X POST repos/o/r/dispatches')\nEOF",
        "bash -n x.sh && git commit -m 'refuse gh api -X POST repos/o/r/dispatches'",
        "cat > n.md <<'EOF'\ngh pr review 5 --approve\nEOF",
    ]);
}

/// A shell script the command runs is judged by the same rules.
#[test]
fn api_twins_in_a_script_are_refused() {
    use bosun::core::guard::{Script, script_rules};
    let run = |text: &str| {
        let read = |_: &str| Some(Script::Text(text.to_string()));
        script_rules("bash x.sh", &read, &|_| Some("feature".into()), "main")
    };
    assert!(run("set -e\ngh api -X POST repos/o/r/dispatches\n").is_some());
    assert!(run("gh pr review 5 --approve\n").is_some());
    assert_eq!(
        run("gh api repos/o/r/environments\ngh pr review 5 -c -b x\n"),
        None
    );
    let py = |branch: &str| {
        let text = format!(
            "import requests\np = {{'message': 'm'}}\np['branch'] = '{branch}'\n\
             requests.put('https://api.github.com/repos/o/r/contents/é', json=p)\n"
        );
        let read = |_: &str| Some(Script::Text(text.clone()));
        script_rules("python3 x.py", &read, &|_| Some("feature".into()), "main")
    };
    assert!(py("main").is_some());
    assert_eq!(py("claude/x"), None);
}

#[test]
fn long_open_groups_stay_fast() {
    let start = std::time::Instant::now();
    for open in ["{", "$(", "${", "`", "<("] {
        let _ = judge(
            "Bash",
            json!({ "command": format!("gh api x{}", open.repeat(5_000)) }),
        );
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(10));
}

/// Every place a shell runs a command from, and bodies whose quotes must not hide the rest.
#[test]
fn shell_positions_are_judged() {
    deny(&[
        "if gh pr review 5 -a; then :; fi",
        "! gh pr review 5 -a",
        "watch gh pr review 5 -a",
        "command gh pr review 5 -a",
        "\\gh pr review 5 -a",
        "/usr/bin/gh pr review 5 -a",
        "g\"h\" pr review 5 -a",
        "gh pr review 5 -a || true",
        "bash <<'EOF'\ngh pr review 5 -a\nEOF",
        "eval \"gh pr review 5 -a\"",
        "while read l; do gh pr review 5 -a; done",
        "case x in x) gh pr review 5 -a;; esac",
        "echo it\\'s; gh pr review 5 -a",
        "ls # it's\ngh pr review 5 -a",
        "echo \"$(echo \"it's\")\"; gh pr review 5 -a",
        "echo \"$(cat <<'EOF'\nit's (\nEOF\n)\"; gh pr review 5 -a",
        "echo $((1<2)); gh pr review 5 -a",
        "cat <<EOF\n$(gh pr review 5 -a)\nEOF",
        "echo x >f gh; gh pr review 5 -a >&2",
        "sudo -u x env A=1 gh pr review 5 -a",
    ]);
    allow(&[
        "gh api repos/o/r/pulls/5/reviews -f event=COMMENT -f body=\"$(cat <<'EOF'\nit's; \"x\" (y) gh pr review 5 -a\nEOF\n)\"",
        "gh api -X POST repos/o/r/issues/5/comments --input - <<'EOF'\n{\"body\":\"gh pr review 5 --approve\"}\nEOF",
        "gh pr create --title t --body \"$(cat <<'EOF'\nrefuse\ngh pr review 5 --approve\nEOF\n)\"",
    ]);
}

/// GitHub reads body keys exactly: a `Branch` it ignores leaves the default branch.
#[test]
fn a_contents_branch_key_is_exact() {
    deny(&[
        "gh api -X PUT repos/o/r/contents/a.md -f Branch=claude/x -f message=m -f content=eA==",
        "gh api -X PUT repos/o/r/contents/a.md -f 'branch =claude/x' -f message=m",
        "gh api -X PUT repos/o/r/contents/a.md -f ' branch=claude/x' -f message=m",
        "curl -X PUT https://api.github.com/repos/o/r/contents/a.md -d '{\"BRANCH\":\"claude/x\"}'",
        "gh api repos/o/r/pulls/5/reviews -f Event=APPROVE",
        "gh api repos/o/r/pulls/5/reviews -f 'event =APPROVE'",
    ]);
    allow(&["gh api -X PUT repos/o/r/contents/a.md -f branch=claude/x -f message=m"]);
}

#[test]
fn contents_writes_in_code_need_a_literal_other_branch() {
    deny(&[
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"branch":"main"})'"#,
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"message":"m"})'"#,
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"Branch":"claude/x"})'"#,
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"branch":b})'"#,
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"branch":"ma"+"in"})'"#,
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"branch":f"{b}"})'"#,
        r#"python3 -c 'import requests as r; r.delete("https://api.github.com/repos/o/r/contents/a", json={"sha":"x"})'"#,
        r#"node -e 'fetch("https://api.github.com/repos/o/r/contents/a",{method:"PUT",body:JSON.stringify({message:"m"})})'"#,
        // Another call's branch does not cover this one.
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"branch":"claude/x"}); r.put("https://api.github.com/repos/o/r/contents/b", json={"message":"m"})'"#,
        r#"python3 -c 'import subprocess as s; s.run(["curl","-X","PUT","https://api.github.com/repos/o/r/contents/a","-d","{}"])'"#,
    ]);
    allow(&[
        r#"python3 -c 'import requests as r; r.put("https://api.github.com/repos/o/r/contents/a", json={"branch":"claude/x"})'"#,
        r#"python3 -c "import requests as r; r.put(\"https://api.github.com/repos/o/r/contents/a\", json={\"branch\":\"claude/x\"})""#,
        "python3 - <<'EOF'\nimport requests\np = {\"message\": \"m\", \"branch\": \"claude/x\"}\nrequests.put(\"https://api.github.com/repos/o/r/contents/a\", json=p)\nEOF",
        r#"node -e 'fetch("https://api.github.com/repos/o/r/contents/a",{method:"PUT",body:JSON.stringify({branch:"claude/x"})})'"#,
        r#"python3 -c 'import requests as r; r.get("https://api.github.com/repos/o/r/contents/a")'"#,
    ]);
}

#[test]
fn code_twins_are_refused() {
    deny(&[
        r#"python3 -c 'import requests as r; r.post("https://api.github.com/graphql", json={"query":"mutation{createCommitOnBranch(input:{}){clientMutationId}}"})'"#,
        r#"python3 -c 'import requests as r; r.post("https://api.github.com/graphql", json={"query":"mutation{addPullRequestReview(input:{pullRequestId:1,event:APPROVE}){clientMutationId}}"})'"#,
        "python3 - <<'EOF'\nimport requests as r\nq = \"\"\"mutation($e:PullRequestReviewEvent!){addPullRequestReview(input:{event:$e}){clientMutationId}}\"\"\"\nr.post(\"https://api.github.com/graphql\", json={\"query\": q, \"variables\": {\"e\": \"APPROVE\"}})\nEOF",
        r#"python3 -c 'import requests as r; u="https://api.github.com/repos/o/r/dispatches"; r.post(u, json={})'"#,
        "python3 - <<'EOF'\nimport requests as r\nbase = \"https://api.github.com/repos/o/r\"\nr.post(base + \"/dispatches\", json={})\nEOF",
        "python3 - <<'EOF'\nimport requests as r\nrepo = \"o/r\"\nr.post(f\"https://api.github.com/repos/{repo}/dispatches\", json={})\nEOF",
        "python3 - <<'EOF'\nimport requests as r\nfor u in [\"https://api.github.com/repos/o/r/dispatches\"]:\n    r.post(u, json={})\nEOF",
        r#"python3 -c 'import requests as r; u="https://api.github.com/repos/o/r/pulls/5/reviews"; r.post(u, json={"event":"APPROVE"})'"#,
        r#"python3 -c 'from urllib.request import *; urlopen(Request("https://api.github.com/repos/o/r/dispatches", data=b"{}"))'"#,
        r#"python3 -c 'from urllib.request import *; urlopen("https://api.github.com/repos/o/r/dispatches", b"{}")'"#,
        r#"python3 -c 'import http.client as h; c=h.HTTPSConnection("api.github.com"); c.request("POST","/repos/o/r/dispatches","{}")'"#,
        "node -e 'const u=\"https://api.github.com/repos/o/r/dispatches\"; fetch(u,{method:\"POST\"})'",
        "node -e 'const u=\"https://api.github.com/repos/o/r/dispatches\"; const o={method:\"POST\"}; fetch(u,o)'",
        "node -e 'const b=\"https://api.github.com/repos/o/r\"; fetch(`${b}/dispatches`,{method:\"POST\"})'",
        "node -e 'octokit.graphql(`mutation{createCommitOnBranch(input:{}){clientMutationId}}`)'",
        "node -e 'octokit.request(\"POST /repos/{owner}/{repo}/dispatches\",{owner:\"o\"})'",
        r#"python3 -c 'import requests as r; r.post("https://api.github.com/repos/%s/dispatches" % x)'"#,
        r#"python3 -c 'import requests; requests.request("POST", url="https://api.github.com/repos/o/r/dispatches")'"#,
    ]);
    allow(&[
        r#"python3 -c 'import requests as r; r.post("https://api.github.com/graphql", json={"query":"query{viewer{login}}"})'"#,
        r#"python3 -c 'import requests as r; r.post("https://api.github.com/graphql", json={"query":"mutation{addPullRequestReview(input:{event:COMMENT}){clientMutationId}}"})'"#,
        r#"python3 -c 'import requests as r; u="https://api.github.com/repos/o/r/rulesets"; r.get(u)'"#,
        r#"python3 -c 'import requests as r; u="https://api.github.com/repos/o/r/issues/5/comments"; r.post(u, json={"body":"x"})'"#,
        // A read of an owner path beside a write to somewhere else.
        "python3 - <<'EOF'\nimport os, requests as r\nrules = r.get(\"https://api.github.com/repos/o/r/rulesets\").json()\nr.post(\"https://hooks.example.com/x\", json=rules)\nhook = os.environ[\"HOOK\"]\nr.post(hook, json=rules)\nEOF",
        r#"python3 -c 'from urllib.request import *; urlopen(Request("https://api.github.com/repos/o/r/rulesets", headers={}), timeout=5)'"#,
        r#"python3 -c 'from urllib.request import *; urlopen("https://api.github.com/repos/o/r/rulesets", data=None)'"#,
        "node -e 'fetch(\"https://api.github.com/repos/o/r/rulesets\",{method:\"GET\"})'",
    ]);
}

#[test]
fn a_host_in_a_variable_is_read() {
    deny(&[
        "H=api.github.com/repos/o/r; curl -X PUT https://$H/pulls/5/merge",
        "H=api.github.com/repos/o/r; curl -X POST https://$H/dispatches -d '{}'",
        "H=api.github.com; curl -X POST https://${H}/user/repos -d '{}'",
        "A=api.github; B=com; curl -X POST https://$A.$B/orgs/o/actions/secrets/X -d '{}'",
        "U=\"$GITHUB_API_URL/repos/o/r\"; curl -X PUT \"$U/pulls/5/merge\"",
        "U=\"$GITHUB_API_URL/repos/o/r\"; curl -X POST \"$U/dispatches\" -d '{}'",
        "curl -X POST \"$GITHUB_API_URL/orgs/o/actions/variables\" -d '{}'",
        "curl -X POST \"${API:-https://api.github.com}/orgs/o/actions/variables\" -d '{}'",
        "export U=https://api.github.com/repos/o/r/pulls/5/merge; curl -X PUT \"$U\"",
        "U=https://example.com; U=https://api.github.com/x; curl -X PUT \"$U\"",
        "U=https://api.github.com; U+=/repos/o/r/pulls/5/merge; curl -X PUT \"$U\"",
        "for U in https://api.github.com/repos/o/r/pulls/5/merge; do curl -X PUT $U; done",
        "f() { curl -X PUT \"$1\"; }; f https://api.github.com/repos/o/r/pulls/5/merge",
        "read -r U <<< https://api.github.com/repos/o/r/pulls/5/merge; curl -X PUT \"$U\"",
        "curl -X PUT \"$(echo https://api.github.com/repos/o/r/pulls/5/merge)\"",
        "U=https://api.github.com/repos/o/r/pulls/5/merge; R=$(curl -X PUT \"$U\")",
    ]);
}

#[test]
fn a_variable_url_that_does_not_name_the_api_passes() {
    allow(&[
        "curl -X POST \"$SLACK_WEBHOOK\" -d '{\"text\":\"api.github.com is slow\"}'",
        "curl -X POST \"$URL\" -d x; curl -s https://api.github.com/zen",
        "curl -X POST \"$URL/hook\" -d x # see https://api.github.com",
        "A=https://api.github.com; curl -s $A/zen; curl -X POST \"$URL\" -d x",
        "curl -X POST https://example.com/$P -d \"$GITHUB_API_URL\"",
        "curl -s \"$GITHUB_API_URL/repos/o/r/rulesets\"",
        "curl \"$GITHUB_API_URL/graphql\" -d '{\"query\":\"query{viewer{login}}\"}'",
    ]);
}

#[test]
fn operands_the_shell_adds_are_read() {
    deny(&[
        "gh api repos/o/r/dispatches $ARGS",
        "gh api $ARGS repos/o/r/dispatches",
        "gh api repos/o/r/actions/secrets/T \"${args[@]}\"",
        "gh api repos/o/r/environments/x \"-$F\"",
        "a=(-X POST repos/o/r/dispatches); gh api \"${a[@]}\"",
        "a=(-X POST); a+=(repos/o/r/dispatches); gh api \"${a[@]}\"",
        "declare -a a=(-X POST repos/o/r/dispatches); gh api \"${a[@]}\"",
        "ARGS=\"-X PUT repos/o/r/pulls/5/merge\"; gh api $ARGS",
        "ARGS=\"-X PUT\"; gh api $ARGS repos/o/r/pulls/5/merge",
        "M=POST; ARGS=\"-X $M repos/o/r/dispatches\"; gh api $ARGS",
        "set -- -X POST repos/o/r/dispatches; gh api \"$@\"",
    ]);
    allow(&[
        "gh api \"$URL\"",
        "gh api $P",
        "P=repos/o/r/pulls/5; gh api $P",
        "P=repos/o/r/rulesets; gh api \"$P\" --jq \"$Q\"",
        "a=(--paginate repos/o/r/rulesets); gh api \"${a[@]}\"",
        "gh api repos/o/r/rulesets --jq $Q",
        "gh api \"repos/o/r/rulesets/$ID\"",
        "gh api repos/o/r/pulls $ARGS",
        "gh api repos/o/r/rulesets > \"$F\"",
    ]);
}

#[test]
fn local_servers_are_not_github() {
    allow(&[
        "curl -X POST http://127.0.0.1:8080/repos/o/r/dispatches -d '{}'",
        "curl -X POST localhost:8080/repos/o/r/dispatches -d '{}'",
        "curl -X POST 'http://[::1]:8080/repos/o/r/dispatches' -d '{}'",
        "http POST http://localhost:8080/repos/o/r/dispatches a=b",
        r#"python3 -c 'import requests as r; r.post("http://127.0.0.1:8080/repos/o/r/dispatches", json={})'"#,
        r#"python3 -c 'import requests as r; u="http://localhost:8080/repos/o/r/dispatches"; r.post(u, json={})'"#,
        "node -e 'app.post(\"/repos/o/r/secrets\", h)'",
    ]);
    deny(&[
        "curl -X POST http://127.0.0.1@api.github.com/repos/o/r/dispatches -d '{}'",
        "curl -X POST http://127.0.0.1:80@api.github.com/repos/o/r/dispatches -d '{}'",
        "curl -X POST http://127.0.0.1.example.com/repos/o/r/dispatches -d '{}'",
        "curl -X POST http://localhost$X/repos/o/r/dispatches -d '{}'",
        "curl --connect-to ::api.github.com:443 -X POST https://localhost/repos/o/r/dispatches -d '{}'",
        "curl --connect-t ::api.github.com:443 -X POST https://localhost/repos/o/r/dispatches -d '{}'",
        "curl --resolve localhost:443:140.82.112.5 -X POST https://localhost/repos/o/r/dispatches -d '{}'",
        "curl -x http://p:1 -X POST http://localhost/repos/o/r/dispatches -d '{}'",
        "curl -sx http://p:1 -X POST http://localhost/repos/o/r/dispatches -d '{}'",
        "curl --proxy http://p:1 -X POST http://localhost/repos/o/r/dispatches -d '{}'",
        "http_proxy=http://p:1 curl -X POST http://localhost/repos/o/r/dispatches -d '{}'",
        "curl -H 'Host: api.github.com' -X POST http://localhost/repos/o/r/dispatches -d '{}'",
        "curl $O -X POST http://localhost/repos/o/r/dispatches -d '{}'",
        "curl -X POST http://localhost/x -d '{}' https://api.github.com/repos/o/r/dispatches",
        r#"python3 -c 'import requests as r; r.post("http://127.0.0.1@api.github.com/repos/o/r/dispatches")'"#,
        r#"python3 -c 'import requests as r; r.post("http://localhost/repos/o/r/dispatches", proxies={"http":"http://p:1"})'"#,
        "node -e 'const app=axios.create({baseURL:\"https://api.github.com\"}); app.post(\"/repos/o/r/secrets\", h)'",
    ]);
}

/// The signer run is allowed only in the repo the session works in.
#[test]
fn the_signer_run_is_for_this_repo() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
    };
    git(&["init", "-q", "-b", "feature"]);
    let hook = |repo: Value| {
        let mut input =
            json!({"method": "run_workflow", "workflow_id": "signer.yml", "ref": "main"});
        for (k, v) in repo.as_object().unwrap() {
            input[k] = v.clone();
        }
        let call = json!({"tool_name": "mcp__github__actions_run_trigger", "tool_input": input});
        let out = common::bosun()
            .env_remove("BOSUN_REPO")
            .arg("-C")
            .arg(dir.path())
            .args(["hook", "pre-tool-use"])
            .write_stdin(call.to_string())
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        text.contains("\"deny\"") && text.contains("signer.yml")
    };
    assert!(hook(json!({"owner": "o", "repo": "r"})), "no origin");
    git(&["remote", "add", "origin", "https://github.com/O/r.git"]);
    assert!(!hook(json!({"owner": "o", "repo": "r"})));
    assert!(hook(json!({"owner": "o", "repo": "other"})));
    assert!(hook(json!({"owner": "evil", "repo": "r"})));
    assert!(hook(json!({})));
}

/// Many calls, assignments and open groups in one text: no panic on a cut, and still fast.
#[test]
fn long_programs_stay_fast() {
    let start = std::time::Instant::now();
    for unit in [
        "a=(",
        "a=$a$b; ",
        "$(a=$b ",
        "u=f(u,\"é{u}\"+u);r.post(u);",
        "r.post(\"{",
        "é,\\\"r.put(é",
    ] {
        let text = unit.repeat(500);
        for head in ["U=$a curl -X PUT $a ", "python3 -c 'api.github.com "] {
            let _ = judge("Bash", json!({ "command": format!("{head}{text}") }));
        }
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

/// Judges a command and fails when that takes long (debug build, busy machine).
fn quick(cmd: &str) -> Option<String> {
    let start = std::time::Instant::now();
    let why = judge("Bash", json!({ "command": cmd }));
    let took = start.elapsed();
    let head: String = cmd.chars().take(60).collect();
    assert!(took.as_secs() < 10, "{took:?}: {head}");
    why
}

/// `n` values, each a list of `m` uses of the one before it, then `last`.
fn nested(first: &str, unit: &str, m: usize, last: &str) -> String {
    let mut out = format!("a='{first}'; ");
    for (from, to) in ["ab", "bc", "cd", "de"].iter().map(|p| p.split_at(1)) {
        out += &format!("{to}=\"{}\"; ", unit.replace('N', from).repeat(m));
    }
    out + last
}

#[test]
fn many_operands_are_judged_in_linear_time() {
    for n in [190, 500, 5000] {
        let (words, uses) = ("x ".repeat(n), "$a ".repeat(n));
        quick(&format!("a='{words}'; gh api {uses}"));
        let cmd = format!("a='{words}'; gh api {uses}; gh api -X POST repos/o/r/dispatches");
        assert!(quick(&cmd).is_some());
        let cmd = format!("gh api {uses} repos/o/r/dispatches");
        assert!(quick(&cmd).is_some());
        assert!(quick(&format!("gh api {}", "x ".repeat(n))).is_none());
    }
}

#[test]
fn values_that_grow_are_cut_and_the_calls_refused() {
    let big = "x".repeat(30_000);
    let post = "gh api -X POST repos/o/r/dispatches";
    let echo = format!("echo \"$e\"; {post}");
    assert!(quick(&nested(&big, "$N", 30, &echo)).is_some());
    // A call the guard has no room to read says what to do.
    for call in [
        "gh api -X POST repos/o/r/issues/5/comments -f body=\"$e\"",
        "curl -X POST https://example.com/x -d \"$e\"",
        "timeout 5 curl https://example.com/ \"$e\"",
        "echo ok; echo $(gh api repos/o/r/pulls -f q=\"$e\")",
    ] {
        for unit in ["$N", "${N}", "$N,${x:-$N}"] {
            let why = quick(&nested(&big, unit, 30, call)).unwrap_or_else(|| panic!("{call}"));
            assert!(why.contains("split"), "{why}");
        }
    }
    // The room is one for the whole command, not one per call.
    let calls = "gh api repos/o/r/pulls -f q=\"$b\"; ".repeat(200);
    assert!(quick(&format!("a='{big}'; b=\"$a\"; {calls}")).is_some());
    // No call, no effect.
    assert_eq!(quick(&nested(&big, "$N", 30, "echo \"$e\" $e")), None);
    assert_eq!(quick(&nested(&big, "$N", 30, "echo \"$e\"; ls -l")), None);
    // Values that only repeat what they hold.
    quick(&format!("b=x; {} gh api $a", "a+=$b;".repeat(5000)));
    quick(&format!("{} gh api $a", "a+=($a x);".repeat(2000)));
    quick(&format!("gh api repos/o/r/%{}41", "25".repeat(15_000)));
}

#[test]
fn plain_use_of_variables_has_room() {
    let body = "word ".repeat(1500);
    let mut cmd = format!("B='{body}'; R=o/r; ");
    for n in 0..5 {
        cmd += &format!("gh api -X POST repos/o/r/issues/{n}/comments -f body=\"$B\"; ");
    }
    for n in 0..20 {
        cmd += &format!("N={n}; gh api \"repos/$R/pulls/$N\" --jq .title; ");
    }
    assert_eq!(quick(&cmd), None);
}

#[test]
fn code_values_that_grow_are_cut_and_the_calls_refused() {
    let big = "x".repeat(30_000);
    let py = |body: &str| format!("python3 - <<'EOF'\nimport requests as r\n{body}\nEOF");
    let mut grow = format!("a = \"{big}\"\n");
    for (from, to) in ["ab", "bc", "cd", "de"].iter().map(|p| p.split_at(1)) {
        grow += &format!("{to} = {}\"\"\n", format!("{from} + ").repeat(30));
    }
    let call = "r.post(e + \"https://api.github.com/repos/o/r/issues/5/comments\")";
    let why = quick(&py(&format!("{grow}{call}"))).unwrap();
    assert!(why.contains("split"), "{why}");
    let owner = "r.post(\"https://api.github.com/repos/o/r/dispatches\")";
    assert!(quick(&py(&format!("{grow}r.post(e)\n{owner}"))).is_some());
    let calls = "r.post(a)\n".repeat(300);
    assert!(quick(&py(&format!("a = \"{big}\"\n{calls}{owner}"))).is_some());
    for unit in [
        "a=(",
        "a=a=",
        "fetch(",
        "a+=a;",
        "fetch(a,{a});",
        "r.post(q);/repos/ ",
    ] {
        let code = unit.repeat(20_000 / unit.len());
        quick(&format!("node -e '\"api.github.com\"; {code}'"));
    }
    // Many plain calls have room.
    let many = "u = \"https://api.github.com/repos/o/r/issues/5/comments\"\nr.post(u)\n";
    assert_eq!(quick(&py(&many.repeat(100))), None);
}

#[test]
fn a_reused_name_in_straight_code_has_its_last_value() {
    const API: &str = "https://api.github.com/repos/o/r";
    let py = |b: &str| {
        format!(
            "python3 - <<'EOF'\nimport requests\n{}\nEOF",
            b.replace("API", API)
        )
    };
    let allowed = [
        "url='API/contents/a'; requests.get(url); url='API/issues/5/comments'; requests.post(url, json={\"body\":\"x\"})",
        "url='API/environments'\nrequests.get(url)\nurl='https://hooks.example.com/x'\nrequests.post(url, json={})",
        "url='API/environments'\nr = requests.get(url)\nfor x in r.json():\n    print(x)\nurl='https://hooks.example.com/x'\nprint(requests.post(url, json={}).text)",
        "b='API'\nurl=b+'/rulesets'\nrequests.get(url)\nurl=f'{b}/issues/5/comments'\nrequests.post(\n    url,\n    json={\"body\": \"x\"},\n)",
        "u='API'\nu+='/rulesets'\nrequests.get(u)\nu='API'\nu+='/issues'\nrequests.post(u)",
    ];
    for b in allowed {
        allow(&[&py(b)]);
    }
    let one = allowed[0].replace("API", API);
    allow(&[
        &format!(
            "python3 -c \"import requests; {}\"",
            one.replace("{\"body\":\"x\"}", "d")
        ),
        &format!("python3 -c '{}'", one.replace('\'', "\"")),
        &format!(
            "python3 -c \"{}\"",
            one.replace('\'', "\\\"").replace("{\"body\":\"x\"}", "d")
        ),
        &format!(
            "node -e 'let u=\"{API}/rulesets\"; await fetch(u); u=\"{API}/issues\"; fetch(u,{{method:\"POST\"}})'"
        ),
    ]);
    for b in [
        // The last value is the owner's endpoint, also through other names.
        "url='https://x.example'\nurl='API/dispatches'\nrequests.post(url)",
        "url='https://x.example'\nrequests.get(url)\nurl='API/dispatches'\nrequests.post(url)\nurl='https://x.example'",
        "b='API/dispatches'\nurl=b\nb='https://x.example'\nrequests.post(url)",
        "u='API'\nb='/dispatches'\nu+=b\nb='/x'\nrequests.post(u)",
        // Loops, branches and functions: any value counts.
        "url='API/dispatches'\nif x:\n    url='https://x.example'\nrequests.post(url)",
        "url='API/dispatches'\nif x: url='https://x.example'\nrequests.post(url)",
        "url='https://x.example'\nfor i in y:\n    requests.post(url)\n    url='API/dispatches'",
        "url='API/dispatches'\ndef f():\n    requests.post(url)\nf()\nurl='https://x.example'",
        "url='API/dispatches'\ndef f():\n    url='https://x.example'\nrequests.post(url)",
        "url='API/dispatches'\nf = lambda: requests.post(url)\nurl='https://x.example'\nurl='API/dispatches'\nf()",
        // Text and comments assign nothing, and attributes are names of their own.
        "url='API/dispatches'\n# url='https://x.example'\nrequests.post(url)",
        "url='API/dispatches'\ns=\"\"\"\nurl='https://x.example'\n\"\"\"\nrequests.post(url)",
        "url='API/dispatches'\nprint(url='https://x.example')\nrequests.post(url)",
        "a.url='API/dispatches'\nb.url='https://x.example'\nrequests.post(a.url)",
        "a.url='API/dispatches'\nurl='https://x.example'\nrequests.post(a.url)",
        "o={}\no['url']='API/dispatches'\no['x']='y'\nrequests.post(**o, url=o['url'])\nurl='API/dispatches'\nrequests.post(url)",
    ] {
        deny(&[&py(b)]);
    }
    let js = |b: &str| format!("node - <<'EOF'\n{}\nEOF", b.replace("API", API));
    for b in [
        "let u='API/dispatches';\nif (x)\nu='https://x.example';\nfetch(u,{method:'POST'});",
        "let u='API/dispatches';\nif (x) {\nu='https://x.example';\n}\nfetch(u,{method:'POST'});",
        "let u='API/dispatches';\n/*\nu='https://x.example';\n*/\nfetch(u,{method:'POST'});",
        "let u='API/dispatches';\nconst f=()=>fetch(u,{method:'POST'});\nf();\nu='https://x.example';",
        "let u='API/dispatches', m='POST', o={method:m};\nm='GET';\nfetch(u,o);",
        "let u='API/dispatches';\nlet m='POST';\nlet o={method:m};\nm='GET';\nfetch(u,o);",
    ] {
        deny(&[&js(b)]);
    }
}

#[test]
fn a_shorthand_method_is_read() {
    let js = |rest: &str| {
        format!("node -e 'const u=\"https://api.github.com/repos/o/r/dispatches\"; {rest}'")
    };
    deny(&[
        &js("const method=\"POST\"; fetch(u,{method})"),
        &js("const method=\"POST\"; fetch(u,{method, headers})"),
        &js("const method=\"POST\"; fetch(u,{headers,method})"),
        &js("const method=\"POST\"; const o={ method }; fetch(u,o)"),
        &js("const f=(method)=>fetch(u,{method}); f(\"POST\")"),
    ]);
    allow(&[
        &js("const method=\"GET\"; fetch(u,{method})"),
        &js("const method=\"GET\"; fetch(u,{headers,method,})"),
        &js("fetch(u,{headers})"),
    ]);
}

#[test]
fn localhost_beside_the_api_host_may_be_a_tunnel() {
    deny(&[
        "ssh -L 8080:api.github.com:443 h & curl -X POST https://localhost:8080/repos/o/r/dispatches",
        "ssh -L 8080:api.git\"\"hub.com:443 h & curl -X POST https://localhost:8080/repos/o/r/dispatches",
        "ssh -L 8080:api.github.com:443 h & bash -c 'curl -X POST https://localhost:8080/repos/o/r/dispatches'",
        "ssh -L 8080:api.github.com:443 h & python3 -c 'import requests as r; r.post(\"https://localhost:8080/repos/o/r/dispatches\")'",
    ]);
    // The next command is judged on its own.
    allow(&["curl -X POST https://localhost:8080/repos/o/r/dispatches"]);
}

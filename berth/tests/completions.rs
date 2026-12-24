mod common;

use common::Fixture;

#[test]
fn completions_need_no_repo() {
    let fx = Fixture::new();
    for (shell, mark) in [
        ("bash", "complete -F _berth"),
        ("zsh", "#compdef berth"),
        ("fish", "complete -c berth"),
        ("powershell", "Register-ArgumentCompleter"),
    ] {
        let out = fx
            .berth()
            .current_dir(&fx.home)
            .args(["completions", shell])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{shell}: {err}");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(mark), "{shell}: {text}");
        assert!(text.contains("keep-on-failure"), "{shell}");
    }
}

#[test]
fn completions_json_and_usage() {
    let fx = Fixture::new();
    let json = |args: &[&str]| {
        let out = fx.berth().args(args).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.status.code(), v)
    };
    let (code, v) = json(&["completions", "bash", "--json"]);
    assert_eq!((code, &v["command"]), (Some(0), &"completions".into()));
    assert_eq!(v["items"][0]["key"], "bash");
    let (code, v) = json(&["completions", "tcsh", "--json"]);
    assert_eq!((code, &v["command"]), (Some(2), &"completions".into()));
}

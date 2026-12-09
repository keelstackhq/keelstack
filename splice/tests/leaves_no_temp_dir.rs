//! The shared test helpers leave nothing in `TMPDIR` (fixtures live under `target/`).

mod common;

/// The body the parent test re-runs with `TMPDIR` pointed at an empty directory.
#[test]
fn helper_body() {
    let _ = common::splice_cmd();
    let _ = common::empty_git_config();
}

#[test]
fn leaves_no_temp_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["helper_body", "--exact", "--test-threads=1"])
        .env("TMPDIR", tmp.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let left: Vec<_> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "left behind in TMPDIR: {left:?}");
}

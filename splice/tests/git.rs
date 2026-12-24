mod common;

use common::{
    bare_repo, chan_commit, channel_repo, git_stdout, new_repo_at, template_repo, track_commit,
    tree_snapshot,
};
use splice::git::Git;
use tempfile::tempdir;

#[test]
fn lists_tags_and_extracts_tree() {
    let repo = template_repo(&["v1"]);
    let tags = Git::ls_remote_tags(repo.path().to_str().unwrap()).unwrap();
    assert_eq!(
        tags.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(),
        ["v1.0.0"]
    );
    let dest = tempdir().unwrap().path().join("t");
    Git::extract_tree(&repo.path().join(".git"), &tags[0].1, &dest).unwrap();
    assert!(dest.join("splice.toml").exists());
    assert!(dest.join("pieces/base/piece.toml").exists());
    assert!(!dest.join(".git").exists());
}

#[test]
fn mirror_clone_then_fetch_and_rev_parse() {
    let repo = template_repo(&["v1"]);
    let url = repo.path().to_str().unwrap();
    let cache = tempdir().unwrap();
    let mirror = cache.path().join("git/abc.git");
    Git::ensure_mirror(url, &mirror).unwrap();
    let sha = Git::rev_parse(&mirror, "v1.0.0").unwrap();
    assert_eq!(sha.len(), 40);
    // second call takes the fetch path and still works
    Git::ensure_mirror(url, &mirror).unwrap();
    assert_eq!(Git::rev_parse(&mirror, "v1.0.0").unwrap(), sha);
    assert!(Git::rev_parse(&mirror, "nope").is_err());
}

#[test]
fn ls_remote_failure_is_env_error_exit_3() {
    let missing = tempdir().unwrap();
    let err = Git::ls_remote_tags(missing.path().join("none").to_str().unwrap()).unwrap_err();
    assert_eq!(err.exit_code(), 3);
}

#[test]
fn init_and_is_clean() {
    let plain = tempdir().unwrap();
    assert_eq!(Git::is_clean(plain.path()).unwrap(), None);
    Git::init(plain.path()).unwrap();
    assert_eq!(Git::is_clean(plain.path()).unwrap(), Some(true));
    std::fs::write(plain.path().join("x"), "1").unwrap();
    assert_eq!(Git::is_clean(plain.path()).unwrap(), Some(false));
}

#[test]
fn template_repo_is_reproducible() {
    let a = template_repo(&["v1"]);
    let b = template_repo(&["v1"]);
    assert_eq!(tree_snapshot(a.path()), tree_snapshot(b.path()));
    let head = |p: &std::path::Path| Git::rev_parse(&p.join(".git"), "HEAD").unwrap();
    assert_eq!(head(a.path()), head(b.path()));
}

#[test]
fn channel_repo_has_subdir_and_tags() {
    let repo = channel_repo(&["v1", "v2"]);
    let p = repo.path();
    assert_eq!(git_stdout(p, &["tag"]), "v1.0.0\nv2.0.0");
    assert!(p.join("channel/splice.toml").is_file());
    assert!(p.join("README.md").is_file());
    let tree = || git_stdout(p, &["rev-parse", "HEAD:channel"]);
    let before = tree();
    let outside = track_commit(p, false);
    assert_eq!(outside.len(), 40);
    assert_eq!(tree(), before);
    let inside = track_commit(p, true);
    assert_eq!(git_stdout(p, &["rev-parse", "HEAD"]), inside);
    assert_ne!(tree(), before);
}

#[test]
fn chan_commit_leaves_clean_tree() {
    let tpl = template_repo(&["v1"]);
    let repo = new_repo_at(&tpl, "v1.0.0");
    assert_eq!(Git::is_clean(repo.path()).unwrap(), Some(true));
    std::fs::write(repo.path().join("scratch.txt"), "x\n").unwrap();
    chan_commit(repo.path(), &["check"]);
    assert_eq!(Git::is_clean(repo.path()).unwrap(), Some(true));
}

#[test]
fn bare_repo_has_one_commit_and_no_lock() {
    let repo = bare_repo();
    assert_eq!(
        git_stdout(repo.path(), &["rev-list", "--count", "HEAD"]),
        "1"
    );
    assert!(!repo.path().join(".splice").exists());
}

#[test]
fn tree_id_of_subdir() {
    let repo = channel_repo(&["v1"]);
    let p = repo.path();
    let git_dir = p.join(".git");
    let head = git_stdout(p, &["rev-parse", "HEAD"]);
    assert_eq!(
        Git::tree_id(&git_dir, &head, Some("channel")).unwrap(),
        git_stdout(p, &["rev-parse", "HEAD:channel"])
    );
    assert_eq!(
        Git::tree_id(&git_dir, &head, None).unwrap(),
        git_stdout(p, &["rev-parse", "HEAD^{tree}"])
    );
    assert_eq!(
        Git::tree_id(&git_dir, &head, Some("nope"))
            .unwrap_err()
            .exit_code(),
        3
    );
}

#[test]
fn is_ancestor_follows_history() {
    let repo = template_repo(&["v1", "v2"]);
    let dir = repo.path().join(".git");
    let v1 = git_stdout(repo.path(), &["rev-parse", "v1.0.0"]);
    let v2 = git_stdout(repo.path(), &["rev-parse", "v2.0.0"]);
    assert!(Git::is_ancestor(&dir, &v1, &v2).unwrap());
    assert!(Git::is_ancestor(&dir, &v1, &v1).unwrap());
    assert!(!Git::is_ancestor(&dir, &v2, &v1).unwrap());
    let bogus = "0123456789abcdef0123456789abcdef01234567";
    assert!(matches!(
        Git::is_ancestor(&dir, bogus, &v1),
        Err(splice::error::SpliceError::Env(_))
    ));
}

#[test]
fn ignored_streams_thousands_of_paths_without_deadlock() {
    let repo = tempdir().unwrap();
    common::git(repo.path(), "2026-01-01T00:00:00Z", &["init", "-q"]);
    std::fs::write(repo.path().join(".gitignore"), "out/\n").unwrap();
    let rels: Vec<String> = (0..6000)
        .map(|i| format!("out/some/long/nested/directory/file-number-{i}.txt"))
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    let dir = repo.path().to_path_buf();
    let sent = rels.clone();
    std::thread::spawn(move || tx.send(Git::ignored(&dir, &sent)).ok());
    let hits = rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("check-ignore deadlocked")
        .unwrap()
        .unwrap();
    assert_eq!(hits.len(), rels.len());
}

/// Two processes may want the same new mirror at once: both must succeed, the mirror must be
/// whole, and no temporary clone may stay behind.
#[test]
fn concurrent_first_fetches_of_one_mirror_both_succeed() {
    let tpl = template_repo(&["v1", "v2"]);
    let url = tpl.path().to_str().unwrap();
    for _ in 0..10 {
        let cache = tempdir().unwrap();
        let mirror = cache.path().join("git").join("m.git");
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            let fetch = || {
                start.wait();
                Git::ensure_mirror(url, &mirror)
            };
            let (a, b) = (s.spawn(fetch), s.spawn(fetch));
            a.join().unwrap().unwrap();
            b.join().unwrap().unwrap();
        });
        assert_eq!(
            Git::ls_remote_tags(mirror.to_str().unwrap()).unwrap().len(),
            2
        );
        assert_eq!(entries(mirror.parent().unwrap()), ["m.git"]);
    }
}

#[test]
fn failed_clone_leaves_nothing_behind() {
    let cache = tempdir().unwrap();
    let missing = cache.path().join("no-such-repo");
    let mirror = cache.path().join("git").join("m.git");
    let err = Git::ensure_mirror(missing.to_str().unwrap(), &mirror).unwrap_err();
    assert_eq!(err.exit_code(), 3);
    assert!(entries(mirror.parent().unwrap()).is_empty());
}

fn entries(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

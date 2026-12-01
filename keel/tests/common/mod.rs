//! Shared by the integration tests. Not a test file itself.
#![allow(dead_code)]
use std::os::unix::fs::symlink;
use std::path::Path;

/// System tools a stub script or git may use. Everything keel itself calls (gh, npm, node, splice,
/// bosun, hoist, berth, fly, cargo, curl, ...) is deliberately absent: a test that wants one
/// stubs it, so a real copy in /usr/bin is never picked up.
const SYSTEM: [&str; 36] = [
    "sh", "bash", "env", "basename", "dirname", "cat", "mkdir", "ln", "rm", "cp", "mv", "chmod",
    "touch", "printf", "sed", "grep", "awk", "head", "tail", "sort", "cut", "tr", "date", "sleep",
    "git", "wc", "tee", "true", "false", "test", "uname", "id", "readlink", "mktemp", "diff", "ls",
];

/// `PATH` for a child under test: `stubs` first, then a directory next to it holding symlinks to
/// the allow-listed system tools only (never the whole of /usr/bin).
pub fn hermetic_path(stubs: &Path) -> String {
    let sys = stubs.with_file_name(format!(
        "{}-sys",
        stubs
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("stubs")
    ));
    hermetic_path_in(stubs, &sys)
}

/// Same, with the directory of system-tool symlinks given (it is created when missing).
pub fn hermetic_path_in(stubs: &Path, sys: &Path) -> String {
    if !sys.exists() {
        std::fs::create_dir_all(sys).unwrap();
        for t in SYSTEM {
            if stubs.join(t).exists() {
                continue;
            }
            for d in ["/usr/bin", "/bin"] {
                let p = Path::new(d).join(t);
                if p.exists() {
                    let _ = symlink(&p, sys.join(t));
                    break;
                }
            }
        }
    }
    format!("{}:{}", stubs.display(), sys.display())
}

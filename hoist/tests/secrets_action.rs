//! The GitHub action `keelstackhq/keelstack/hoist/secrets` (`secrets/action.yml`, spec §15.8): the inputs
//! hull's workflows pass, no `${{ }}` inside a script, sops pinned like CI, and the arguments the
//! exec step gives `hoist secrets exec` (run against a stub `hoist`, nothing downloaded).

mod common;

use std::path::Path;
use std::process::Command;
use yaml_serde::Value;

fn action() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("secrets/action.yml");
    yaml_serde::from_str(&std::fs::read_to_string(path).expect("secrets/action.yml")).unwrap()
}

fn steps(a: &Value) -> Vec<Value> {
    a["runs"]["steps"].as_sequence().expect("steps").clone()
}

#[test]
fn the_action_takes_what_hull_passes_and_keeps_inputs_out_of_scripts() {
    let a = action();
    assert_eq!(a["runs"]["using"].as_str(), Some("composite"));
    let inputs: Vec<&str> = a["inputs"]
        .as_mapping()
        .expect("inputs")
        .keys()
        .map(|k| k.as_str().unwrap())
        .collect();
    assert_eq!(
        inputs,
        [
            "env",
            "keys",
            "run",
            "app-id",
            "app-key",
            "age-key",
            "workflow-run-path",
            "sha256"
        ]
    );
    for s in steps(&a) {
        // Inputs reach scripts through `env:` only, and no other action runs with the key.
        let run = s["run"].as_str().expect("every step is a script");
        assert!(!run.contains("${{"), "{run}");
        assert!(s.get("uses").is_none());
    }
    // The age key reaches only the exec step.
    let with_key: Vec<_> = steps(&a)
        .iter()
        .filter(|s| s["env"].get("SOPS_AGE_KEY").is_some())
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(with_key, ["Run with secrets"]);
    // A job-level HOIST_SECRETS_TOKEN would skip the App's narrow mint: blanked.
    let exec = steps(&a)
        .into_iter()
        .find(|s| s["name"] == "Run with secrets")
        .unwrap();
    assert_eq!(exec["env"]["HOIST_SECRETS_TOKEN"].as_str(), Some(""));
}

#[test]
fn sops_is_pinned_as_ci_pins_it() {
    let install = steps(&action())[0]["run"].as_str().unwrap().to_string();
    let ci = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows/ci.yml"),
    )
    .unwrap();
    let amd64 = "e5bec3346a873ae91d871550f3e698c1aad962aff462a080e40f25fde17fef6b";
    assert!(ci.contains(amd64) && install.contains(amd64));
    assert!(install.contains("v3.13.3"));
    // arm64, from sops-v3.13.3.checksums.txt.
    assert!(install.contains("53b0abacd38ef1b12a66d6c100956691b9cefce018d91f81e73ddf7438b94d77"));
}

/// Runs the exec step's script with a stub `hoist` that prints its arguments, one per line.
fn exec_args(workflow_run_path: &str, run: &str) -> Vec<String> {
    let a = action();
    let script = steps(&a)
        .into_iter()
        .find(|s| s["name"] == "Run with secrets")
        .expect("exec step")["run"]
        .as_str()
        .unwrap()
        .to_string();
    let dir = tempfile::tempdir().unwrap();
    common::write_script(
        &dir.path().join("hoist"),
        b"#!/bin/sh\nprintf '%s\\n' \"${PATH%%:*}\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done\n",
        0o755,
    );
    let out = Command::new("bash")
        .arg("-c")
        .arg(&script)
        .env("HOIST_BIN_DIR", dir.path())
        .env("INPUT_ENV", "preview")
        .env("INPUT_KEYS", "A,B")
        .env("INPUT_RUN", run)
        .env("INPUT_WORKFLOW_RUN_PATH", workflow_run_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut lines: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    // sops is found on PATH: the action's bin dir comes first.
    assert_eq!(lines.remove(0), dir.path().to_str().unwrap());
    lines
}

#[test]
fn the_exec_step_passes_the_inputs_as_arguments_never_as_code() {
    let run = "node x.mjs deploy \"$(id)\"; echo done";
    let args = exec_args("", run);
    let want = [
        "secrets", "exec", "--env", "preview", "--keys", "A,B", "--", "bash", "-eo", "pipefail",
        "-c", run,
    ];
    assert_eq!(args, want);
    let args = exec_args(".github/workflows/preview.yml", "x");
    assert_eq!(
        args[6..8],
        ["--workflow-run-path", ".github/workflows/preview.yml"]
    );
}

/// Runs the install step against stubs: `curl` serves a fake npm package whose `hoist` leaves a
/// marker when executed. Returns the output, the curl command lines and whether it ran.
fn install(sha256: &str) -> (std::process::Output, Vec<String>, bool) {
    let script = steps(&action())[0]["run"].as_str().unwrap().to_string();
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    for sub in ["stubs", "pkg/package/bin", "temp"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    common::write_script(&d.join("pkg/package/bin/hoist"), FAKE_HOIST, 0o755);
    let tar = Command::new("tar")
        .arg("-czf")
        .arg(d.join("hoist.tgz"))
        .arg("-C")
        .arg(d.join("pkg"))
        .arg("package/bin/hoist")
        .status()
        .unwrap();
    assert!(tar.success());
    let integrity = Command::new("bash")
        .arg("-c")
        .arg("openssl dgst -sha512 -binary \"$1\" | base64 -w 0")
        .arg("_")
        .arg(d.join("hoist.tgz"))
        .output()
        .unwrap();
    let pkg = if cfg!(target_arch = "aarch64") {
        "hoist-linux-arm64"
    } else {
        "hoist-linux-x64"
    };
    let version = env!("CARGO_PKG_VERSION");
    std::fs::write(
        d.join("meta.json"),
        format!(
            r#"{{"dist":{{"tarball":"https://registry.npmjs.org/@keelstackhq/{pkg}/-/{pkg}-{version}.tgz","integrity":"sha512-{}"}}}}"#,
            String::from_utf8(integrity.stdout).unwrap()
        ),
    )
    .unwrap();
    common::write_script(
        &d.join("stubs/curl"),
        br#"#!/bin/bash
printf '%s\n' "$*" >> "$STUB/curl.log"
out=/dev/stdout
url=${!#}
while [ $# -gt 0 ]; do
  case "$1" in -*o) out=$2; shift ;; esac
  shift
done
case "$url" in
  *.tgz) cat "$STUB/hoist.tgz" > "$out" ;;
  *registry.npmjs.org*) cat "$STUB/meta.json" > "$out" ;;
  *) echo sops > "$out" ;;
esac
"#,
        0o755,
    );
    // The fake sops cannot match its pin: `-c` passes, hashing stays real.
    common::write_script(
        &d.join("stubs/sha256sum"),
        b"#!/bin/sh\n[ \"$1\" = -c ] && { cat >/dev/null; exit 0; }\nexec /usr/bin/sha256sum \"$@\"\n",
        0o755,
    );
    let out = Command::new("bash")
        .arg("-c")
        .arg(&script)
        .env(
            "PATH",
            format!(
                "{}:{}",
                d.join("stubs").display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .env("STUB", d)
        .env("MARKER", d.join("ran"))
        .env("RUNNER_OS", "Linux")
        .env(
            "RUNNER_ARCH",
            if cfg!(target_arch = "aarch64") {
                "ARM64"
            } else {
                "X64"
            },
        )
        .env("RUNNER_TEMP", d.join("temp"))
        .env("GITHUB_OUTPUT", d.join("output"))
        .env(
            "ACTION_PATH",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("secrets"),
        )
        .env("INPUT_SHA256", sha256)
        .output()
        .unwrap();
    let log = std::fs::read_to_string(d.join("curl.log")).unwrap_or_default();
    let ran = d.join("ran").exists();
    (out, log.lines().map(str::to_string).collect(), ran)
}

const FAKE_HOIST: &[u8] = b"#!/bin/sh\n: > \"$MARKER\"\n";

fn sha256_of(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn a_wrong_sha256_fails_before_the_binary_runs() {
    let (out, _, ran) = install(&"0".repeat(64));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{stdout}");
    assert!(
        stdout.contains("::error::the sha256 input does not match"),
        "{stdout}"
    );
    assert!(!ran, "the unverified binary was executed");
}

#[cfg(target_os = "linux")]
#[test]
fn a_matching_sha256_installs_and_an_empty_one_warns() {
    for (sha, warns) in [(sha256_of(FAKE_HOIST), false), (String::new(), true)] {
        let (out, curls, ran) = install(&sha);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            stdout.contains("::warning::the sha256 input is empty"),
            warns,
            "{stdout}"
        );
        assert!(ran);
        assert_eq!(curls.len(), 3, "{curls:?}");
        for c in curls {
            assert!(
                c.contains("--retry 3 --connect-timeout 15 --max-time 180"),
                "{c}"
            );
        }
    }
}

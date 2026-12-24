mod common;

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const D: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// A health server: `/ok` answers 200 with the digest, `/sick` 503. Stops on drop.
struct Health {
    url: String,
    stop: Arc<AtomicBool>,
}
impl Health {
    fn start() -> Health {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr().to_ip().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        std::thread::spawn(move || {
            while !s2.load(Ordering::Relaxed) {
                if let Ok(Some(req)) = server.recv_timeout(std::time::Duration::from_millis(50)) {
                    let sick = req.url() == "/sick";
                    let body = format!("running {D}");
                    let r = tiny_http::Response::from_string(body).with_status_code(if sick {
                        503
                    } else {
                        200
                    });
                    let _ = req.respond(r);
                }
            }
        });
        Health { url, stop }
    }
}
impl Drop for Health {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn cell(name: &str, wave: &str, url: &str) -> String {
    format!(
        "[[cell]]\nname = \"{name}\"\nwave = \"{wave}\"\ndriver = \"command\"\nhealth_url = \"{url}\"\n\
         health_timeout_secs = 1\nhealth_interval_secs = 1\nhealth_contains = \"{{digest}}\"\n\
         [cell.command]\ndeploy = [\"./dep\", \"{{cell}}\", \"{{image}}\"]\n\
         rollback = [\"./rb\", \"{{cell}}\", \"{{image}}\"]\ncurrent = [\"./cur\", \"{{cell}}\"]\n"
    )
}

fn setup(cells: &[(&str, &str, String)]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let mut t = String::from("version = 1\nimage = \"reg/app\"\n");
    for (n, w, u) in cells {
        t += &cell(n, w, u);
    }
    fs::write(d.path().join("cells.toml"), t).unwrap();
    for (name, out) in [("dep", ""), ("rb", ""), ("cur", "echo reg/app@sha256:old")] {
        let p = d.path().join(name);
        common::write_script(
            &p,
            format!("#!/bin/sh\necho \"{name} $@\" >> calls.log\n{out}\n").as_bytes(),
            0o755,
        );
    }
    d
}

fn run(dir: &Path, args: &[&str], code: i32) -> Value {
    let out = common::hoist()
        .arg("-C")
        .arg(dir)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn calls(dir: &Path) -> String {
    fs::read_to_string(dir.join("calls.log")).unwrap_or_default()
}

#[test]
fn plan_lists_waves_and_runs_nothing() {
    let h = Health::start();
    let d = setup(&[
        ("big", "dedicated", format!("{}/ok", h.url)),
        ("try", "trial", format!("{}/ok", h.url)),
    ]);
    let r = run(d.path(), &["fleet", "plan", "--digest", D], 0);
    assert_eq!(r["command"], "fleet plan");
    assert_eq!(r["items"][0]["key"], "try");
    assert_eq!(r["items"][1]["key"], "big");
    assert!(
        r["items"][0]["reason"]
            .as_str()
            .unwrap()
            .contains(&format!("reg/app@{D}"))
    );
    assert_eq!(calls(d.path()), "", "plan ran a command");
}

#[test]
fn rollout_deploys_in_wave_order() {
    let h = Health::start();
    let d = setup(&[
        ("big", "dedicated", format!("{}/ok", h.url)),
        ("try", "trial", format!("{}/ok", h.url)),
    ]);
    let r = run(d.path(), &["fleet", "rollout", "--digest", D], 0);
    assert_eq!(r["items"][0]["action"], "ok");
    let c = calls(d.path());
    let lines: Vec<&str> = c.lines().filter(|l| l.starts_with("dep")).collect();
    assert_eq!(
        lines,
        [
            format!("dep try reg/app@{D}"),
            format!("dep big reg/app@{D}")
        ]
    );
}

#[test]
fn failure_stops_rolls_back_and_exits_1() {
    let h = Health::start();
    let d = setup(&[
        ("try", "trial", format!("{}/sick", h.url)),
        ("big", "dedicated", format!("{}/ok", h.url)),
    ]);
    let r = run(d.path(), &["fleet", "rollout", "--digest", D], 1);
    assert_eq!(r["ok"], false);
    assert_eq!(r["items"][0]["action"], "drift");
    assert_eq!(r["items"][1]["action"], "pending");
    let c = calls(d.path());
    assert!(c.contains("rb try reg/app@sha256:old"), "{c}");
    assert!(!c.contains("big"), "{c}");
}

/// The commands run in their own process group, so hoist has to pass Ctrl-C and CI
/// cancellation on to them.
#[test]
#[cfg(unix)]
fn a_signal_to_hoist_also_kills_the_running_command() {
    let d = setup(&[("try", "trial", "http://127.0.0.1:9/".into())]);
    common::write_script(
        &d.path().join("dep"),
        b"#!/bin/sh\n(sleep 1; touch survived) &\ntouch started\nwait\n",
        0o755,
    );
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_hoist"))
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .arg("-C")
        .arg(d.path())
        .args(["fleet", "rollout", "--digest", D])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pause = std::time::Duration::from_millis(20);
    for _ in 0..500 {
        if d.path().join("started").exists() {
            break;
        }
        std::thread::sleep(pause);
    }
    assert!(d.path().join("started").exists(), "deploy never started");
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    assert!(!child.wait().unwrap().success());
    std::thread::sleep(std::time::Duration::from_millis(1300));
    assert!(!d.path().join("survived").exists(), "grandchild lived on");
}

#[test]
fn schema_errors_exit_3() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("cells.toml");
    let bad: [(&str, &str); 5] = [
        ("version = 1\nbogus = 1\n[[cell]]\n", "bogus"),
        ("version = 2\n", "version"),
        (
            "version = 1\n[[cell]]\nname=\"a\"\nwave=\"nope\"\ndriver=\"command\"\nhealth_url=\"http://x\"\n[cell.command]\ndeploy=[\"d\"]\nrollback=[\"r\"]\n",
            "wave `nope`",
        ),
        (
            "version = 1\n[[cell]]\nname=\"a\"\nwave=\"trial\"\ndriver=\"fly\"\nhealth_url=\"http://x\"\n[cell.fly]\napp=\"a\"\n",
            "image",
        ),
        (
            "version = 1\n[[cell]]\nname=\"a\"\nwave=\"trial\"\ndriver=\"command\"\nhealth_url=\"http://x\"\n[cell.command]\ndeploy=[\"d\",\"{oops}\"]\nrollback=[\"r\"]\n",
            "{oops}",
        ),
    ];
    for (text, needle) in bad {
        fs::write(&f, text).unwrap();
        let r = run(d.path(), &["fleet", "plan", "--digest", D], 3);
        let m = r["error"]["message"].as_str().unwrap();
        assert!(m.contains(needle) && m.contains("cells.toml"), "{m}");
    }
    let r = run(d.path(), &["fleet", "plan", "--digest", "latest"], 3);
    assert!(r["error"]["message"].as_str().unwrap().contains("--digest"));
}

#[test]
fn schema_file_is_json_and_closed() {
    let text = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/schema/cells.schema.json"
    ))
    .unwrap();
    let schema: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(schema["additionalProperties"], false);
    // The example file parses with the model and only uses keys the schema lists.
    let ex =
        fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/cells.toml")).unwrap();
    hoist::fleet::CellsFile::parse(&ex, "examples/cells.toml").unwrap();
    let doc: toml::Value = toml::from_str(&ex).unwrap();
    let props = schema["properties"].as_object().unwrap();
    for k in doc.as_table().unwrap().keys() {
        assert!(props.contains_key(k), "top-level {k} missing from schema");
    }
    let cell_props = schema["$defs"]["cell"]["properties"].as_object().unwrap();
    for c in doc["cell"].as_array().unwrap() {
        for k in c.as_table().unwrap().keys() {
            assert!(cell_props.contains_key(k), "cell.{k} missing from schema");
        }
    }
}

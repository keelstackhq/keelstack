use crate::exec::{Cmd, Runner};
use crate::pins::{ToolPin, platform_key};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha512};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn sha512_b64(bytes: &[u8]) -> String {
    STANDARD.encode(Sha512::digest(bytes))
}

/// `linux_x64` -> `linux-x64`, `darwin_arm64` -> `darwin-arm64` (`platform_key` already uses
/// npm's OS names).
pub fn npm_platform(key: &str) -> String {
    let (os, arch) = key.split_once('_').unwrap_or((key, ""));
    format!("{os}-{arch}")
}

pub struct TmpDir(PathBuf);
impl TmpDir {
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn new(tool: &str) -> std::io::Result<TmpDir> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let p = std::env::temp_dir().join(format!(
            "keel-npm-{tool}-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        // Private and non-recursive: an existing path (someone else's) is an error.
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&p)?;
        Ok(TmpDir(p))
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `npm pack --silent <spec>` in `dir`; verify the tarball's sha512 against `want`.
fn pack_verified(r: &dyn Runner, dir: &Path, spec: &str, want: &str) -> Result<PathBuf, String> {
    let c = Cmd::new("npm", &["pack", "--silent", spec]).dir(dir);
    let o = r.run(&c);
    let name = o
        .stdout
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .map(str::trim);
    let (0, Some(name)) = (o.code, name) else {
        return Err(super::failure(&c, &o));
    };
    let path = dir.join(name);
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read the packed {spec}: {e}"))?;
    let got = sha512_b64(&bytes);
    if got != want {
        return Err(format!(
            "sha512 mismatch for {spec}: expected {want}, got {got}; nothing was installed. \
             Update keel or point KEEL_PINS at a pins file that matches the registry"
        ));
    }
    Ok(path)
}

/// Both tarballs of `tool` at its pin (§6), packed into `tmp` and verified. Never returns an
/// unverified tarball.
fn pack_pinned(
    r: &dyn Runner,
    tool: &str,
    pin: &ToolPin,
    tmp: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    let v = &pin.version;
    let key = platform_key();
    let unverified = |why: String| {
        format!(
            "cannot install {tool} {v}: {why}; update keel or set KEEL_PINS to a pins file with \
             its sha512s (keel never installs an unverified tool)"
        )
    };
    let Some(sha) = &pin.sha512 else {
        return Err(unverified("no sha512 is recorded for this version".into()));
    };
    let Some(plat_sha) = sha.platform.get(&key) else {
        return Err(unverified(format!(
            "no sha512 is recorded for platform {key}"
        )));
    };
    let launcher = pack_verified(r, tmp, &format!("@keelstackhq/{tool}@{v}"), &sha.launcher)?;
    let platform = pack_verified(
        r,
        tmp,
        &format!("@keelstackhq/{tool}-{}@{v}", npm_platform(&key)),
        plat_sha,
    )?;
    Ok((launcher, platform))
}

/// Install `tool` at its pin (§6): verify both tarballs, then `npm install -g` them.
/// Never installs an unverified tarball.
pub fn install_pinned(r: &dyn Runner, tool: &str, pin: &ToolPin) -> Result<(), String> {
    let tmp = TmpDir::new(tool).map_err(|e| format!("cannot make a temp dir: {e}"))?;
    let (launcher, platform) = pack_pinned(r, tool, pin, &tmp.0)?;
    let (l, p) = (launcher.to_string_lossy(), platform.to_string_lossy());
    let c = Cmd::new(
        "npm",
        &[
            "install",
            "-g",
            "--ignore-scripts",
            "--omit=optional",
            &l,
            &p,
        ],
    )
    .dir(&tmp.0);
    let o = r.run(&c);
    if o.code != 0 {
        return Err(super::failure(&c, &o));
    }
    activate(r, tool, &pin.version)
}

/// The directory `npm install -g` puts binaries in: `npm prefix -g`, plus `bin` off Windows.
pub fn global_bin_dir(r: &dyn Runner) -> Result<PathBuf, String> {
    let c = Cmd::new("npm", &["prefix", "-g"]);
    let o = r.run(&c);
    let prefix = o.stdout.trim();
    if o.code != 0 || prefix.is_empty() {
        return Err(super::failure(&c, &o));
    }
    Ok(if cfg!(windows) {
        PathBuf::from(prefix)
    } else {
        Path::new(prefix).join("bin")
    })
}

/// After `npm install -g`: put the global bin dir first on the `PATH` of every child keel runs,
/// then check that `tool --version` there is `version`. A different copy earlier on `PATH` can
/// no longer win; if the installed one is still not at `version`, say how to fix it.
fn activate(r: &dyn Runner, tool: &str, version: &str) -> Result<(), String> {
    let bin = global_bin_dir(r)?;
    crate::exec::prepend_path(bin.clone());
    // npm's global bins on Windows are `.cmd` shims; a bare name does not resolve them.
    let exe = if cfg!(windows) {
        bin.join(format!("{tool}.cmd"))
    } else {
        bin.join(tool)
    };
    let o = r.run(&Cmd::new(&exe.to_string_lossy(), &["--version"]));
    if crate::steps::preflight::at_pin(&o, version) {
        return Ok(());
    }
    let got = if o.code == 0 {
        format!("reports `{}`", o.stdout.trim())
    } else {
        "did not run".to_string()
    };
    Err(format!(
        "installed {tool} {version} with npm but {} {got}; fix: check `npm prefix -g` and that \
         `{}` is writable, then run `npm install -g @keelstackhq/{tool}@{version}` by hand",
        exe.display(),
        bin.display()
    ))
}

/// Dry-run: fetch `tool` at its pin into `cache` (same verification as `install_pinned`, but
/// `npm install --prefix`, never global) and return the path of its binary.
pub fn fetch_pinned(
    r: &dyn Runner,
    tool: &str,
    pin: &ToolPin,
    cache: &Path,
) -> Result<PathBuf, String> {
    let tmp = TmpDir::new(tool).map_err(|e| format!("cannot make a temp dir: {e}"))?;
    let (launcher, platform) = pack_pinned(r, tool, pin, &tmp.0)?;
    let (l, p) = (launcher.to_string_lossy(), platform.to_string_lossy());
    let prefix = cache.to_string_lossy();
    let c = Cmd::new(
        "npm",
        &[
            "install",
            "--prefix",
            &prefix,
            "--ignore-scripts",
            "--omit=optional",
            "--no-audit",
            "--no-fund",
            &l,
            &p,
        ],
    )
    .dir(&tmp.0);
    let o = r.run(&c);
    if o.code != 0 {
        return Err(super::failure(&c, &o));
    }
    let bin = cache.join("node_modules/.bin").join(tool);
    if !bin.exists() {
        return Err(format!(
            "npm installed {tool} into {} but {} is missing",
            cache.display(),
            bin.display()
        ));
    }
    Ok(bin)
}

/// The pin of `tool` at `version` for a release that is not in keel's embedded table: the
/// `dist.integrity` (sha512) the registry serves for the launcher and this platform's package
/// (`npm view <spec> dist.integrity`, run in a temp dir like `npm pack`, so both read the same
/// registry config and not the repo's `.npmrc`). `install_pinned`
/// then checks the packed tarballs against those values. This is NOT an independent check: the
/// registry vouches for itself, so it catches a corrupted or swapped download, not a registry that
/// serves the wrong bytes with a matching integrity. keel's embedded sha512 is the independent one.
pub fn registry_pin(r: &dyn Runner, tool: &str, version: &str) -> Result<ToolPin, String> {
    let key = platform_key();
    let tmp = TmpDir::new(tool).map_err(|e| format!("cannot make a temp dir: {e}"))?;
    let dir = tmp.path();
    let integrity = |spec: &str| -> Result<String, String> {
        let c = Cmd::new("npm", &["view", spec, "dist.integrity"]).dir(dir);
        let o = r.run(&c);
        if o.code != 0 {
            return Err(super::failure(&c, &o));
        }
        let line = o.stdout.trim().trim_matches('"');
        line.strip_prefix("sha512-")
            .filter(|b| !b.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("`{}` printed no sha512 integrity for {spec}", c.line()))
    };
    let launcher = integrity(&format!("@keelstackhq/{tool}@{version}"))?;
    let platform = integrity(&format!(
        "@keelstackhq/{tool}-{}@{version}",
        npm_platform(&key)
    ))?;
    Ok(ToolPin {
        version: version.to_string(),
        sha512: Some(crate::pins::Sha512Set {
            launcher,
            platform: std::iter::once((key, platform)).collect(),
        }),
    })
}

#[cfg(all(test, unix))]
mod shadow_tests {
    use super::*;
    use crate::exec::{FakeRunner, Out, SystemRunner};
    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &Path, name: &str, version: &str) {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\necho 'keeltest {version}'\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn installed_copy_wins_over_an_older_one_earlier_on_path() {
        let _g = crate::exec::EXTRA_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::exec::reset_extra_path();
        let root = tempfile::tempdir().unwrap();
        let (old, prefix) = (root.path().join("old"), root.path().join("global"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(prefix.join("bin")).unwrap();
        script(&old, "keeltest", "0.25.0");
        script(&prefix.join("bin"), "keeltest", "0.26.0");
        struct Mixed(FakeRunner);
        impl Runner for Mixed {
            fn run(&self, c: &Cmd) -> Out {
                if c.program == "npm" {
                    self.0.run(c)
                } else {
                    SystemRunner.run(c)
                }
            }
        }
        let npm = Mixed(FakeRunner::new().on(
            &["npm", "prefix", "-g"],
            Out::ok(&format!("{}\n", prefix.display())),
        ));
        // The older copy comes first on PATH...
        let path = format!("{}:/usr/bin:/bin", old.display());
        let ask = || {
            let mut c = Cmd::new("keeltest", &["--version"]);
            c.env.push(("PATH".into(), path.clone()));
            SystemRunner.run(&c).stdout
        };
        assert!(ask().contains("0.25.0"));
        // ...until keel activates the installed one, which also verifies its version.
        activate(&npm, "keeltest", "0.26.0").unwrap();
        assert!(ask().contains("0.26.0"), "{}", ask());
        let e = activate(&npm, "keeltest", "0.27.0").unwrap_err();
        assert!(e.contains("fix:") && e.contains("0.26.0"), "{e}");
        // Leave nothing behind for the other tests of this process.
        crate::exec::reset_extra_path();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_names() {
        assert_eq!(npm_platform("linux_x64"), "linux-x64");
        assert_eq!(npm_platform("darwin_arm64"), "darwin-arm64");
        assert_eq!(npm_platform("win32_x64"), "win32-x64");
    }

    #[cfg(unix)]
    #[test]
    fn the_temp_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let t = TmpDir::new("mode").unwrap();
        let mode = std::fs::metadata(t.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

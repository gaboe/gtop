//! Build gtop.app for macOS from the NSH app (`gtop-nsh`), sign it ad hoc, and
//! print its path. The bundle keeps the name, the bundle id and the executable
//! name `gtop`, so it replaces an installed GPUI build.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;
use xshell::{Shell, cmd};

use crate::proc;

/// The Cargo package and binary of the app inside the bundle.
const APP_BIN: &str = "gtop-nsh";

/// Return the first executable path of the app binary in cargo's JSON stream.
pub fn app_executable(cargo_json: &str) -> Result<String> {
    for line in cargo_json.lines() {
        let message: Value =
            serde_json::from_str(line).context("cargo printed a line that is not JSON")?;
        let target = message.get("target");
        let kinds = target
            .and_then(|target| target.get("kind"))
            .and_then(Value::as_array);
        let is_app_bin = target
            .and_then(|target| target.get("name"))
            .and_then(Value::as_str)
            == Some(APP_BIN)
            && kinds.is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));
        let executable = message
            .get("executable")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty());
        if message.get("reason").and_then(Value::as_str) == Some("compiler-artifact")
            && is_app_bin
            && let Some(executable) = executable
        {
            return Ok(executable.to_owned());
        }
    }
    bail!("Cargo did not report the {APP_BIN} executable")
}

/// The commit of the NSH git dependency that Cargo.lock pins.
pub fn nsh_revision(lock: &str) -> Option<&str> {
    lock.lines().find_map(|line| {
        let source = ["longbridge", "gaboe"].iter().find_map(|owner| {
            line.strip_prefix(&format!("source = \"git+https://github.com/{owner}/nsh"))
        })?;
        source.split_once('#')?.1.strip_suffix('"')
    })
}

/// The license of the NSH checkout that Cargo built from: Cargo names the
/// checkout folder by the first seven characters of the commit.
fn nsh_license(lock: &str, checkouts: &Path) -> Option<PathBuf> {
    let short = nsh_revision(lock)?.get(..7)?;
    fs::read_dir(checkouts)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join(short).join("LICENSE-APACHE"))
        .find(|license| license.is_file())
}

/// A non-empty environment variable, as the shell reads ${VAR:-default}.
fn env_or(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn short_commit(root: &Path) -> String {
    Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--short", "HEAD"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_owned()
        })
        .unwrap_or_else(|| "unknown".to_owned())
}

pub fn run(root: &Path) -> Result<ExitCode> {
    let commit = env_or("GTOP_GIT_COMMIT").unwrap_or_else(|| short_commit(root));
    let cargo_json = proc::checked_stdout(
        Command::new("cargo")
            .current_dir(root)
            .env("GTOP_GIT_COMMIT", &commit)
            .args([
                "build",
                "--release",
                "-p",
                APP_BIN,
                "--message-format=json-render-diagnostics",
            ]),
    )?;
    let executable = app_executable(&cargo_json)?;

    let target = env_or("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let bundle = target.join("gtop-native/gtop.app");
    if bundle.exists() {
        fs::remove_dir_all(&bundle).with_context(|| format!("removing {}", bundle.display()))?;
    }
    let macos = bundle.join("Contents/MacOS");
    let licenses = bundle.join("Contents/Resources/licenses");
    fs::create_dir_all(&macos)?;
    fs::create_dir_all(&licenses)?;
    fs::copy(&executable, macos.join("gtop.new")).context("copying the app executable")?;
    fs::rename(macos.join("gtop.new"), macos.join("gtop"))?;
    fs::copy(
        root.join("crates/gtop/Info.plist"),
        bundle.join("Contents/Info.plist"),
    )?;
    fs::copy(
        root.join("crates/gtop/assets/icon.icns"),
        bundle.join("Contents/Resources/icon.icns"),
    )?;
    fs::copy(root.join("LICENSE"), licenses.join("gtop-LICENSE"))?;

    let cargo_home = env_or("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            env::var("HOME")
                .ok()
                .map(|home| PathBuf::from(home).join(".cargo"))
        })
        .context("neither CARGO_HOME nor HOME is set")?;
    let lock = fs::read_to_string(root.join("Cargo.lock")).context("reading Cargo.lock")?;
    let Some(nsh_license) = nsh_license(&lock, &cargo_home.join("git/checkouts")) else {
        eprintln!("Could not find the license of the pinned NSH checkout in the Cargo git folder.");
        return Ok(ExitCode::from(1));
    };
    fs::copy(&nsh_license, licenses.join("NSH-LICENSE-APACHE"))?;

    for entry in fs::read_dir(root.join("crates/gtop/assets/fonts"))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with('.') && name.ends_with("-OFL.txt") {
            fs::copy(entry.path(), licenses.join(name.as_ref()))?;
        }
    }

    let shell = Shell::new()?;
    cmd!(shell, "codesign --force --deep --sign - {bundle}")
        .quiet()
        .run()
        .context("codesign --sign failed")?;
    cmd!(shell, "codesign --verify --deep --strict {bundle}")
        .quiet()
        .run()
        .context("codesign --verify failed")?;
    println!("{}", bundle.display());
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::{app_executable, nsh_license, nsh_revision};

    #[test]
    fn picks_the_app_binary_artifact() {
        let stream = concat!(
            r#"{"reason":"compiler-artifact","target":{"name":"gtop-core","kind":["lib"]},"executable":null}"#,
            "\n",
            r#"{"reason":"compiler-artifact","target":{"name":"gtop","kind":["bin"]},"executable":"/x/target/release/gtop"}"#,
            "\n",
            r#"{"reason":"compiler-artifact","target":{"name":"gtop-nsh","kind":["bin"]},"executable":"/x/target/release/gtop-nsh"}"#,
            "\n",
        );
        assert_eq!(
            app_executable(stream).unwrap(),
            "/x/target/release/gtop-nsh"
        );
    }

    #[test]
    fn fails_without_an_app_binary() {
        let stream = r#"{"reason":"build-finished","success":true}"#;
        assert!(app_executable(stream).is_err());
    }

    const LOCK: &str = concat!(
        "[[package]]\nname = \"serde\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n",
        "[[package]]\nname = \"nsh-core\"\n",
        "source = \"git+https://github.com/longbridge/nsh?branch=main#cff512590d01304a0baeae7940e8561369bb8885\"\n",
    );

    #[test]
    fn reads_the_pinned_nsh_commit() {
        assert_eq!(
            nsh_revision(LOCK),
            Some("cff512590d01304a0baeae7940e8561369bb8885")
        );
        let fork = LOCK.replace("longbridge/nsh?branch=main", "gaboe/nsh?rev=cff5125");
        assert_eq!(nsh_revision(&fork), nsh_revision(LOCK));
        assert_eq!(nsh_revision("name = \"serde\"\n"), None);
    }

    #[test]
    fn finds_the_license_in_the_checkout_of_the_pinned_commit() {
        let checkouts = tempfile::tempdir().unwrap();
        let other = checkouts.path().join("nsh-aaaa/0123456");
        let pinned = checkouts.path().join("nsh-bbbb/cff5125");
        for dir in [&other, &pinned] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("LICENSE-APACHE"), dir.to_string_lossy().as_bytes()).unwrap();
        }
        assert_eq!(
            nsh_license(LOCK, checkouts.path()),
            Some(pinned.join("LICENSE-APACHE"))
        );
        assert_eq!(nsh_license("", checkouts.path()), None);
    }
}

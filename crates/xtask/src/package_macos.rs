//! Build gtop.app for macOS, sign it ad hoc, and print its path.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;
use walkdir::WalkDir;
use xshell::{Shell, cmd};

use crate::proc;

/// Return the first executable path of the gtop binary in cargo's JSON stream.
pub fn gtop_executable(cargo_json: &str) -> Result<String> {
    for line in cargo_json.lines() {
        let message: Value =
            serde_json::from_str(line).context("cargo printed a line that is not JSON")?;
        let target = message.get("target");
        let kinds = target
            .and_then(|target| target.get("kind"))
            .and_then(Value::as_array);
        let is_gtop_bin = target
            .and_then(|target| target.get("name"))
            .and_then(Value::as_str)
            == Some("gtop")
            && kinds.is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));
        let executable = message
            .get("executable")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty());
        if message.get("reason").and_then(Value::as_str) == Some("compiler-artifact")
            && is_gtop_bin
            && let Some(executable) = executable
        {
            return Ok(executable.to_owned());
        }
    }
    bail!("Cargo did not report the gtop executable")
}

/// The first directory with this exact name under the registry source tree.
fn find_registry_dir(source_root: &Path, name: &str) -> Option<PathBuf> {
    WalkDir::new(source_root)
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_type().is_dir() && entry.file_name() == name)
        .map(|entry| entry.into_path())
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
                "gtop",
                "--message-format=json-render-diagnostics",
            ]),
    )?;
    let executable = gtop_executable(&cargo_json)?;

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
    fs::copy(&executable, macos.join("gtop.new")).context("copying the gtop executable")?;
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
    let registry_src = cargo_home.join("registry/src");
    let gpui = find_registry_dir(&registry_src, "gpui-pre-0.3.16");
    let assets = find_registry_dir(&registry_src, "gpui-kit-assets-0.13.0");
    let (Some(gpui), Some(assets)) = (gpui, assets) else {
        eprintln!("Could not find the pinned GPUI license files in the Cargo registry.");
        return Ok(ExitCode::from(1));
    };
    fs::copy(
        gpui.join("LICENSE-APACHE"),
        licenses.join("GPUI-LICENSE-APACHE"),
    )?;
    fs::copy(
        assets.join("LICENSE-LUCIDE"),
        licenses.join("Lucide-Feather-NOTICE"),
    )?;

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
    use super::gtop_executable;

    #[test]
    fn picks_the_gtop_binary_artifact() {
        let stream = concat!(
            r#"{"reason":"compiler-artifact","target":{"name":"gtop-core","kind":["lib"]},"executable":null}"#,
            "\n",
            r#"{"reason":"compiler-artifact","target":{"name":"gtop","kind":["bin"]},"executable":"/x/target/release/gtop"}"#,
            "\n",
        );
        assert_eq!(gtop_executable(stream).unwrap(), "/x/target/release/gtop");
    }

    #[test]
    fn fails_without_a_gtop_binary() {
        let stream = r#"{"reason":"build-finished","success":true}"#;
        assert!(gtop_executable(stream).is_err());
    }
}

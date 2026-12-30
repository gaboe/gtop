//! What the packages of both systems share: the release build, the TSX app and the
//! licenses.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;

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

/// The Git repository and the commit of the NSH dependency that Cargo.lock pins.
pub fn nsh_source(lock: &str) -> Option<(&str, &str)> {
    lock.lines().find_map(|line| {
        let source = line.strip_prefix("source = \"git+")?.strip_suffix('"')?;
        let (source, commit) = source.split_once('#')?;
        let repository = source.split_once('?').map_or(source, |(url, _)| url);
        ["longbridge", "gaboe"]
            .iter()
            .any(|owner| repository == format!("https://github.com/{owner}/nsh"))
            .then_some((repository, commit))
    })
}

/// The commit of the NSH git dependency that Cargo.lock pins.
pub fn nsh_revision(lock: &str) -> Option<&str> {
    nsh_source(lock).map(|(_, commit)| commit)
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

/// Builds the release app and returns its executable.
pub fn build_app(root: &Path) -> Result<PathBuf> {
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
    app_executable(&cargo_json).map(PathBuf::from)
}

/// The folder of what the tasks build.
fn output_dir(root: &Path) -> PathBuf {
    env_or("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
        .join("gtop-native")
}

/// Where the NSH command line tool comes from: the git commit that Cargo.lock pins, or
/// a checkout of NSH on this Mac.
pub enum CliSource<'a> {
    Pinned {
        repository: &'a str,
        commit: &'a str,
    },
    Checkout(&'a Path),
}

/// The `cargo install` arguments that put the NSH command line tool from `source` into
/// `tools`.
pub fn cli_install_args(source: &CliSource, tools: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["install", "--locked"].map(OsString::from).to_vec();
    match source {
        CliSource::Pinned { repository, commit } => {
            args.push("--git".into());
            args.push((*repository).into());
            args.push("--rev".into());
            args.push((*commit).into());
            args.push("nsh-cli".into());
        }
        CliSource::Checkout(checkout) => {
            args.push("--path".into());
            args.push(checkout.join("crates/nsh-cli").into_os_string());
        }
    }
    args.push("--root".into());
    args.push(tools.as_os_str().to_owned());
    args
}

/// Installs the NSH command line tool from `source` into `tools` and returns its `bin/nsh`.
pub fn install_cli(root: &Path, source: &CliSource, tools: &Path) -> Result<PathBuf> {
    proc::checked_stdout(
        Command::new("cargo")
            .current_dir(root)
            .args(cli_install_args(source, tools)),
    )
    .context("installing the NSH CLI failed")?;
    Ok(tools.join("bin/nsh"))
}

/// The `nsh build` arguments that write the TSX app of this repository into `out`.
pub fn bundle_args(out: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["build", "crates/gtop-nsh", "--release", "--out"]
        .map(OsString::from)
        .to_vec();
    args.push(out.as_os_str().to_owned());
    args
}

/// Builds the TSX app into `out` with the NSH command line tool `cli`.
pub fn build_bundle_with(root: &Path, cli: &Path, out: &Path) -> Result<()> {
    proc::checked_stdout(Command::new(cli).current_dir(root).args(bundle_args(out)))
        .context("nsh build failed")?;
    Ok(())
}

/// Builds the TSX app with the NSH CLI of the pinned commit and returns the folder of
/// its `bundle.js`.
pub fn build_bundle(root: &Path) -> Result<PathBuf> {
    let lock = fs::read_to_string(root.join("Cargo.lock")).context("reading Cargo.lock")?;
    let (repository, commit) = nsh_source(&lock).context("Cargo.lock pins no NSH")?;
    let cli = install_cli(
        root,
        &CliSource::Pinned { repository, commit },
        &output_dir(root).join("nsh-cli"),
    )?;
    let out = fresh_dir(root, "nsh")?;
    build_bundle_with(root, &cli, &out)?;
    Ok(out)
}

/// Copies the files of `built` that the app reads at its start.
pub fn copy_bundle(built: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for name in ["bundle.js", "app.json", "capabilities.json"] {
        let from = built.join(name);
        fs::copy(&from, to.join(name)).with_context(|| format!("copying {}", from.display()))?;
    }
    Ok(())
}

/// An empty folder in the build output.
pub fn fresh_dir(root: &Path, name: &str) -> Result<PathBuf> {
    let dir = output_dir(root).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Copies the licenses of gtop, NSH and the fonts.
pub fn copy_licenses(root: &Path, licenses: &Path) -> Result<()> {
    fs::create_dir_all(licenses)?;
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
    let nsh_license = nsh_license(&lock, &cargo_home.join("git/checkouts")).context(
        "Could not find the license of the pinned NSH checkout in the Cargo git folder.",
    )?;
    fs::copy(&nsh_license, licenses.join("NSH-LICENSE-APACHE"))?;

    for entry in fs::read_dir(root.join("assets/fonts"))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with('.') && name.ends_with("-OFL.txt") {
            fs::copy(entry.path(), licenses.join(name.as_ref()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::{
        CliSource, app_executable, bundle_args, cli_install_args, nsh_license, nsh_revision,
        nsh_source,
    };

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
    fn installs_the_cli_from_the_repository_of_the_pinned_commit() {
        assert_eq!(
            nsh_source(LOCK).map(|(repository, _)| repository),
            Some("https://github.com/longbridge/nsh")
        );
        assert_eq!(
            nsh_source(&LOCK.replace("longbridge/nsh", "someone/nsh")),
            None
        );
    }

    #[test]
    fn the_cli_comes_from_the_pinned_commit_or_from_a_checkout() {
        let tools = Path::new("/out/nsh-cli");
        let pinned = CliSource::Pinned {
            repository: "https://github.com/longbridge/nsh",
            commit: "cff5125",
        };
        assert_eq!(
            cli_install_args(&pinned, tools),
            [
                "install",
                "--locked",
                "--git",
                "https://github.com/longbridge/nsh",
                "--rev",
                "cff5125",
                "nsh-cli",
                "--root",
                "/out/nsh-cli",
            ]
            .map(OsString::from)
        );
        assert_eq!(
            cli_install_args(&CliSource::Checkout(Path::new("/src/nsh")), tools),
            [
                "install",
                "--locked",
                "--path",
                "/src/nsh/crates/nsh-cli",
                "--root",
                "/out/nsh-cli",
            ]
            .map(OsString::from)
        );
    }

    #[test]
    fn the_bundle_is_built_from_this_repository_into_the_folder_given() {
        assert_eq!(
            bundle_args(Path::new("/out/nsh")),
            ["build", "crates/gtop-nsh", "--release", "--out", "/out/nsh",].map(OsString::from)
        );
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

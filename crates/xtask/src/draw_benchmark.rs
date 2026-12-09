//! Full Monitor draw benchmark on a patched copy of the pinned GPUI source.
//! The copy lives in target/draw-benchmark and is never the registry source.

mod patches;

use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use patches::*;

const MARKER: &str = ".draw-benchmark-source";
const PINNED: &str = "gpui-pre-0.3.16";

pub struct Args {
    /// Build without --release. Use it only to check the tool.
    pub debug: bool,
    /// Retain test executable symbols for a separate profile.
    pub symbols: bool,
    /// Dispatch real headless mouse, scroll and selection events.
    pub interactions: bool,
    /// Measured draws per state, 5 to 100000.
    pub samples: u64,
    /// validate records work counts and scene digests; clean measures performance.
    pub mode: String,
}

impl Args {
    /// Adds the flags of the draw-benchmark task.
    pub fn augment(command: clap::Command) -> clap::Command {
        command
            .arg(flag("debug", "Build without --release. Use it only to check the tool"))
            .arg(flag("symbols", "Retain test executable symbols for a separate profile"))
            .arg(flag("interactions", "Dispatch real headless mouse, scroll and selection events"))
            .arg(
                clap::Arg::new("samples")
                    .long("samples")
                    .value_name("SAMPLES")
                    .help("Measured draws per state, 5 to 100000")
                    .default_value("31")
                    .value_parser(clap::value_parser!(u64).range(5..=100_000)),
            )
            .arg(
                clap::Arg::new("mode")
                    .long("mode")
                    .value_name("MODE")
                    .help("validate records work counts and scene digests; clean measures performance")
                    .default_value("validate")
                    .value_parser(clap::builder::PossibleValuesParser::new(["validate", "clean"])),
            )
    }

    /// Reads the parsed flags back into the struct.
    pub fn from_matches(matches: &clap::ArgMatches) -> Self {
        Self {
            debug: matches.get_flag("debug"),
            symbols: matches.get_flag("symbols"),
            interactions: matches.get_flag("interactions"),
            samples: crate::arg_value(matches, "samples"),
            mode: crate::arg_value(matches, "mode"),
        }
    }
}

/// A long flag that is off unless given.
fn flag(name: &'static str, help: &'static str) -> clap::Arg {
    clap::Arg::new(name)
        .long(name)
        .action(clap::ArgAction::SetTrue)
        .help(help)
}

/// SHA-256 over every file under a directory, by relative path, skipping the marker.
fn tree_digest(directory: &Path) -> Result<String> {
    let mut entries: Vec<PathBuf> = WalkDir::new(directory)
        .min_depth(1)
        .into_iter()
        .map(|entry| entry.map(|entry| entry.into_path()))
        .collect::<std::result::Result<_, _>>()?;
    entries.sort();
    let mut digest = Sha256::new();
    for path in entries {
        if path.is_file() && path.file_name() != Some(OsStr::new(MARKER)) {
            let relative = path.strip_prefix(directory)?;
            digest.update(relative.to_string_lossy().as_bytes());
            digest.update(fs::read(&path)?);
        }
    }
    Ok(hex::encode(digest.finalize()))
}

/// Identity of a prepared copy: this tool's own code plus the upstream tree.
fn identity_of(source: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(include_bytes!("draw_benchmark.rs"));
    digest.update(include_bytes!("draw_benchmark/patches.rs"));
    digest.update(tree_digest(source)?.as_bytes());
    Ok(hex::encode(digest.finalize()))
}

fn replace_once(path: &Path, before: &str, after: &str) -> Result<()> {
    let text = fs::read_to_string(path)?;
    if text.matches(before).count() != 1 {
        bail!(
            "Pinned instrumentation anchor changed in {}: {before:?}",
            path.display()
        );
    }
    fs::write(path, text.replacen(before, after, 1))?;
    Ok(())
}

fn append(path: &Path, extra: &str) -> Result<()> {
    let mut text = fs::read_to_string(path)?;
    text.push_str(extra);
    fs::write(path, text)?;
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    for entry in WalkDir::new(source).follow_links(false) {
        let entry = entry?;
        let target = destination.join(entry.path().strip_prefix(source)?);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            if entry.file_type().is_symlink() {
                std::os::unix::fs::symlink(fs::read_link(entry.path())?, &target)?;
            } else {
                fs::copy(entry.path(), &target)?;
            }
        }
    }
    Ok(())
}

/// Apply every instrumentation edit to the copied source, in the pinned order.
fn patch_tree(scratch: &Path) -> Result<()> {
    let selector_cfg = r#"all(debug_assertions, feature = "test-support")"#;
    let div = scratch.join("src/elements/div.rs");
    let selectors = fs::read_to_string(&div)?;
    if selectors.matches(selector_cfg).count() != 4 {
        bail!("Pinned debug selector configuration changed");
    }
    fs::write(
        &div,
        selectors.replace(selector_cfg, r#"feature = "test-support""#),
    )?;

    let element = scratch.join("src/element.rs");
    append(&element, ELEMENT_APPEND)?;
    replace_once(&element, ELEMENT_ANCHOR, ELEMENT_REPLACEMENT)?;

    let window = scratch.join("src/window.rs");
    replace_once(&window, WINDOW_ANCHOR, WINDOW_REPLACEMENT)?;
    append(&window, WINDOW_APPEND)?;
    append(&scratch.join("src/scene.rs"), SCENE_APPEND)?;
    append(&scratch.join("src/path_winding.rs"), PATH_WINDING_APPEND)?;

    append(
        &scratch.join("src/app/test_context.rs"),
        TEST_CONTEXT_APPEND,
    )?;
    append(&scratch.join("src/app.rs"), APP_APPEND)?;

    let platform = scratch.join("src/platform.rs");
    replace_once(&platform, PLATFORM_ANCHOR_TILE, PLATFORM_REPLACEMENT_TILE)?;
    append(&platform, PLATFORM_APPEND)?;

    append(&scratch.join("src/gpui.rs"), LIB_APPEND)
}

/// Make the scratch copy match the upstream source, or keep it when its marker says so.
fn prepare(source: &Path, scratch: &Path) -> Result<String> {
    let identity = identity_of(source)?;
    let marker = scratch.join(MARKER);
    if let Ok(text) = fs::read_to_string(&marker)
        && let Ok(saved) = serde_json::from_str::<Value>(&text)
        && saved == json!({"input": identity, "output": tree_digest(scratch)?})
    {
        return Ok(identity);
    }
    if scratch.exists() {
        fs::remove_dir_all(scratch)?;
    }
    copy_tree(source, scratch)?;
    patch_tree(scratch)?;
    let output = tree_digest(scratch)?;
    fs::write(
        &marker,
        json!({"input": identity, "output": output}).to_string(),
    )?;
    Ok(identity)
}

/// The Cargo.lock bytes with the registry source of gpui-pre removed, as the benchmark build needs.
fn patched_lock(original: &[u8]) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(original).context("Cargo.lock is not UTF-8")?;
    let pattern = Regex::new(
        r#"(\[\[package\]\]\nname = "gpui-pre"\nversion = "0.3.16"\n)source = "[^"\n]+"\nchecksum = "[^"\n]+"\n"#,
    )?;
    if pattern.find_iter(text).count() != 1 {
        bail!("expected one registry gpui-pre lock entry; run stock cargo first");
    }
    Ok(pattern.replace_all(text, "$1").into_owned().into_bytes())
}

/// Run a body that may rewrite Cargo.lock. Only the original bytes or the patched form may remain.
fn guard_lock<T>(root: &Path, body: impl FnOnce() -> Result<T>) -> Result<T> {
    let lock = root.join("Cargo.lock");
    let original = fs::read(&lock)?;
    let expected = patched_lock(&original)?;
    let outcome = body();
    let current = fs::read(&lock)?;
    if current != original && current != expected {
        bail!(
            "Cargo.lock changed unexpectedly; preserved current bytes; exclusive Cargo use required"
        );
    }
    if current != original {
        fs::write(&lock, &original)?;
    }
    outcome
}

/// Validate one GTOP_DRAW_* value: ASCII digits only, in 1..=maximum.
fn check_dimension(name: &str, value: Option<&OsStr>, maximum: u64) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    let text = value.to_str().unwrap_or_default();
    let valid = !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && text
            .parse::<u64>()
            .is_ok_and(|number| (1..=maximum).contains(&number));
    if valid {
        Ok(())
    } else {
        Err(format!("GTOP_DRAW_{name} must be in 1..={maximum}"))
    }
}

/// The cached upstream source: exactly one directory named gpui-pre-0.3.16 under the registry.
fn pinned_source(cargo_home: &Path) -> Result<PathBuf> {
    let registry = cargo_home.join("registry/src");
    let mut matches = Vec::new();
    if let Ok(entries) = fs::read_dir(&registry) {
        for entry in entries.flatten() {
            let candidate = entry.path().join(PINNED);
            if candidate.exists() {
                matches.push(candidate);
            }
        }
    }
    if matches.len() != 1 {
        bail!(
            "Expected one cached pinned {PINNED}; run cargo fetch --locked first; got {matches:?}"
        );
    }
    Ok(matches.remove(0))
}

/// The one test executable that cargo reported in its JSON stream.
fn test_executable(cargo_json: &str) -> Result<String> {
    let mut executables = Vec::new();
    for line in cargo_json.lines() {
        let item: Value = serde_json::from_str(line)?;
        let executable = item
            .get("executable")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty());
        let is_test = item
            .get("profile")
            .and_then(|profile| profile.get("test"))
            .is_some_and(|test| test.as_bool() == Some(true));
        if let (Some(executable), true) = (executable, is_test) {
            executables.push(executable.to_owned());
        }
    }
    if executables.len() != 1 {
        bail!("expected one test executable, got {executables:?}");
    }
    Ok(executables.remove(0))
}

pub fn run(root: &Path, args: &Args) -> Result<ExitCode> {
    for (name, maximum) in [
        ("PROCESSES", 100_000_u64),
        ("CORES", 256),
        ("WIDTH", 16_384),
        ("HEIGHT", 16_384),
    ] {
        let key = format!("GTOP_DRAW_{name}");
        if let Err(message) = check_dimension(name, env::var_os(&key).as_deref(), maximum) {
            eprintln!("error: {message}");
            return Ok(ExitCode::from(2));
        }
    }
    let directory = root.join("target/draw-benchmark");
    fs::create_dir_all(&directory)?;
    let ownership = File::create(directory.join("invocation.lock"))?;
    // SAFETY: flock takes a valid descriptor that stays open for this whole function.
    if unsafe { libc::flock(ownership.as_raw_fd(), libc::LOCK_EX) } != 0 {
        bail!("locking {}", directory.join("invocation.lock").display());
    }
    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))
        .context("neither CARGO_HOME nor HOME is set")?;
    let source = match pinned_source(&cargo_home) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("error: {error:#}");
            return Ok(ExitCode::from(2));
        }
    };
    let scratch = directory.join(PINNED);
    let identity = prepare(&source, &scratch)?;
    println!(
        "GPUI source={} instrumentation_sha256={identity} mode={}",
        source.display(),
        args.mode
    );

    let mut flags = env::var("RUSTFLAGS").unwrap_or_default() + " --cfg gtop_draw_benchmark";
    if args.symbols {
        flags.push_str(" -C debuginfo=1 -C strip=none");
    }
    let mut build = Command::new("cargo");
    build
        .current_dir(root)
        .arg("--config")
        .arg(format!(
            "patch.crates-io.gpui-pre.path=\"{}\"",
            scratch.display()
        ))
        .args([
            "test",
            "-p",
            "gtop",
            "--bin",
            "gtop",
            "--no-run",
            "--message-format=json",
        ])
        .env("RUSTFLAGS", &flags)
        .env("GTOP_DRAW_N", args.samples.to_string())
        .env("GTOP_DRAW_MODE", &args.mode);
    if !args.debug {
        build.arg("--release");
    }
    let cargo_json = guard_lock(root, || {
        let output = build
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .output()?;
        if !output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let message: Value = serde_json::from_str(line)?;
                if message.get("reason").and_then(Value::as_str) == Some("compiler-message") {
                    let inner = &message["message"];
                    println!(
                        "{}",
                        inner
                            .get("rendered")
                            .and_then(Value::as_str)
                            .map_or(line.to_owned(), str::to_owned)
                    );
                }
            }
            bail!("cargo test --no-run failed: {}", output.status);
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    })?;
    let executable = test_executable(&cargo_json)?;
    let test = if args.interactions {
        "monitor_interaction_benchmark"
    } else {
        "full_monitor_draw_benchmark"
    };
    let status = Command::new(&executable)
        .args([test, "--ignored", "--nocapture", "--test-threads=1"])
        .current_dir(root)
        .env("RUSTFLAGS", &flags)
        .env("GTOP_DRAW_N", args.samples.to_string())
        .env("GTOP_DRAW_MODE", &args.mode)
        .status()
        .context("starting the benchmark test")?;
    Ok(ExitCode::from(
        status.code().unwrap_or(1).clamp(0, 255) as u8
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock_with(source_line: &str) -> Vec<u8> {
        format!("[[package]]\nname = \"gpui-pre\"\nversion = \"0.3.16\"\n{source_line}\ndependencies = []\n").into_bytes()
    }

    #[test]
    fn patched_lock_drops_the_registry_source_and_checksum() {
        let original = lock_with("source = \"registry+example\"\nchecksum = \"abc\"");
        let patched = patched_lock(&original).unwrap();
        assert_eq!(
            patched,
            b"[[package]]\nname = \"gpui-pre\"\nversion = \"0.3.16\"\ndependencies = []\n"
        );
    }

    #[test]
    fn patched_lock_needs_exactly_one_entry() {
        assert!(patched_lock(b"[[package]]\nname = \"other\"\n").is_err());
    }

    #[test]
    fn dimensions_accept_only_digits_in_range() {
        let ok = OsStr::new("1200");
        assert!(check_dimension("WIDTH", Some(ok), 16_384).is_ok());
        for bad in ["0", "abc", "4294967297", ""] {
            let error = check_dimension("CORES", Some(OsStr::new(bad)), 256).unwrap_err();
            assert!(error.contains("GTOP_DRAW_CORES"), "{error}");
        }
        assert!(check_dimension("CORES", None, 256).is_ok());
    }

    #[test]
    fn digest_skips_the_marker_and_follows_content() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("a.rs"), "one").unwrap();
        let before = tree_digest(directory.path()).unwrap();
        fs::write(directory.path().join(MARKER), "anything").unwrap();
        assert_eq!(tree_digest(directory.path()).unwrap(), before);
        fs::write(directory.path().join("a.rs"), "two").unwrap();
        assert_ne!(tree_digest(directory.path()).unwrap(), before);
    }

    #[test]
    fn replace_once_rejects_a_missing_or_repeated_anchor() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("f.rs");
        fs::write(&file, "x x").unwrap();
        assert!(replace_once(&file, "x", "y").is_err());
        assert!(replace_once(&file, "z", "y").is_err());
        fs::write(&file, "x z").unwrap();
        replace_once(&file, "x", "y").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "y z");
    }

    #[test]
    fn test_executable_needs_one_test_binary() {
        let one = r#"{"executable":"/t/gtop-1","profile":{"test":true}}
{"executable":"/t/bin","profile":{"test":false}}"#;
        assert_eq!(test_executable(one).unwrap(), "/t/gtop-1");
        assert!(test_executable(r#"{"reason":"build-finished"}"#).is_err());
    }

    #[test]
    fn scene_line_names_its_curve_count() {
        let bench = include_str!("../../gtop/src/draw_benchmark.rs");
        assert!(
            bench.contains("paths={} curves={} primitives"),
            "scene line"
        );
        assert!(
            !bench.contains("vertices={}"),
            "scene line still says vertices"
        );
        assert!(include_str!("../README.md").contains("`curves` field"));
    }

    /// Needs the pinned upstream source in the Cargo registry; run with --ignored.
    #[test]
    #[ignore = "needs the cached gpui-pre-0.3.16 source"]
    fn prepared_cache_is_reused_and_repaired() {
        let source = pinned_source(
            &env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".cargo"))
                .unwrap(),
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let scratch = directory.path().join("copy");
        let identity = prepare(&source, &scratch).unwrap();
        let stamp = fs::metadata(scratch.join("src/window.rs"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(prepare(&source, &scratch).unwrap(), identity);
        assert_eq!(
            fs::metadata(scratch.join("src/window.rs"))
                .unwrap()
                .modified()
                .unwrap(),
            stamp
        );
        fs::write(scratch.join("src/app.rs"), "corrupt").unwrap();
        assert_eq!(prepare(&source, &scratch).unwrap(), identity);
        assert_ne!(
            fs::read_to_string(scratch.join("src/app.rs")).unwrap(),
            "corrupt"
        );
    }
}

//! The build script records the git commit of the package it builds, through every kind of .git entry.
//! It runs real git and an offline cargo build.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Environment changes for one command: Some sets a value, None removes it.
#[derive(Clone, Default)]
struct Env(Vec<(String, Option<String>)>);

impl Env {
    fn set(&mut self, key: &str, value: &str) {
        self.0.push((key.to_owned(), Some(value.to_owned())));
    }

    fn remove(&mut self, key: &str) {
        self.0.push((key.to_owned(), None));
    }

    fn apply(&self, command: &mut Command) {
        for (key, value) in &self.0 {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
    }
}

fn run(directory: &Path, env: &Env, program: &str, args: &[&str]) -> String {
    let mut command = Command::new(program);
    command.args(args).current_dir(directory);
    env.apply(&mut command);
    let output = command.output().expect("starting a command");
    assert!(
        output.status.success(),
        "{program} {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn cargo_run(repo: &Path, env: &Env) -> String {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    run(repo, env, &cargo, &["run", "--offline", "--quiet"])
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

#[test]
fn incremental_build_tracks_external_git_metadata() {
    let root = repo_root();
    let target = root.join("target/metadata-tests");
    fs::create_dir_all(&target).unwrap();
    let scratch_dir = tempfile::Builder::new().tempdir_in(&target).unwrap();
    let scratch = scratch_dir.path();
    let repo = scratch.join("package");
    fs::create_dir(&repo).unwrap();

    let mut env = Env::default();
    env.set("CARGO_TARGET_DIR", scratch.join("target").to_str().unwrap());
    env.set("GIT_CEILING_DIRECTORIES", scratch.to_str().unwrap());
    env.remove("GTOP_GIT_COMMIT");
    env.set("GIT_AUTHOR_NAME", "Test");
    env.set("GIT_AUTHOR_EMAIL", "test@example.com");
    env.set("GIT_COMMITTER_NAME", "Test");
    env.set("GIT_COMMITTER_EMAIL", "test@example.com");
    let git = |args: &[&str]| run(&repo, &env, "git", args);
    let git_dir_path = scratch.join("git");

    git(&[
        "init",
        "--quiet",
        "--separate-git-dir",
        git_dir_path.to_str().unwrap(),
    ]);
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname=\"metadata-probe\"\nversion=\"0.1.0\"\nedition=\"2021\"\n[workspace]\n",
    )
    .unwrap();
    fs::create_dir(repo.join("src")).unwrap();
    fs::write(
        repo.join("src/main.rs"),
        "fn main() { println!(\"{}\", env!(\"GTOP_GIT_COMMIT\")); }\n",
    )
    .unwrap();
    fs::copy(root.join("crates/gtop/build.rs"), repo.join("build.rs")).unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "initial"]);
    assert_eq!(
        cargo_run(&repo, &env),
        git(&["rev-parse", "--short", "HEAD"])
    );

    git(&["commit", "--quiet", "--allow-empty", "-m", "next"]);
    assert_eq!(
        cargo_run(&repo, &env),
        git(&["rev-parse", "--short", "HEAD"])
    );

    git(&["pack-refs", "--all", "--prune"]);
    assert_eq!(
        cargo_run(&repo, &env),
        git(&["rev-parse", "--short", "HEAD"])
    );

    git(&["checkout", "--quiet", "--detach", "HEAD~1"]);
    assert_eq!(
        cargo_run(&repo, &env),
        git(&["rev-parse", "--short", "HEAD"])
    );

    // A second repository whose commit must win once the package's .git file points at it.
    let other = scratch.join("other-git");
    let other_str = other.to_str().unwrap();
    run(
        &repo,
        &env,
        "git",
        &["init", "--quiet", "--bare", other_str],
    );
    // Cargo refuses a package whose repository says it is bare.
    run(
        &repo,
        &env,
        "git",
        &["--git-dir", other_str, "config", "core.bare", "false"],
    );
    let tree = {
        let mut command = Command::new("git");
        command
            .args(["--git-dir", other_str, "mktree"])
            .stdin(Stdio::null());
        env.apply(&mut command);
        String::from_utf8_lossy(&command.output().unwrap().stdout)
            .trim()
            .to_owned()
    };
    let commit = run(
        &repo,
        &env,
        "git",
        &["--git-dir", other_str, "commit-tree", &tree, "-m", "other"],
    );
    run(
        &repo,
        &env,
        "git",
        &[
            "--git-dir",
            other_str,
            "update-ref",
            "refs/heads/main",
            &commit,
        ],
    );
    run(
        &repo,
        &env,
        "git",
        &[
            "--git-dir",
            other_str,
            "symbolic-ref",
            "HEAD",
            "refs/heads/main",
        ],
    );
    fs::write(repo.join(".git"), format!("gitdir: {other_str}\n")).unwrap();
    let short = git(&["rev-parse", "--short", "HEAD"]);
    assert_eq!(cargo_run(&repo, &env), commit[..short.len()]);

    fs::remove_file(repo.join(".git")).unwrap();
    assert_eq!(cargo_run(&repo, &env), "unknown");

    fs::write(
        repo.join(".git"),
        format!("gitdir: {}\n", git_dir_path.display()),
    )
    .unwrap();
    env.set("GTOP_GIT_COMMIT", "explicit-reproducible");
    assert_eq!(cargo_run(&repo, &env), "explicit-reproducible");
    env.remove("GTOP_GIT_COMMIT");
    fs::remove_file(repo.join(".git")).unwrap();
    assert_eq!(cargo_run(&repo, &env), "unknown");
}

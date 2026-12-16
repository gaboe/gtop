//! One run of an app and the checkout builds.

use super::*;

/// A started app. Dropping it kills it, so an error never leaves one running.
pub(super) struct Running(pub(super) Child);

impl Running {
    pub(super) fn pid(&self) -> i32 {
        self.0.id() as i32
    }

    pub(super) fn alive(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }

    pub(super) fn stop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.alive() {
            self.stop();
        }
    }
}

pub(super) fn spawn(app: App, root: &Path, home: &Path, log: &Path) -> Result<Running> {
    let binary = app.binary(root);
    ensure!(
        binary.is_file(),
        "{} is missing; build it or drop --no-build",
        binary.display()
    );
    let stderr = fs::File::create(log).with_context(|| format!("creating {}", log.display()))?;
    let child = Command::new(&binary)
        .env("HOME", home)
        .env("GTOP_PERF", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .with_context(|| format!("starting {}", binary.display()))?;
    Ok(Running(child))
}

/// A fresh HOME with the Application Support folders of the seed copied in.
pub(super) fn prepare_home(seed: Option<&Path>, home: &Path) -> Result<()> {
    let support = home.join("Library/Application Support");
    fs::create_dir_all(&support).with_context(|| format!("creating {}", support.display()))?;
    if let Some(seed) = seed {
        let status = Command::new("cp")
            .arg("-R")
            .arg(format!("{}/.", seed.display()))
            .arg(&support)
            .status()
            .context("starting cp")?;
        ensure!(status.success(), "copying the seed home failed");
    }
    Ok(())
}

/// What a run reads at a window edge.
pub(super) struct Readings {
    pub(super) usage: Usage,
    pub(super) app_cpu_s: f64,
    pub(super) window_server_cpu_s: f64,
    pub(super) log_bytes: u64,
}

impl Readings {
    pub(super) fn take(pid: i32, window_server: i32, log: &Path) -> Result<Self> {
        Ok(Self {
            usage: read_usage(pid)?,
            app_cpu_s: ps_cpu_seconds(pid)?,
            window_server_cpu_s: ps_cpu_seconds(window_server)?,
            log_bytes: fs::metadata(log)?.len(),
        })
    }
}

/// One measured run: its JSON record, with `valid` false and the reasons when a check failed.
pub(super) fn run_once(
    root: &Path,
    runs_dir: &Path,
    index: usize,
    app: App,
    args: &Args,
) -> Result<Value> {
    let run_dir = runs_dir.join(format!("{:02}-{}", index + 1, app.name()));
    let home = run_dir.join("home");
    prepare_home(args.seed_home.as_deref(), &home)?;
    let log = run_dir.join("stderr.log");
    let mut running = spawn(app, root, &home, &log)?;
    let pid = running.pid();
    thread::sleep(WARM_UP);
    ensure!(
        running.alive(),
        "{} exited during the warm-up; see {}",
        app.name(),
        log.display()
    );
    let window_server = window_server_pid()?;
    let (numer, denom) = timebase()?;
    let before = Readings::take(pid, window_server, &log)?;

    let started = Instant::now();
    let mut footprints = Vec::new();
    let mut on_screen = Vec::new();
    let mut frontmost = Vec::new();
    let mut asleep = Vec::new();
    let mut locked = Vec::new();
    for _ in 0..WINDOW_S / SAMPLE_EVERY.as_secs() {
        thread::sleep(SAMPLE_EVERY);
        footprints.push(read_usage(pid)?.footprint as f64);
        on_screen.push(window_on_screen(pid)?);
        asleep.push(display_asleep());
        locked.push(screen_locked());
        if !args.background {
            frontmost.push(frontmost_pid().unwrap_or(-1));
        }
    }
    let window = started.elapsed().as_secs_f64();
    let after = Readings::take(pid, window_server, &log)?;
    let alive = running.alive();
    running.stop();
    thread::sleep(COOL_DOWN);

    let log_text = fs::read(&log).with_context(|| format!("reading {}", log.display()))?;
    let window_log = String::from_utf8_lossy(
        log_text
            .get(before.log_bytes as usize..after.log_bytes as usize)
            .unwrap_or_default(),
    )
    .into_owned();
    let perf_ticks = window_log
        .lines()
        .filter(|line| line.starts_with("perf tick "))
        .count() as u64;
    let content = content_size(&String::from_utf8_lossy(&log_text));
    let shown = on_screen.iter().filter(|shown| **shown).count();

    let mut problems = Vec::new();
    if !alive {
        problems.push("the app exited during the window".to_owned());
    }
    if shown < on_screen.len() {
        problems.push(format!(
            "the app had no window on screen in {} of {} samples",
            on_screen.len() - shown,
            on_screen.len()
        ));
    }
    let asleep_samples = asleep.iter().filter(|asleep| **asleep).count();
    if asleep_samples > 0 {
        problems.push(format!(
            "the display slept in {asleep_samples} of {} samples",
            asleep.len()
        ));
    }
    let locked_samples = locked.iter().filter(|locked| **locked).count();
    if locked_samples > 0 {
        problems.push(format!(
            "the screen was locked in {locked_samples} of {} samples",
            locked.len()
        ));
    }
    if !tick_count_ok(perf_ticks, WINDOW_S, TICK_INTERVAL_S) {
        problems.push(format!(
            "{perf_ticks} perf ticks in the window, expected {} +- 1",
            WINDOW_S / TICK_INTERVAL_S
        ));
    }
    if content.is_none() {
        problems.push(format!("the log has no \"{CONTENT_PREFIX}WxH\" line"));
    }

    let counter = |get: fn(&Usage) -> u64| get(&after.usage).saturating_sub(get(&before.usage));
    let per_second = |delta: u64| delta as f64 / window;
    let cpu_ns = mach_units_to_ns(counter(|usage| usage.cpu_units), numer, denom)
        .context("the mach timebase overflowed")?;
    let mean_footprint = footprints.iter().sum::<f64>() / footprints.len().max(1) as f64;
    let max_footprint = footprints.iter().copied().fold(0.0, f64::max);
    let binary_bytes = fs::metadata(app.binary(root)).map_or(0, |meta| meta.len());
    Ok(json!({
        "app": app.name(),
        "index": index + 1,
        "valid": problems.is_empty(),
        "problems": problems,
        "pid": pid,
        "window_seconds": window,
        "binary_bytes": binary_bytes,
        "cpu_ms_per_s": cpu_ns as f64 / 1e6 / window,
        "ps_cpu_s": after.app_cpu_s - before.app_cpu_s,
        "footprint_mean_mb": mean_footprint / 1_048_576.0,
        "footprint_max_mb": max_footprint / 1_048_576.0,
        "wakeups_per_s": per_second(counter(|usage| usage.wakeups)),
        "instructions_per_s": per_second(counter(|usage| usage.instructions)),
        "energy_mj_per_s": per_second(counter(|usage| usage.energy_nj)) / 1e6,
        "ws_cpu_ms_per_s": (after.window_server_cpu_s - before.window_server_cpu_s) * 1000.0 / window,
        "perf_ticks": perf_ticks,
        "content_size": content,
        "on_screen_samples": shown,
        "frontmost_pids": frontmost,
        "home": home,
        "log": log,
    }))
}

/// The machine and software record that goes with the summary.
pub(super) fn machine(root: &Path) -> Value {
    let text = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .current_dir(root)
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "unknown".to_owned())
    };
    json!({
        "git_sha": text("git", &["rev-parse", "HEAD"]),
        "macos": text("sw_vers", &["-productVersion"]),
        "model": text("sysctl", &["-n", "hw.model"]),
        "load_average": text("sysctl", &["-n", "vm.loadavg"]),
        "power": text("pmset", &["-g", "batt"]).lines().next().unwrap_or_default(),
        "rustc": text("rustc", &["--version"]),
        "release_profile": "lto fat, codegen-units 1, panic abort, strip (workspace Cargo.toml)",
        "window": "content size as each run logged it, default position, 3 s sample interval",
    })
}

/// The git URL the lock file takes nsh-core from, without its query and revision.
/// The patch table of a build is keyed by it, so it follows the dependency.
pub fn nsh_source(lock: &str) -> Option<String> {
    let mut name = None;
    for line in lock.lines() {
        if let Some(value) = line.strip_prefix("name = \"") {
            name = value.strip_suffix('"');
            continue;
        }
        if name == Some("nsh-core")
            && let Some(source) = line.strip_prefix("source = \"git+")
        {
            let end = source.find(['?', '#', '"']).unwrap_or(source.len());
            return Some(source[..end].to_owned());
        }
    }
    None
}

/// The NSH crates that the lock file takes from the git source `source`, in lock order.
pub fn nsh_crates(lock: &str, source: &str) -> Vec<String> {
    let mut crates: Vec<String> = Vec::new();
    let mut name = None;
    for line in lock.lines() {
        if let Some(value) = line.strip_prefix("name = \"") {
            name = value.strip_suffix('"').map(str::to_owned);
            continue;
        }
        if !line.starts_with("source = ") || !line.contains(source) {
            continue;
        }
        let Some(found) = name.take() else { continue };
        if !crates.contains(&found) {
            crates.push(found);
        }
    }
    crates
}

/// The `--config` flags that build gtop-nsh against one NSH checkout: one patch per crate.
pub(super) fn patch_flags(source: &str, checkout: &Path, crates: &[String]) -> Vec<String> {
    crates
        .iter()
        .flat_map(|name| {
            let path = checkout.join("crates").join(name);
            [
                "--config".to_owned(),
                format!("patch.\"{source}\".{name}.path=\"{}\"", path.display()),
            ]
        })
        .collect()
}

/// Builds gtop-nsh from one NSH checkout into target/nsh-ab/<slot>/. The patch rewrites
/// Cargo.lock to path sources, so the lock file is written back as it was.
pub(super) fn build_checkout(root: &Path, checkout: &Path, slot: &str) -> Result<()> {
    let lock_path = root.join("Cargo.lock");
    let lock = fs::read_to_string(&lock_path).context("reading Cargo.lock")?;
    let source = nsh_source(&lock).context("Cargo.lock has no nsh-core from a git source")?;
    let crates = nsh_crates(&lock, &source);
    for name in &crates {
        ensure!(
            checkout
                .join("crates")
                .join(name)
                .join("Cargo.toml")
                .is_file(),
            "{} has no crate {name}",
            checkout.display()
        );
    }
    let status = Command::new("cargo")
        .current_dir(root)
        .args(["build", "--release", "-p", "gtop-nsh"])
        .args(patch_flags(&source, checkout, &crates))
        .status()
        .context("starting cargo build")?;
    fs::write(&lock_path, &lock).context("restoring Cargo.lock")?;
    ensure!(
        status.success(),
        "cargo build against {} failed",
        checkout.display()
    );
    let dir = root.join(AB_DIR).join(slot);
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    fs::copy(root.join("target/release/gtop-nsh"), dir.join("gtop-nsh"))
        .with_context(|| format!("copying gtop-nsh to {}", dir.display()))?;
    Ok(())
}

/// Builds what the run measures: gtop and gtop-nsh, or gtop-nsh from each NSH checkout.
pub(super) fn build(root: &Path, args: &Args) -> Result<()> {
    if let (Some(first), Some(second)) = (&args.nsh_a, &args.nsh_b) {
        let first = fs::canonicalize(first).context("the --nsh-a checkout")?;
        build_checkout(root, &first, "a")?;
        let second = fs::canonicalize(second).context("the --nsh-b checkout")?;
        return build_checkout(root, &second, "b");
    }
    let status = Command::new("cargo")
        .current_dir(root)
        .args(["build", "--release", "-p", "gtop", "-p", "gtop-nsh"])
        .status()
        .context("starting cargo build")?;
    ensure!(status.success(), "cargo build --release failed");
    Ok(())
}

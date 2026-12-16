//! The report of a comparison and the entry points.

use super::*;

/// The content size that a run logged, such as `1480x916`, from its perf window line.
pub fn content_size(log: &str) -> Option<String> {
    log.lines()
        .find_map(|line| line.strip_prefix(CONTENT_PREFIX))
        .and_then(|rest| rest.split_whitespace().next())
        .filter(|size| {
            size.split_once('x').is_some_and(|(width, height)| {
                width.parse::<u32>().is_ok() && height.parse::<u32>().is_ok()
            })
        })
        .map(str::to_owned)
}

/// Marks a run invalid and records why.
pub(super) fn invalidate(run: &mut Value, problem: String) {
    run["valid"] = json!(false);
    if let Some(problems) = run["problems"].as_array_mut() {
        problems.push(json!(problem));
    }
}

/// In an A/B run both checkouts must log the window at one content size, the size of the first run.
pub(super) fn check_sizes(runs: &mut [Value]) {
    let Some(reference) = runs
        .first()
        .and_then(|run| run["content_size"].as_str())
        .map(str::to_owned)
    else {
        return;
    };
    for run in runs.iter_mut() {
        if run["content_size"].as_str() != Some(reference.as_str()) {
            let logged = run["content_size"].as_str().unwrap_or("none").to_owned();
            invalidate(
                run,
                format!("the logged content size {logged} differs from {reference}"),
            );
        }
    }
}

pub(super) fn render_markdown(
    summary: &Value,
    machine: &Value,
    runs: &[Value],
    compared: &[App],
) -> String {
    let mut text = String::from("# nsh-compare summary\n\n");
    text += &format!(
        "git {}, macOS {}, {}\n\n",
        machine["git_sha"].as_str().unwrap_or("?"),
        machine["macos"].as_str().unwrap_or("?"),
        machine["model"].as_str().unwrap_or("?")
    );
    text += &format!(
        "| Metric | {} median (min to max) | {} median (min to max) |\n| --- | --- | --- |\n",
        compared[0].name(),
        compared[1].name()
    );
    for metric in METRICS.iter().copied().chain(["binary_bytes"]) {
        let cell = |app: App| {
            let stat = &summary[app.name()]["metrics"][metric];
            match (
                stat["median"].as_f64(),
                stat["min"].as_f64(),
                stat["max"].as_f64(),
            ) {
                (Some(median), Some(min), Some(max)) => {
                    format!("{median:.2} ({min:.2} to {max:.2})")
                }
                _ => "no valid run".to_owned(),
            }
        };
        text += &format!(
            "| {metric} | {} | {} |\n",
            cell(compared[0]),
            cell(compared[1])
        );
    }
    let invalid: Vec<String> = runs
        .iter()
        .filter(|run| run["valid"] != true)
        .map(|run| {
            format!(
                "- run {} ({}): {}",
                run["index"],
                run["app"].as_str().unwrap_or("?"),
                run["problems"]
            )
        })
        .collect();
    if !invalid.is_empty() {
        text += "\nInvalid runs, left out of the statistics:\n";
        text += &invalid.join("\n");
        text.push('\n');
    }
    text
}

pub(super) fn plan_text(root: &Path, output: &Path, order: &[App], args: &Args) -> String {
    let mut text = format!(
        "nsh-compare: {} runs ({} pairs, ABBA)\n",
        order.len(),
        args.pairs
    );
    text += &format!("output: {}\n", output.display());
    if let (Some(first), Some(second)) = (&args.nsh_a, &args.nsh_b) {
        text += &format!("nsh-a: {}\nnsh-b: {}\n", first.display(), second.display());
    }
    let build_text = if args.no_build {
        "skipped (--no-build)"
    } else if args.nsh_a.is_some() {
        "gtop-nsh from each checkout, patched to its crates; Cargo.lock restored after each build"
    } else {
        "cargo build --release -p gtop -p gtop-nsh"
    };
    text += &format!("build: {build_text}\n");
    text += &format!(
        "per run: warm-up {} s, window {} s (rusage at both ends, every {} s, with a window-on-screen check{}), stop, cool-down {} s\n",
        WARM_UP.as_secs(),
        WINDOW_S,
        SAMPLE_EVERY.as_secs(),
        if args.background {
            ""
        } else {
            " and the frontmost pid recorded"
        },
        COOL_DOWN.as_secs(),
    );
    text += &format!(
        "settings: GTOP_PERF=1, fresh HOME per run{}, {}\n",
        if args.seed_home.is_some() {
            " seeded from --seed-home"
        } else {
            ""
        },
        if args.background {
            "no window in front"
        } else {
            "the user keeps each window frontmost"
        },
    );
    for (index, app) in order.iter().enumerate() {
        let home = output
            .join("runs")
            .join(format!("{:02}-{}", index + 1, app.name()))
            .join("home");
        text += &format!(
            "{:>3}. {:<8} {}  home {}\n",
            index + 1,
            app.name(),
            app.binary(root).display(),
            home.display()
        );
    }
    let minutes =
        order.len() as u64 * (WARM_UP + Duration::from_secs(WINDOW_S) + COOL_DOWN).as_secs() / 60;
    text += &format!("about {minutes} min\n");
    text
}

pub(super) fn stamp() -> Result<String> {
    let out = Command::new("date")
        .arg("+%Y%m%d-%H%M%S")
        .output()
        .context("starting date")?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Starts one app, waits the warm-up and prints the profiler commands for it.
pub(super) fn profile(root: &Path, app: App, args: &Args) -> Result<ExitCode> {
    let folder = root
        .join("target/nsh-compare")
        .join(format!("profile-{}", app.name()));
    let home = folder.join("home");
    prepare_home(args.seed_home.as_deref(), &home)?;
    let mut running = spawn(app, root, &home, &folder.join("stderr.log"))?;
    let pid = running.pid();
    println!(
        "{} started (pid {pid}); warming up for {} s.",
        app.name(),
        WARM_UP.as_secs()
    );
    thread::sleep(WARM_UP);
    ensure!(running.alive(), "{} exited during the warm-up", app.name());
    let name = app.name();
    println!("Run these one at a time while the window stays frontmost:");
    println!("sample {pid} 30 1 -file /tmp/gtop-{name}.sample.txt");
    println!(
        "xcrun xctrace record --template 'Time Profiler' --attach {pid} --time-limit 30s --output /tmp/gtop-{name}.trace"
    );
    println!("footprint -p {pid} > /tmp/gtop-{name}.footprint.txt");
    println!(
        "sudo powermetrics --samplers cpu_power,gpu_power -i 1000 -n 60 > /tmp/gtop-{name}.power.txt"
    );
    println!("Press Enter here to stop {name}.");
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .context("reading the stop line")?;
    running.stop();
    Ok(ExitCode::SUCCESS)
}

/// Runs the task: the plan with --dry-run, one profile with --profile, else every run and the summary.
pub fn run(root: &Path, args: &Args) -> Result<ExitCode> {
    if let Some(app) = args.profile {
        return profile(root, app, args);
    }
    let apps = compared(args);
    let order = schedule(args.pairs, apps[0], apps[1]);
    let output = match &args.output {
        Some(path) => path.clone(),
        None => root.join("target/nsh-compare").join(stamp()?),
    };
    if args.dry_run {
        print!("{}", plan_text(root, &output, &order, args));
        return Ok(ExitCode::SUCCESS);
    }
    ensure!(
        !output.exists(),
        "{} exists; pass a new --output",
        output.display()
    );
    if !args.no_build {
        build(root, args)?;
    }
    let runs_dir = output.join("runs");
    fs::create_dir_all(&runs_dir).with_context(|| format!("creating {}", runs_dir.display()))?;
    let mut runs = Vec::new();
    for (index, app) in order.iter().enumerate() {
        println!("run {} of {}: {}", index + 1, order.len(), app.name());
        runs.push(run_once(root, &runs_dir, index, *app, args)?);
    }
    if args.nsh_a.is_some() {
        check_sizes(&mut runs);
    }
    for (index, (app, run)) in order.iter().zip(&runs).enumerate() {
        let file = runs_dir.join(format!("{:02}-{}.json", index + 1, app.name()));
        fs::write(&file, serde_json::to_string_pretty(run)?)
            .with_context(|| format!("writing {}", file.display()))?;
    }
    let summary = summarize(&runs, &apps);
    let machine = machine(root);
    let document = json!({ "machine": machine, "summary": summary, "runs": runs });
    fs::write(
        output.join("summary.json"),
        serde_json::to_string_pretty(&document)?,
    )?;
    let markdown = render_markdown(&summary, &machine, &runs, &apps);
    fs::write(output.join("summary.md"), &markdown)?;
    print!("{markdown}");
    println!("wrote {}", output.display());
    Ok(ExitCode::SUCCESS)
}

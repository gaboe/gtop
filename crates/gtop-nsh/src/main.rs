//! gtop on NSH, on the native backend of the system: AppKit or GTK 4. `--exit-after <seconds>`
//! quits the app after that time, for the measurement script and the release smoke run. That
//! run fails when its window never got a first layout. Without it, a start whose window gets
//! no first layout within the startup limit is reported and ends with code 1.

/// Set by the `--exit-after` timer on macOS when the run failed; `main` then exits with failure.
#[cfg(target_os = "macos")]
static SMOKE_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn main() -> std::process::ExitCode {
    use gtop_model::palette::Settings;
    #[cfg(target_os = "linux")]
    use nsh_platform_linux as platform;
    #[cfg(target_os = "macos")]
    use nsh_platform_macos as platform;

    let mut smoke = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--exit-after" {
            smoke = true;
            let seconds: f64 = args
                .next()
                .and_then(|s| s.parse().ok())
                .expect("--exit-after takes a number of seconds");
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
                let outcome = gtop_nsh::smoke_run_outcome(gtop_nsh::tsx::laid_out());
                if let Err(message) = outcome {
                    eprintln!("{message}");
                }
                #[cfg(target_os = "macos")]
                {
                    SMOKE_FAILED.store(outcome.is_err(), std::sync::atomic::Ordering::SeqCst);
                    platform::quit_app();
                }
                #[cfg(target_os = "linux")]
                std::process::exit(if outcome.is_ok() { 0 } else { 1 });
            });
        }
    }
    gtop_nsh::js_errors::install();
    let path = gtop_nsh::bundle_path(
        &std::env::current_exe().unwrap_or_default(),
        std::env::var_os("GTOP_NSH_BUNDLE_DIR"),
    );
    let bundle = match platform::Bundle::read(&path) {
        Ok(bundle) => bundle,
        Err(error) => {
            gtop_nsh::window_failed(
                &format!(
                    "cannot read its interface at {}: {error}. Install gtop again, or set \
                     GTOP_NSH_BUNDLE_DIR to the output folder of `nsh build`.",
                    path.display()
                ),
                !smoke,
            );
            return std::process::ExitCode::FAILURE;
        }
    };
    let started = std::time::Instant::now();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let laid_out = gtop_nsh::tsx::laid_out();
            if gtop_nsh::startup_failed(laid_out, started.elapsed()) {
                gtop_nsh::window_failed(
                    "its window got no first layout in time. The app did not start",
                    !smoke,
                );
                return;
            }
            if laid_out {
                return;
            }
        }
    });
    gtop_nsh::refresh::read_system_early();
    let support_dir = gtop_nsh::refresh::default_support_dir();
    let tokens = Settings::load_from(&support_dir.join("palette.json"))
        .base()
        .tokens();
    platform::set_ui_sets(gtop_nsh::ui_sets());
    let exit = platform::run_app(
        platform::AppSource::Bundle(bundle),
        platform::AppOptions {
            title: "gtop".to_owned(),
            app_id: "dev.gtop.nsh".to_owned(),
            size: gtop_nsh::WINDOW_SIZE,
            appearance: gtop_nsh::theme::appearance(&tokens),
            data_dir: Some(support_dir.join("nsh")),
            limits: platform::Limits::standalone(),
            ..Default::default()
        },
    );
    #[cfg(target_os = "macos")]
    if SMOKE_FAILED.load(std::sync::atomic::Ordering::SeqCst) {
        return std::process::ExitCode::FAILURE;
    }
    std::process::Termination::report(exit)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn main() {
    eprintln!("gtop-nsh runs on macOS and Linux only");
}

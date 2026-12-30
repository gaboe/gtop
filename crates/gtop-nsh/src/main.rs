//! gtop on NSH, on the native backend of the system: AppKit or GTK 4. `--exit-after <seconds>`
//! quits the app cleanly after that time, for the measurement script.

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn main() -> std::process::ExitCode {
    use gtop_model::palette::Settings;
    #[cfg(target_os = "linux")]
    use nsh_platform_linux as platform;
    #[cfg(target_os = "macos")]
    use nsh_platform_macos as platform;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--exit-after" {
            let seconds: f64 = args
                .next()
                .and_then(|s| s.parse().ok())
                .expect("--exit-after takes a number of seconds");
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
                #[cfg(target_os = "macos")]
                platform::quit_app();
                #[cfg(target_os = "linux")]
                std::process::exit(0);
            });
        }
    }
    let path = gtop_nsh::bundle_path(
        &std::env::current_exe().unwrap_or_default(),
        std::env::var_os("GTOP_NSH_BUNDLE_DIR"),
    );
    let bundle = match platform::Bundle::read(&path) {
        Ok(bundle) => bundle,
        Err(error) => {
            eprintln!(
                "gtop cannot read its interface at {}: {error}. Install gtop again, or set \
                 GTOP_NSH_BUNDLE_DIR to the output folder of `nsh build`.",
                path.display()
            );
            return std::process::ExitCode::FAILURE;
        }
    };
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
    std::process::Termination::report(exit)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn main() {
    eprintln!("gtop-nsh runs on macOS and Linux only");
}

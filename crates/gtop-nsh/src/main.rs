//! gtop on NSH, on the machine's AppKit backend. `--exit-after <seconds>`
//! quits the app cleanly after that time, for the measurement script.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    use gtop_model::palette::Settings;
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
                platform::quit_app();
            });
        }
    }
    gtop_nsh::refresh::read_system_early();
    let support_dir = gtop_nsh::refresh::default_support_dir();
    let tokens = Settings::load_from(&support_dir.join("palette.json"))
        .base()
        .tokens();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<gtop_nsh::App>()),
        platform::AppOptions {
            title: "gtop".to_owned(),
            app_id: "dev.gtop.nsh".to_owned(),
            size: gtop_nsh::WINDOW_SIZE,
            appearance: gtop_nsh::theme::appearance(&tokens),
            data_dir: Some(support_dir.join("nsh")),
            ..Default::default()
        },
    )
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("gtop-nsh runs on macOS only");
}

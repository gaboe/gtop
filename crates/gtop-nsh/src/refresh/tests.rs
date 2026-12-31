use super::*;
use futures::executor::block_on;

#[test]
fn a_burst_of_settings_is_one_write_of_the_last_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("palette.json");
    let (sender, receiver) = mpsc::unbounded();
    let mut custom = Settings::default();
    for active in 0..5 {
        custom.active = active;
        sender.unbounded_send(custom.clone()).unwrap();
    }
    drop(sender);
    let writes = std::cell::Cell::new(0);
    block_on(drain_settings(
        receiver,
        |settings| {
            writes.set(writes.get() + 1);
            let saved = settings.save_to(&path).map_err(|error| error.to_string());
            async move { saved }
        },
        |message| panic!("{message}"),
    ));
    assert_eq!(writes.get(), 1);
    assert_eq!(Settings::load_from(&path).active, 4);
}

#[test]
fn quitting_writes_the_queued_settings_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("palette.json");
    let (sender, receiver) = mpsc::unbounded();
    let queued = Settings {
        active: 2,
        ..Settings::default()
    };
    sender.unbounded_send(queued).unwrap();
    let writer = drain_settings(
        receiver,
        |settings| {
            let saved = settings.save_to(&path).map_err(|error| error.to_string());
            async move { saved }
        },
        |message| panic!("{message}"),
    );
    block_on(finish_settings_writer(sender, writer));
    assert_eq!(Settings::load_from(&path).active, 2);
}

#[test]
fn a_failed_write_is_reported_as_a_status() {
    let (sender, receiver) = mpsc::unbounded();
    sender.unbounded_send(Settings::default()).unwrap();
    drop(sender);
    let mut messages = Vec::new();
    block_on(drain_settings(
        receiver,
        |_| async { Err("disk full".to_string()) },
        |message| messages.push(message),
    ));
    assert_eq!(messages, ["Settings could not be saved: disk full"]);
}

fn fixture_job(history: Arc<Mutex<History>>, cached_minute: Option<u64>) -> Job {
    Job {
        processes: ProcessRead::Read,
        source: Source::Fixture {
            snapshot: gtop_model::test_data::snapshot,
        },
        core: Arc::default(),
        ports: Ports::new(&AppConfig {
            source: Source::Fixture {
                snapshot: gtop_model::test_data::snapshot,
            },
            support_dir: PathBuf::new(),
            interval: DEFAULT_INTERVAL,
            probe: Arc::default(),
        }),
        history,
        counters: Arc::default(),
        forced: false,
        ports_wanted: false,
        paused: false,
        interval: DEFAULT_INTERVAL,
        cached_minute,
        taken: None,
    }
}

#[test]
fn a_fixture_sample_is_recorded_and_persists_once_per_minute() {
    let dir = tempfile::tempdir().unwrap();
    let opened = History::open(
        &dir.path().join("history.sqlite"),
        &dir.path().join("history.json"),
        format::now() as u64,
    )
    .unwrap();
    let history = Arc::new(Mutex::new(opened));
    let first = take_sample(fixture_job(history.clone(), None));
    assert_eq!(first.snapshot.as_ref().unwrap().processes.len(), 4);
    assert!(
        matches!(first.history_save, Some(Ok(()))),
        "{:?}",
        first.history_save
    );
    let minute = first.minute.expect("the first sample persists its minute");
    let again = take_sample(fixture_job(history, Some(minute)));
    assert!(again.history_save.is_none() && again.minute.is_none());
}

#[test]
fn refresh_now_forces_one_sample_and_wakes_the_loop() {
    let (control, mut events) = Control::new();
    assert!(!take_forced_refresh(&control.forced));
    control.refresh_now();
    assert!(take_forced_refresh(&control.forced));
    assert!(!take_forced_refresh(&control.forced));
    assert!(events.try_recv().is_ok());
    assert!(!refresh_stopped(&mut events));
}

#[cfg(target_os = "linux")]
#[test]
fn on_linux_the_installed_app_has_the_gtop_folder_and_a_dev_run_its_own() {
    let folder = |exe| support_dir_for(Some(Path::new(exe)));
    let installed = folder("/usr/local/bin/gtop");
    assert!(installed.ends_with("gtop"), "{installed:?}");
    assert!(installed.starts_with(gtop_model::history::data_dir()));
    let dev = folder("/work/gtop/target/debug/gtop-nsh");
    assert!(dev.ends_with("gtop-nsh"), "{dev:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn the_installed_app_keeps_its_data_in_the_gtop_folder() {
    let exe = Path::new("/Applications/gtop.app/Contents/MacOS/gtop");
    let dir = support_dir_for(Some(exe));
    assert!(dir.ends_with("Library/Application Support/gtop"), "{dir:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_dev_run_keeps_its_data_apart_in_the_gtop_nsh_folder() {
    for exe in [
        Some(Path::new("/work/gtop/target/debug/gtop-nsh")),
        Some(Path::new("/work/MacOS/gtop")),
        Some(Path::new("/work/gtop/Contents/MacOS/gtop")),
        None,
    ] {
        let dir = support_dir_for(exe);
        assert!(
            dir.ends_with("Library/Application Support/gtop-nsh"),
            "{exe:?} -> {dir:?}"
        );
    }
}

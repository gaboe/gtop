use super::*;

pub(super) fn snapshot() -> Snapshot {
    let mut snapshot = test_data::snapshot();
    snapshot.stats.power = Some(gtop_core::monitoring::Power {
        percent: 80,
        state: gtop_core::monitoring::BatteryState::Charging {
            minutes_to_full: Some(85),
        },
        system_watts: Some(70.4),
        battery_watts: Some(12.3),
        adapter_watts: Some(90),
    });
    let names = [
        "Xcode",
        "Safari",
        "rust-analyzer",
        "WindowServer",
        "cargo",
        "node",
        "Slack",
        "Spotify",
        "OrbStack",
        "kernel_task",
        "Finder",
        "mds_stores",
        "Safari Web Content",
        "Terminal",
        "Code",
        "rustc",
        "Docker",
        "launchd",
        "Activity Monitor",
        "loginwindow",
        "Dock",
        "SystemUIServer",
        "ControlCenter",
        "NotificationCenter",
        "coreaudiod",
        "bluetoothd",
        "sharingd",
        "bird",
        "cloudd",
        "distnoted",
        "cfprefsd",
        "securityd",
        "syslogd",
        "timed",
        "locationd",
        "powerd",
        "logd",
        "configd",
        "postgres",
        "redis-server",
    ];
    snapshot.processes = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut p = test_data::process(1000 + i as u32, name, 65. / (1. + i as f32 * 0.6));
            p.user = "demo".into();
            p.gpu_usage = matches!(*name, "Xcode" | "Safari" | "WindowServer" | "Spotify")
                .then_some(8. + i as f32);
            p.memory_usage = (120 + (40 - i) * 24) as u64 * 1024 * 1024;
            p.executable = match *name {
                "Xcode" | "Safari" | "Slack" | "Spotify" | "OrbStack" | "Code" => {
                    format!("/Users/demo/Applications/{name}.app/Contents/MacOS/{name}")
                }
                "cargo" | "rustc" | "rust-analyzer" => format!("/Users/demo/.cargo/bin/{name}"),
                "node" | "postgres" | "redis-server" => format!("/Users/demo/bin/{name}"),
                _ => format!("/System/Library/{name}"),
            };
            p.argv = vec![p.executable.clone()];
            p.command = p.executable.clone();
            p.environ = vec!["USER=demo".into(), "HOSTNAME=demo-mac".into()];
            p.threads = Some(4 + i as u32 % 20);
            p.start_time = 1_799_990_000;
            p.run_time = 10_000;
            p.disk_usage = (128_000 + i as u64 * 1024, 32_000);
            p.disk_sample_seconds = Some(3.);
            p.ports = match *name {
                "node" => vec![3000],
                "postgres" => vec![5432],
                "redis-server" => vec![6379],
                _ => vec![],
            };
            p
        })
        .collect::<Vec<_>>()
        .into();
    let s = &mut snapshot.stats;
    s.cpu_usage = vec![38., 52., 28., 44., 18., 25., 12., 20.];
    s.memory_total = 32 << 30;
    s.memory_used = 19 << 30;
    s.memory_free = 13 << 30;
    s.memory_cached = 4 << 30;
    s.memory_breakdown = Some(gtop_core::monitoring::MemoryBreakdown {
        wired: 4 << 30,
        active: 12 << 30,
        compressed: 3 << 30,
        inactive: 7 << 30,
        purgeable: 1 << 30,
        speculative: 1 << 29,
        file_cache: 4 << 30,
        free: 5 << 30,
        other: 1 << 29,
    });
    s.swap_used = 256 << 20;
    s.uptime = 172_800;
    s.load_avg = [2.4, 2.1, 1.8];
    s.network_rx_bytes = 2_400_000;
    s.network_tx_bytes = 420_000;
    s.disk_used_bytes = 580_000_000_000;
    s.disk_free_bytes = 414_000_000_000;
    s.disk_purgeable_bytes = 42_000_000_000;
    s.temperatures[0].celsius = 62.;
    s.temperatures.extend(
        [("GPU", 56.), ("SSD", 39.), ("Battery", 31.)].map(|(name, celsius)| {
            gtop_core::monitoring::Temperature {
                name: name.into(),
                celsius,
            }
        }),
    );
    s.fans = [(0, 2380.), (1, 2410.)]
        .map(|(index, rpm)| gtop_core::monitoring::Fan {
            index,
            rpm,
            max_rpm: Some(5900.),
        })
        .into();
    s.gpus = vec![gtop_core::monitoring::GpuInfo {
        name: "Apple M2 Pro".into(),
        vendor: "Apple".into(),
        utilization: Some(24.),
        memory_total: None,
        memory_used: None,
        temperature: Some(56.),
        power_watts: Some(8.),
        core_clock_mhz: Some(900),
    }];
    snapshot.process_observed_at = 1_800_000_000;
    snapshot
}

/// One made-up process of the README scene.
struct Scene {
    name: &'static str,
    pid: u32,
    /// Percent of one core.
    cpu: f32,
    megabytes: u64,
    gpu: Option<f32>,
    minutes: u64,
    port: Option<u16>,
    command: &'static str,
}

const fn scene(
    name: &'static str,
    pid: u32,
    cpu: f32,
    megabytes: u64,
    minutes: u64,
    command: &'static str,
) -> Scene {
    Scene {
        name,
        pid,
        cpu,
        megabytes,
        gpu: None,
        minutes,
        port: None,
        command,
    }
}

const fn on_gpu(gpu: f32, scene: Scene) -> Scene {
    Scene {
        gpu: Some(gpu),
        ..scene
    }
}

const fn listening(port: u16, scene: Scene) -> Scene {
    Scene {
        port: Some(port),
        ..scene
    }
}

/// A developer's Mac in the middle of a release build. No process, path or port is real.
#[rustfmt::skip]
const SCENE: &[Scene] = &[
    scene("rustc", 48213, 187.4, 2140, 2, "rustc --crate-name orbit_server --edition=2024 -C opt-level=3"),
    scene("rustc", 48219, 121.9, 1310, 1, "rustc --crate-name orbit_store --edition=2024 -C opt-level=3"),
    on_gpu(21.4, scene("WindowServer", 412, 38.6, 1180, 4380, "/System/Library/PrivateFrameworks/SkyLight.framework/WindowServer -daemon")),
    listening(5173, scene("node", 47102, 26.3, 612, 214, "node ./node_modules/.bin/vite --port 5173")),
    on_gpu(9.8, scene("Google Chrome Helper (GPU)", 1893, 21.7, 934, 1326, "Google Chrome Helper (GPU) --type=gpu-process")),
    listening(5432, scene("postgres", 903, 14.2, 388, 4371, "postgres -D /opt/homebrew/var/postgresql@18")),
    scene("rust-analyzer", 46880, 11.6, 2870, 221, "rust-analyzer --log-file /tmp/rust-analyzer.log"),
    scene("cargo", 48190, 8.9, 214, 3, "cargo build --release --workspace"),
    on_gpu(3.1, scene("zed", 46871, 7.4, 846, 222, "/Applications/Zed.app/Contents/MacOS/zed ~/code/orbit")),
    scene("OrbStack Helper", 1207, 6.8, 1920, 4366, "OrbStack Helper vmgr -build-id 2010000"),
    scene("kernel_task", 0, 6.1, 402, 4381, "kernel_task"),
    scene("mds_stores", 588, 5.2, 276, 4379, "/System/Library/Frameworks/CoreServices.framework/mds_stores"),
    listening(6379, scene("redis-server", 911, 3.4, 48, 4371, "redis-server 127.0.0.1:6379")),
    on_gpu(1.2, scene("Slack Helper (Renderer)", 2214, 2.9, 731, 1319, "Slack Helper (Renderer) --type=renderer")),
    on_gpu(0.8, scene("Spotify", 2307, 2.6, 418, 1304, "/Applications/Spotify.app/Contents/MacOS/Spotify")),
    scene("ghostty", 1744, 2.2, 262, 1330, "/Applications/Ghostty.app/Contents/MacOS/ghostty"),
    scene("coreaudiod", 471, 1.9, 34, 4380, "/usr/sbin/coreaudiod"),
    scene("launchd", 1, 1.3, 29, 4381, "/sbin/launchd"),
    scene("bluetoothd", 455, 1.1, 41, 4380, "/usr/sbin/bluetoothd"),
    scene("fseventsd", 389, 0.9, 22, 4381, "/System/Library/Frameworks/CoreServices.framework/fseventsd"),
    scene("Finder", 1121, 0.8, 188, 4366, "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder"),
    scene("trustd", 512, 0.7, 26, 4379, "/usr/libexec/trustd"),
    scene("Dock", 1118, 0.6, 121, 4366, "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock"),
    scene("ControlCenter", 1130, 0.5, 97, 4366, "/System/Library/CoreServices/ControlCenter.app/Contents/MacOS/ControlCenter"),
    scene("bird", 1166, 0.4, 38, 4365, "/System/Library/PrivateFrameworks/CloudDocsDaemon.framework/bird"),
    scene("sharingd", 1171, 0.3, 45, 4365, "/usr/libexec/sharingd"),
    scene("cfprefsd", 498, 0.3, 11, 4380, "/usr/sbin/cfprefsd agent"),
    scene("powerd", 367, 0.2, 9, 4381, "/System/Library/CoreServices/powerd.bundle/powerd"),
    scene("distnoted", 492, 0.2, 7, 4380, "/usr/sbin/distnoted agent"),
    scene("logd", 351, 0.2, 31, 4381, "/usr/libexec/logd"),
];

/// Seconds of CPU, peak percent of one core, peak megabytes, GPU seconds, and
/// megabytes read and written, by name, over 24 hours. The 1 h view takes a share of it.
#[rustfmt::skip]
const DAY: &[(&str, f64, f32, u64, f64, f64, f64)] = &[
    ("rustc", 43_284., 742., 3060, 0., 18_400., 52_700.),
    ("WindowServer", 13_920., 96., 1240, 7_860., 210., 96.),
    ("rust-analyzer", 9_540., 388., 3120, 0., 6_900., 1_840.),
    ("node", 6_120., 164., 910, 0., 2_310., 640.),
    ("Google Chrome Helper (GPU)", 5_460., 88., 1080, 3_540., 120., 74.),
    ("postgres", 3_780., 71., 462, 0., 8_640., 12_900.),
    ("cargo", 2_640., 118., 388, 0., 3_750., 4_420.),
    ("mds_stores", 2_310., 143., 512, 0., 5_180., 1_960.),
    ("OrbStack Helper", 2_160., 64., 2140, 0., 1_420., 2_880.),
    ("zed", 1_980., 57., 980, 1_260., 340., 128.),
    ("kernel_task", 1_740., 48., 455, 0., 0., 0.),
    ("ld", 1_320., 286., 1870, 0., 4_260., 3_310.),
    ("Slack Helper (Renderer)", 1_080., 42., 812, 390., 96., 210.),
    ("Spotify", 960., 19., 466, 240., 640., 88.),
    ("photoanalysisd", 900., 91., 640, 660., 2_240., 310.),
    ("ghostty", 720., 31., 304, 180., 24., 18.),
    ("git", 540., 97., 268, 0., 1_890., 720.),
    ("redis-server", 420., 12., 61, 0., 12., 460.),
    ("coreaudiod", 380., 6., 38, 0., 0., 0.),
    ("Finder", 240., 22., 214, 30., 88., 41.),
    ("launchd", 210., 9., 32, 0., 14., 22.),
    ("trustd", 150., 14., 35, 0., 31., 12.),
];

/// The README scene: the test snapshot with the processes of [`SCENE`].
fn build_scene() -> Snapshot {
    let mut snapshot = snapshot();
    let now = 1_800_000_000;
    let mut processes: Vec<_> = SCENE
        .iter()
        .map(|scene| {
            let mut p = test_data::process(scene.pid, scene.name, scene.cpu);
            p.user = match scene.name {
                "WindowServer" => "_windowserver",
                "coreaudiod" => "_coreaudiod",
                "postgres" | "redis-server" => "demo",
                _ if scene.pid < 1000 => "root",
                _ => "demo",
            }
            .into();
            p.gpu_usage = scene.gpu;
            p.memory_usage = scene.megabytes * 1_000_000;
            p.command = scene.command.into();
            p.argv = scene.command.split(' ').map(Into::into).collect();
            p.executable = p.argv[0].clone();
            p.start_time = now - scene.minutes * 60;
            p.run_time = scene.minutes * 60;
            p.ports = scene.port.into_iter().collect();
            p.threads = Some(12);
            p.disk_usage = (0, 0);
            p.disk_sample_seconds = Some(3.);
            p
        })
        .collect();
    processes[0].ppid = 48190;
    processes[0].disk_usage = (18_600_000, 74_400_000);
    // gtop's own row carries the averages the installed app has recorded.
    let mut own = test_data::process(47950, "gtop", 1.5);
    own.user = "demo".into();
    own.gpu_usage = None;
    own.memory_usage = 158_000_000;
    own.command = "/Applications/gtop.app/Contents/MacOS/gtop".into();
    own.start_time = now - 3600;
    own.run_time = 3600;
    processes.push(own);
    processes.sort_by(|a, b| b.cpu_usage.total_cmp(&a.cpu_usage));
    snapshot.processes = processes.into();
    let s = &mut snapshot.stats;
    s.cpu_usage = vec![92., 81., 88., 74., 63., 46., 28., 21.];
    s.memory_used = 23 << 30;
    s.memory_free = 9 << 30;
    s.swap_used = 1_300_000_000;
    s.uptime = 262_860;
    s.load_avg = [6.8, 4.9, 3.7];
    s.temperatures[0].celsius = 81.;
    s.temperatures[1].celsius = 58.;
    s.gpus[0].name = "Apple M1 Pro".into();
    s.gpus[0].utilization = Some(36.);
    s.gpus[0].memory_used = Some(3_400_000_000);
    s.gpus[0].memory_total = Some(32 << 30);
    snapshot
}

/// Whole-Mac percent that a build took in a minute of the last hour.
fn last_hour_build(minute: usize) -> f64 {
    match minute {
        4..=7 | 33..=36 => 48.,
        16..=17 | 45 => 26.,
        56..=59 => [26., 42., 50., 56.][minute - 56],
        _ => 0.,
    }
}

/// Percent of one core that all compilers used in a ten-minute column of the scene's day.
fn compiling(column: usize) -> f32 {
    const BUILDS: [usize; 9] = [2, 11, 17, 30, 34, 41, 52, 75, 81];
    if column >= 138 {
        let minutes = (column - 138) * 10..(column - 137) * 10;
        return (minutes.map(last_hour_build).sum::<f64>() / 10. / 0.17) as f32;
    }
    BUILDS
        .iter()
        .filter_map(|start| [70., 240., 310., 140.].get(column.checked_sub(*start)?))
        .sum()
}

/// Whole-Mac load of a minute of the scene's day, in percent, from its place in the day.
fn load(hour: f64, i: usize) -> f64 {
    let ripple = ((i * 37 + i * i * 11) % 23) as f64;
    let base = match hour {
        h if h < 3.4 => 24.,
        h if h < 4.3 => 9.,
        h if h < 9.1 => 31.,
        h if h < 12. => 7.,
        h if h < 14.2 => 17.,
        h if h < 21.8 => 3.,
        h if h < 23. => 14.,
        _ => 31.,
    };
    let backup = if (17.5..18.1).contains(&hour) {
        30.
    } else {
        0.
    };
    let working = base > 15.;
    base + ripple * if working { 0.55 } else { 0.12 } + backup
}

/// Fills a history view with the scene: its tape and its rows by name.
fn fill(view: &mut history::HistoryView) {
    let count = view.columns.len();
    for (i, column) in view.columns.iter_mut().enumerate() {
        let minute = 1440 - count + i;
        let hour = minute as f64 / 60.;
        let cpu = match minute.checked_sub(1380) {
            Some(last) => load(hour, last) + last_hour_build(last),
            None => load(hour, minute / 10) + compiling(minute / 10) as f64 * 0.17,
        }
        .min(96.);
        // The Mac slept with the lid closed for a while in the night.
        if (19.2..20.6).contains(&hour) {
            *column = None;
            continue;
        }
        let column = column.as_mut().unwrap();
        column.cpu = cpu;
        column.memory = 58. + cpu / 8.;
        column.gpu = Some(8. + cpu / 3.);
        column.temperature = Some(44. + cpu * 0.42);
        column.peak_temperature = Some(47. + cpu * 0.44);
        column.io = history::IoHistory {
            bytes: [
                Some(1_400_000. * cpu),
                Some(260_000. * cpu),
                Some(9_000_000. * cpu),
                Some(16_000_000. * cpu),
            ],
            peaks: [
                Some(60_000. * cpu),
                Some(14_000. * cpu),
                Some(400_000. * cpu),
                Some(900_000. * cpu),
            ],
            seconds: [60.; 4],
            free: Some(414_000_000_000.),
            free_seconds: 60.,
        };
    }
    let share = if count == 60 {
        0.09
    } else {
        count as f64 / 1440.
    };
    view.rows = DAY
        .iter()
        .map(|&(name, cpu, peak, memory, gpu, read, write)| {
            let share = if count == 60 && name == "rustc" {
                37.4 / 721.4
            } else {
                share
            };
            (
                name.into(),
                history::ProcessTotal {
                    disk_read_bytes: read * 1e6 * share,
                    disk_write_bytes: write * 1e6 * share,
                    cpu_seconds: cpu * share,
                    gpu_seconds: gpu * share,
                    peak_memory: memory * 1_000_000,
                    peak_cpu: peak,
                },
            )
        })
        .collect();
    view.total_cpu = view.rows.iter().map(|(_, total)| total.cpu_seconds).sum();
    view.covered = view.columns.iter().flatten().count();
    view.cached_leaders = history::Metric::ALL.map(|metric| view.leaders(metric));
}

/// What the details panel says about the scene's busiest process.
fn compiler_history() -> analysis::ProcessHistory {
    let slept = |i: usize| (115..124).contains(&i);
    let tape = |scale: f64| {
        (0..144)
            .map(|i| (!slept(i)).then(|| compiling(i) as f64 * scale))
            .collect::<Vec<_>>()
    };
    analysis::ProcessHistory {
        columns: (0..144)
            .map(|i| (!slept(i)).then(|| compiling(i)))
            .collect(),
        disk_columns: [tape(18.4e9 / 7214.), tape(52.7e9 / 7214.)],
        disk_read_bytes: 18_400_000_000.,
        disk_write_bytes: 52_700_000_000.,
        pattern: "Busy often: 28 % of recorded minutes.".into(),
        core_minutes: 721.4,
        busy_average: 192.,
        peak_cpu: 742.,
        peak_minute: 29_998_880,
        longest_busy_minutes: 80,
        peak_memory: 3_060_000_000,
        recorded_minutes: 1356,
    }
}

#[test]
#[ignore = "writes fixture-only README screenshots with headless Metal"]
fn readme_screenshots() {
    struct ClockGuard;
    impl Drop for ClockGuard {
        fn drop(&mut self) {
            FIXED_CLOCK.with(|v| v.set(false));
        }
    }
    let _clock = ClockGuard;
    FIXED_CLOCK.with(|v| v.set(true));
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(gpui_apple::AppleTextSystem::new()),
        Arc::new(gpui_kit_assets::Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_component::init(cx);
        theme::init(cx);
    });
    for bytes in [
        include_bytes!("../assets/fonts/DotoDisplay.ttf").as_slice(),
        include_bytes!("../assets/fonts/ArchivoDisplay.ttf").as_slice(),
        include_bytes!("../assets/fonts/JetBrainsMono.ttf").as_slice(),
        include_bytes!("../assets/fonts/ArchivoLabels.ttf").as_slice(),
        include_bytes!("../assets/fonts/Silkscreen.ttf").as_slice(),
    ] {
        cx.text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(bytes)])
            .unwrap();
    }
    let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    std::fs::create_dir_all(&output).unwrap();
    for (name, history, detail, palette) in [
        ("detail", None, true, 0),
        ("live", None, false, 0),
        ("history24h", Some(2), false, 0),
        ("ice", None, true, 1),
        ("phosphor", None, true, 2),
        ("aluminium", None, true, 4),
    ] {
        let mut monitor = None;
        let handle = cx
            .open_window(size(px(1480.), px(960.)), |window, cx| {
                let entity = cx.new(|cx| {
                    let mut m = fixture_from_snapshot(build_scene(), window, cx);
                    m.settings.active = palette;
                    let base = m.settings.base();
                    m.table.update(cx, |table, _| table.base = base);
                    m.history.iter_mut().for_each(fill);
                    m.tick_ms = 6.4;
                    m.view = history;
                    if detail {
                        let selected = m.snapshot.as_ref().unwrap().processes[0].clone();
                        let key = ProcessKey::from(&selected);
                        m.traces.insert(
                            key,
                            (0..90)
                                .map(|i| {
                                    let rise = (i as f32 / 26.).min(1.);
                                    let dip = if (52..58).contains(&i) { 74. } else { 0. };
                                    let cpu = 38. + 150. * rise + ((i * 7) % 19) as f32 - dip;
                                    (1_800_000_000. - 89. + i as f64, cpu)
                                })
                                .collect(),
                        );
                        m.select(key, cx);
                        let mut analysis =
                            analysis::analyze(&selected.name, &selected.command, 30_000_000, []);
                        analysis.history = Some(compiler_history());
                        m.details.as_mut().unwrap().analysis = Some(analysis);
                    }
                    m
                });
                monitor = Some(entity.clone());
                cx.new(|cx| Root::new(entity, window, cx))
            })
            .expect("headless Metal window");
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
        }
        let image = cx
            .capture_screenshot(handle.into())
            .expect("headless Metal screenshot");
        image.save(output.join(format!("{name}.png"))).unwrap();
        println!("{name}.png {}x{}", image.width(), image.height());
        drop(monitor);
    }
}

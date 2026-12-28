//! The README pictures: the real window of gtop over a made-up Mac in the middle of a
//! release build. No process, path, port or number of the scene comes from a real machine,
//! except gtop's own row, which carries the averages the installed app has recorded.
//!
//! `pictures <live|detail> <palette index> <empty folder>` opens the window and keeps the
//! scene's day of history in the folder.
//! `cargo xtask pictures` draws every picture.

use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::OnceLock,
    time::Duration,
};

use gtop_core::{
    ProcessInfo, Snapshot,
    monitoring::{BatteryState, Fan, GpuInfo, Power, Temperature},
};
use gtop_model::{
    format,
    history::{Bucket, IoHistory, ProcessTotal},
    model::ProcessKey,
    test_data,
};
use gtop_nsh::{AppConfig, AppModel, Source, WINDOW_SIZE, refresh, screen_with, window_attributes};
use nsh_core::{
    element::desktop::{quit, window as app_window},
    prelude::*,
};
#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;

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
    // 1.5 % of one core for the whole recorded day.
    ("gtop", 1_220., 4.6, 172, 0., 260., 190.),
    ("bluetoothd", 330., 7., 44, 0., 0., 0.),
    ("fseventsd", 290., 11., 26, 0., 18., 36.),
    ("Dock", 200., 14., 128, 0., 22., 6.),
];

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

/// What the command line asks for.
struct Shot {
    detail: bool,
    palette: usize,
    folder: PathBuf,
    /// Unix time of the start, in seconds.
    now: u64,
}

static SHOT: OnceLock<Shot> = OnceLock::new();

fn shot() -> &'static Shot {
    SHOT.get().expect("main sets the shot")
}

fn owner(scene: &Scene) -> &'static str {
    match scene.name {
        "WindowServer" => "_windowserver",
        "coreaudiod" => "_coreaudiod",
        "postgres" | "redis-server" => "demo",
        _ if scene.pid < 1000 => "root",
        _ => "demo",
    }
}

fn process(scene: &Scene) -> ProcessInfo {
    let mut p = test_data::process(scene.pid, scene.name, scene.cpu);
    p.user = owner(scene).into();
    p.gpu_usage = scene.gpu;
    p.memory_usage = scene.megabytes * 1_000_000;
    p.command = scene.command.into();
    // A program's name can hold spaces: "Slack Helper (Renderer)".
    let (program, rest) = match scene.command.strip_prefix(scene.name) {
        Some(rest) => (scene.name, rest),
        None => scene.command.split_once(' ').unwrap_or((scene.command, "")),
    };
    p.argv = std::iter::once(program)
        .chain(rest.split_whitespace())
        .map(Into::into)
        .collect();
    p.executable = p.argv[0].clone();
    p.start_time = shot().now - scene.minutes * 60;
    p.run_time = scene.minutes * 60;
    p.ports = scene.port.into_iter().collect();
    p.threads = Some(12);
    p.disk_sample_seconds = Some(3.);
    p
}

/// The newest sample of the scene.
fn snapshot() -> Snapshot {
    // The mean time of a sample in the installed app's own log.
    std::thread::sleep(Duration::from_millis(55));
    let mut snapshot = test_data::snapshot();
    let mut processes: Vec<_> = SCENE.iter().map(process).collect();
    processes[0].ppid = 48190;
    processes[0].disk_usage = (18_600_000, 74_400_000);
    // The means of the installed app's own log.
    let mut own = process(&scene(
        "gtop",
        std::process::id(),
        1.5,
        172,
        4366,
        "/Applications/gtop.app/Contents/MacOS/gtop",
    ));
    own.user = "demo".into();
    processes.push(own);
    processes.sort_by(|a, b| b.cpu_usage.total_cmp(&a.cpu_usage));
    snapshot.processes = processes.into();
    snapshot.process_observed_at = format::now() as u64;
    let s = &mut snapshot.stats;
    s.cpu_usage = vec![92., 81., 88., 74., 63., 46., 28., 21.];
    s.memory_used = 23 << 30;
    s.memory_free = 9 << 30;
    s.swap_used = 1_300_000_000;
    s.uptime = 262_860;
    s.load_avg = [6.8, 4.9, 3.7];
    s.network_rx_bytes = 2_400_000;
    s.network_tx_bytes = 420_000;
    s.disk_used_bytes = 580_000_000_000;
    s.disk_free_bytes = 414_000_000_000;
    s.disk_purgeable_bytes = 42_000_000_000;
    s.temperatures = [("CPU", 81.), ("GPU", 58.), ("SSD", 39.), ("Battery", 31.)]
        .map(|(name, celsius)| Temperature {
            name: name.into(),
            celsius,
        })
        .into();
    s.fans = [(0, 2380.), (1, 2410.)]
        .map(|(index, rpm)| Fan {
            index,
            rpm,
            max_rpm: Some(5900.),
        })
        .into();
    s.gpus = vec![GpuInfo {
        name: "Apple M1 Pro".into(),
        vendor: "Apple".into(),
        utilization: Some(36.),
        memory_total: Some(32 << 30),
        memory_used: Some(3_400_000_000),
        temperature: Some(58.),
        power_watts: Some(8.),
        core_clock_mhz: Some(900),
    }];
    s.power = Some(Power {
        percent: 80,
        state: BatteryState::Charging {
            minutes_to_full: Some(85),
        },
        system_watts: Some(70.4),
        battery_watts: Some(12.3),
        adapter_watts: Some(90),
    });
    snapshot
}

const DAY_MINUTES: usize = 1440;
/// The memory of the scene's Mac, in bytes.
const MEMORY: f64 = (32_u64 << 30) as f64;

/// Whether the Mac slept with the lid closed in that minute of the day.
fn asleep(minute: usize) -> bool {
    (1152..1236).contains(&minute)
}

/// Whole-Mac CPU of a minute of the scene's day, in percent.
fn mac_cpu(minute: usize) -> f64 {
    let hour = minute as f64 / 60.;
    let cpu = match minute.checked_sub(1380) {
        Some(last) => load(hour, last) + last_hour_build(last),
        None => load(hour, minute / 10) + f64::from(compiling(minute / 10)) * 0.17,
    };
    cpu.min(96.)
}

/// How much compilers work in a minute of the day.
fn compiler_work(minute: usize) -> f64 {
    match minute.checked_sub(1380) {
        Some(last) => last_hour_build(last) / 0.17,
        None => f64::from(compiling(minute / 10)),
    }
}

/// One minute's part of every process of [`DAY`]. `shares` are the minute's parts of the
/// day's compiler work and of its other work, `heights` the same against their busiest minute.
fn processes_of(shares: [f64; 2], heights: [f64; 2]) -> BTreeMap<String, ProcessTotal> {
    DAY.iter()
        .filter_map(|&(name, cpu, peak, megabytes, gpu, read, write)| {
            let kind = usize::from(!matches!(name, "rustc" | "cargo" | "ld"));
            let (share, height) = (shares[kind], heights[kind]);
            (share > 0.).then(|| {
                let total = ProcessTotal {
                    cpu_seconds: cpu * share,
                    gpu_seconds: gpu * share,
                    peak_memory: (megabytes as f64 * 1e6 * (0.6 + 0.4 * height)) as u64,
                    peak_cpu: peak * height as f32,
                    disk_read_bytes: read * 1e6 * share,
                    disk_write_bytes: write * 1e6 * share,
                };
                (name.to_owned(), total)
            })
        })
        .collect()
}

/// The scene's day up to the minute before `now`, one bucket a minute.
fn day(now: u64) -> Vec<Bucket> {
    let first = now / 60 - DAY_MINUTES as u64;
    let work = |minute: usize| {
        [
            compiler_work(minute),
            load(minute as f64 / 60., minute / 10),
        ]
    };
    let awake = || (0..DAY_MINUTES).filter(|minute| !asleep(*minute));
    let sums = awake().fold([0.; 2], |sum, m| [sum[0] + work(m)[0], sum[1] + work(m)[1]]);
    let tops = awake().fold([0_f64; 2], |top, m| {
        [top[0].max(work(m)[0]), top[1].max(work(m)[1])]
    });
    awake()
        .map(|minute| {
            let (cpu, work) = (mac_cpu(minute), work(minute));
            let rates = [23_000., 4_300., 150_000., 266_000.].map(|rate| rate * cpu);
            Bucket {
                minute: first + minute as u64,
                seconds: 60.,
                cpu,
                peak_cpu: (cpu * 1.1).min(100.),
                memory: MEMORY * (0.58 + cpu / 800.),
                peak_memory: MEMORY * (0.6 + cpu / 800.),
                gpu: Some(8. + cpu / 3.),
                peak_gpu: Some(12. + cpu / 2.5),
                gpu_seconds: Some(60.),
                temperature: Some(44. + cpu * 0.42),
                peak_temperature: Some(47. + cpu * 0.44),
                temperature_seconds: Some(60.),
                io: IoHistory {
                    bytes: rates.map(|rate| Some(rate * 60.)),
                    peaks: rates.map(|rate| Some(rate * 2.5)),
                    seconds: [60.; 4],
                    free: Some(414_000_000_000.),
                    free_seconds: 60.,
                },
                processes: processes_of(
                    std::array::from_fn(|i| work[i] / sums[i]),
                    std::array::from_fn(|i| work[i] / tops[i]),
                ),
            }
        })
        .collect()
}

/// The last 90 seconds of the scene's busiest compiler.
fn trace(now: f64) -> VecDeque<(f64, f32)> {
    (0..90)
        .map(|i| {
            let rise = (i as f32 / 26.).min(1.);
            let dip = if (52..58).contains(&i) { 74. } else { 0. };
            let cpu = 28. + 150. * rise + ((i * 7) % 19) as f32 - dip;
            (now - 90. + f64::from(i), cpu)
        })
        .collect()
}

fn content() -> impl IntoElement {
    let shot = shot();
    let config = AppConfig {
        source: Source::Fixture { snapshot },
        support_dir: shot.folder.clone(),
        ..AppConfig::system()
    };
    let (model, events, settings) = AppModel::new(&config);
    model.edit_settings(|settings| settings.active = shot.palette);
    if shot.detail {
        let key = ProcessKey::from(&process(&SCENE[0]));
        model.traces.borrow_mut().insert(key, trace(format::now()));
        model.selected.set(Some(key));
    }
    refresh::start(&config, &model, events);
    refresh::start_settings_writer(config.support_dir.clone(), settings, &model);
    screen_with(&model, config)
}

#[component]
fn Pictures() -> impl IntoElement {
    app_window()
        .id("main")
        .title("gtop")
        .attributes(window_attributes())
        .on_close_press(|_| quit())
        .content(content)
}

fn main() -> impl std::process::Termination {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [view, palette, folder] = args.as_slice() else {
        panic!("usage: pictures <live|detail> <palette index> <empty folder>");
    };
    let now = format::now() as u64;
    let shot = SHOT.get_or_init(|| Shot {
        detail: view == "detail",
        palette: palette.parse().expect("a palette index"),
        folder: folder.into(),
        now,
    });
    // A store with no data of its own imports this file when it opens.
    let history = serde_json::json!({ "buckets": day(now) });
    std::fs::create_dir_all(&shot.folder).expect("the folder");
    std::fs::write(shot.folder.join("history.json"), history.to_string()).expect("the history");
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<Pictures>()),
        platform::AppOptions {
            title: "gtop".to_owned(),
            app_id: "dev.gtop.pictures".to_owned(),
            size: WINDOW_SIZE,
            data_dir: Some(shot.folder.join("nsh")),
            ..Default::default()
        },
    )
}

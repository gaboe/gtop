//! Draw the README pictures: the example `pictures` of gtop-nsh in a headless sway, one
//! window for each picture, with wtype for the keyboard and grim for the picture. Nothing shows on a screen.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::{ArgMatches, Command};
use xshell::{Shell, cmd};

use crate::{arg_value, package, positional_path};

/// The hidden task that sway starts for each picture.
pub const SHOOT: &str = "picture-shoot";

/// The local time the pictures show, in minutes after midnight: the scene's day is a
/// working day that ends at 09:00.
const SCENE_CLOCK: i64 = 9 * 60;

/// How long the window gets to open, read its history and draw its glow.
const SETTLE: Duration = Duration::from_secs(9);

struct Picture {
    name: &'static str,
    /// What the example shows: `live` or `detail`.
    view: &'static str,
    /// The palette's place in `gtop_model::palette::presets`.
    palette: &'static str,
    /// Whether the last 24 hours show.
    day: bool,
}

const fn picture(name: &'static str, view: &'static str, palette: &'static str) -> Picture {
    Picture {
        name,
        view,
        palette,
        day: false,
    }
}

const PICTURES: [Picture; 6] = [
    picture("detail", "detail", "0"),
    picture("live", "live", "0"),
    Picture {
        day: true,
        ..picture("history24h", "live", "0")
    },
    picture("ice", "detail", "1"),
    picture("phosphor", "detail", "2"),
    picture("aluminium", "detail", "4"),
];

/// The arguments of the hidden task: the example, the picture's name and its file.
pub struct ShootArgs {
    example: PathBuf,
    name: PathBuf,
    output: PathBuf,
}

impl ShootArgs {
    pub fn command() -> Command {
        Command::new(SHOOT)
            .hide(true)
            .arg(positional_path("example", "EXAMPLE", "The built example"))
            .arg(positional_path("name", "NAME", "The picture's name"))
            .arg(positional_path("output", "OUTPUT", "The PNG to write"))
    }

    pub fn from_matches(matches: &ArgMatches) -> Self {
        Self {
            example: arg_value(matches, "example"),
            name: arg_value(matches, "name"),
            output: arg_value(matches, "output"),
        }
    }
}

/// A `TZ` in which the moment `unix_seconds` reads [`SCENE_CLOCK`].
fn scene_time_zone(unix_seconds: u64) -> String {
    let utc = (unix_seconds / 60 % 1440) as i64;
    // POSIX counts the offset west of Greenwich, at most half a day either way here.
    let west = (utc - SCENE_CLOCK + 720).rem_euclid(1440) - 720;
    let sign = if west < 0 { "-" } else { "" };
    format!("SCN{sign}{}:{:02}", west.abs() / 60, west.abs() % 60)
}

pub fn run(root: &Path) -> Result<ExitCode> {
    if !cfg!(target_os = "linux") {
        bail!("pictures needs the headless sway of a Linux system: run it there");
    }
    let shell = Shell::new()?;
    shell.change_dir(root);
    let built = cmd!(
        shell,
        "cargo build --release --locked -p gtop-nsh --example pictures --message-format json-render-diagnostics"
    )
    .read()
    .context("building the example failed")?;
    let example = built
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|message| Some(PathBuf::from(message["executable"].as_str()?)))
        .context("cargo named no example")?;
    let bundle = package::build_bundle(root)?;
    let task = env::current_exe()?;
    let work = tempfile::tempdir()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let zone = scene_time_zone(now);
    for picture in &PICTURES {
        let output = root.join(format!("docs/screenshots/{}.png", picture.name));
        let drawn = work.path().join(format!("{}.png", picture.name));
        let config = work.path().join("sway.conf");
        let name = picture.name;
        fs::write(
            &config,
            format!(
                "output HEADLESS-1 resolution 2960x1920 scale 2\ndefault_border none\nseat * hide_cursor 1\nexec '{}' {SHOOT} '{}' {name} '{}'\n",
                task.display(),
                example.display(),
                drawn.display(),
            ),
        )?;
        cmd!(shell, "timeout 60 sway -c {config}")
            .quiet()
            .ignore_stderr()
            .env("WLR_BACKENDS", "headless")
            .env("WLR_LIBINPUT_NO_DEVICES", "1")
            .env("TZ", &zone)
            .env("GTOP_NSH_BUNDLE_DIR", &bundle)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env_remove("SWAYSOCK")
            .run()
            .with_context(|| format!("sway failed for {name}"))?;
        fs::copy(&drawn, &output).with_context(|| format!("{name} was not drawn"))?;
        println!("{}", output.display());
    }
    Ok(ExitCode::SUCCESS)
}

/// Runs inside sway: opens the window, saves the picture and ends sway.
pub fn shoot(args: &ShootArgs) -> Result<ExitCode> {
    let shell = Shell::new()?;
    let saved = draw(&shell, args);
    cmd!(shell, "swaymsg exit").quiet().ignore_status().run()?;
    saved.map(|()| ExitCode::SUCCESS)
}

fn draw(shell: &Shell, args: &ShootArgs) -> Result<()> {
    let picture = PICTURES
        .iter()
        .find(|picture| Path::new(picture.name) == args.name)
        .context("no picture has that name")?;
    let folder = tempfile::tempdir()?;
    let arguments: [OsString; 3] = [
        picture.view.into(),
        picture.palette.into(),
        folder.path().into(),
    ];
    let mut window = std::process::Command::new(&args.example)
        .args(arguments)
        .spawn()
        .context("starting the example")?;
    thread::sleep(SETTLE);
    let output = &args.output;
    let saved = (|| {
        if picture.day {
            // The window hears a new keyboard only after a moment.
            cmd!(shell, "wtype -s 700 -k 2 -s 300").run()?;
            thread::sleep(Duration::from_secs(3));
        }
        cmd!(shell, "grim {output}").run()
    })();
    window.kill()?;
    window.wait()?;
    Ok(saved?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_time_zone_reads_nine_o_clock() {
        // Unix time 0 is midnight UTC, so the zone lies nine hours east.
        assert_eq!(scene_time_zone(0), "SCN-9:00");
        assert_eq!(scene_time_zone(9 * 3600), "SCN0:00");
        assert_eq!(scene_time_zone(15 * 3600 + 59 * 60), "SCN6:59");
        assert_eq!(scene_time_zone(23 * 3600), "SCN-10:00");
    }
}

//! Build an archive of the NSH app for Linux and print its path. Its folders match
//! `/usr/local` and `~/.local`, so unpacking it there installs the app.

use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use xshell::{Shell, cmd};

use crate::package;

/// The app id of the window; the desktop finds the icon by it.
const APP_ID: &str = "dev.gtop.nsh";

pub fn run(root: &Path) -> Result<ExitCode> {
    if !cfg!(target_os = "linux") {
        bail!("package-linux builds with the GTK of a Linux system: run it there");
    }
    let tsx = package::build_bundle(root)?;
    let executable = package::build_app(root)?;
    let name = format!("gtop-linux-{}", env::consts::ARCH);
    let folder = package::fresh_dir(root, &name)?;
    for (from, to) in [
        (executable.as_path(), "bin/gtop".to_owned()),
        (
            &root.join("assets/linux/gtop.desktop"),
            format!("share/applications/{APP_ID}.desktop"),
        ),
        (
            &root.join("assets/linux/icon-256.png"),
            format!("share/icons/hicolor/256x256/apps/{APP_ID}.png"),
        ),
    ] {
        let to = folder.join(to);
        fs::create_dir_all(to.parent().context("a package file has a folder")?)?;
        fs::copy(from, &to).with_context(|| format!("copying {}", from.display()))?;
    }
    package::copy_licenses(root, &folder.join("share/doc/gtop"))?;
    package::copy_bundle(&tsx, &folder.join("lib/gtop/nsh"))?;

    let output = folder.parent().context("the package has a parent folder")?;
    let archive = output.join(format!("{name}.tar.gz"));
    let shell = Shell::new()?;
    shell.change_dir(&folder);
    // Files only: an entry for a folder would change the mode of one that exists.
    let files = cmd!(shell, "find bin lib share -type f").quiet().read()?;
    let files = files.lines();
    cmd!(shell, "tar --owner=0 --group=0 -czf {archive} {files...}")
        .quiet()
        .run()
        .context("tar failed")?;
    println!("{}", archive.display());
    Ok(ExitCode::SUCCESS)
}

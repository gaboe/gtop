//! Build gtop.app for macOS from the NSH app (`gtop-nsh`), sign it ad hoc, and
//! print its path. The bundle, its id and its executable are named `gtop`.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use xshell::{Shell, cmd};

use crate::package;

pub fn run(root: &Path) -> Result<ExitCode> {
    let tsx = package::build_bundle(root)?;
    let executable = package::build_app(root)?;
    let bundle = package::fresh_dir(root, "gtop.app")?;
    let macos = bundle.join("Contents/MacOS");
    fs::create_dir_all(&macos)?;
    fs::copy(&executable, macos.join("gtop.new")).context("copying the app executable")?;
    fs::rename(macos.join("gtop.new"), macos.join("gtop"))?;
    fs::copy(
        root.join("assets/Info.plist"),
        bundle.join("Contents/Info.plist"),
    )?;
    package::copy_licenses(root, &bundle.join("Contents/Resources/licenses"))?;
    package::copy_bundle(&tsx, &bundle.join("Contents/Resources/nsh"))?;
    fs::copy(
        root.join("assets/icon.icns"),
        bundle.join("Contents/Resources/icon.icns"),
    )?;

    let shell = Shell::new()?;
    cmd!(shell, "codesign --force --deep --sign - {bundle}")
        .quiet()
        .run()
        .context("codesign --sign failed")?;
    cmd!(shell, "codesign --verify --deep --strict {bundle}")
        .quiet()
        .run()
        .context("codesign --verify failed")?;
    println!("{}", bundle.display());
    Ok(ExitCode::SUCCESS)
}

//! The disk explorer's control shelf model: which disclosure is open and the
//! rows of each menu. The view draws it.

use crate::{
    disk_scan::{self, Folder, ScanState},
    disk_session::*,
    model::bytes,
};
use gtop_disk::exploration::Mode;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Disclosure {
    Source,
    View,
    Help,
}

#[derive(Default)]
pub struct Controls {
    pub disclosure: Option<Disclosure>,
    pub menu_index: usize,
    pub choose_requested: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Command {
    Key(&'static str),
    Mode(Mode),
    Hidden,
    Apparent,
    Home,
    Volume,
    Choose,
    Menu(Disclosure),
}

pub fn menu_rows(menu: Disclosure, disk: &DiskSession) -> Vec<(String, Command)> {
    match menu {
        Disclosure::Source => vec![
            ("Home".into(), Command::Home),
            ("Data volume".into(), Command::Volume),
            ("Choose folder…".into(), Command::Choose),
        ],
        Disclosure::View => vec![
            (
                format!("Fewer levels    [    depth {}", disk.map.draw_depth()),
                Command::Key("["),
            ),
            ("More levels     ]".into(), Command::Key("]")),
            ("Zoom in         +".into(), Command::Key("+")),
            ("Zoom out        −".into(), Command::Key("-")),
            ("Reset zoom      0".into(), Command::Key("0")),
            (
                format!(
                    "Hidden files    {} · rescans",
                    if disk.options.include_hidden {
                        "on"
                    } else {
                        "off"
                    }
                ),
                Command::Hidden,
            ),
            (
                format!(
                    "Apparent size   {} · rescans",
                    if disk.options.apparent_size {
                        "on"
                    } else {
                        "off"
                    }
                ),
                Command::Apparent,
            ),
        ],
        Disclosure::Help => Vec::new(),
    }
}

impl DiskSession {
    pub fn take_choose_folder(&mut self) -> bool {
        std::mem::take(&mut self.map.controls.choose_requested)
    }

    pub fn scan_shelf_status(&self) -> String {
        let label = scan_shelf_label(
            self.session.as_ref().map(|session| &session.activity),
            self.session
                .as_ref()
                .and_then(|session| session.outcome.as_ref()),
            self.folder.as_ref(),
            self.map.previous_result,
        );
        format!(
            "{} · {} observed · {} unreadable",
            label,
            bytes(self.scan_bytes.unwrap_or(0)),
            self.folder.as_ref().map_or(0, |folder| folder.errors)
        )
    }

    pub fn controls_key(&mut self, key: &str) -> bool {
        let toggle = match key {
            "s" => Some(Disclosure::Source),
            "v" => Some(Disclosure::View),
            "?" => Some(Disclosure::Help),
            _ => None,
        };
        if let Some(menu) = toggle {
            self.toggle_controls_menu(menu);
            return true;
        }
        let Some(menu) = self.map.controls.disclosure else {
            return false;
        };
        let rows = menu_rows(menu, self);
        let controls = &mut self.map.controls;
        match key {
            "escape" => controls.disclosure = None,
            "down" | "j" | "tab" => {
                controls.menu_index = (controls.menu_index + 1).min(rows.len().saturating_sub(1))
            }
            "up" | "k" | "shift-tab" => controls.menu_index = controls.menu_index.saturating_sub(1),
            "enter" => {
                if let Some((_, command)) = rows.get(controls.menu_index) {
                    self.run_controls_command(*command);
                }
            }
            _ => {}
        }
        true
    }

    pub fn toggle_controls_menu(&mut self, menu: Disclosure) {
        self.invalidate_proposal();
        self.map.leave_findings_navigation();
        let controls = &mut self.map.controls;
        controls.disclosure = if controls.disclosure == Some(menu) {
            None
        } else {
            Some(menu)
        };
        controls.menu_index = 0;
        self.map.siblings = None;
    }

    pub fn run_controls_command(&mut self, command: Command) {
        self.invalidate_proposal();
        if !matches!(command, Command::Menu(_)) {
            self.map.controls.disclosure = None;
            self.map.siblings = None;
        }
        match command {
            Command::Key(key) => match key {
                "d" => self.close(),
                "backspace" => self.up(),
                "c" => self.cancel.store(true, Ordering::Relaxed),
                "r" => self.start_over(),
                _ => {
                    self.map_command(key);
                }
            },
            Command::Mode(mode) => self.set_map_mode(mode),
            Command::Hidden => self.change_scan_option(true),
            Command::Apparent => self.change_scan_option(false),
            Command::Home => self.start(self.home.clone(), false),
            Command::Volume => self.start(disk_scan::system_root(), false),
            Command::Menu(menu) => {
                self.toggle_controls_menu(menu);
                return;
            }
            Command::Choose => self.map.controls.choose_requested = true,
        }
        self.map.controls.disclosure = None;
    }
}

pub fn scan_shelf_label(
    activity: Option<&ScanActivity>,
    outcome: Option<&ScanState>,
    folder: Option<&Folder>,
    previous_result: bool,
) -> &'static str {
    if activity == Some(&ScanActivity::Running) {
        return "Scanning · partial sizes";
    }
    let state = if activity == Some(&ScanActivity::Interrupted) {
        folder.map(|folder| &folder.state).or(outcome)
    } else {
        outcome.or_else(|| folder.map(|folder| &folder.state))
    };
    match state {
        Some(ScanState::Complete)
            if !previous_result
                && folder.is_some_and(|folder| {
                    folder.errors > 0
                        || folder.hierarchy.as_ref().is_some_and(|root| !root.complete)
                }) =>
        {
            "Partial · partial sizes"
        }
        Some(ScanState::Complete) => "Complete",
        Some(ScanState::Cancelled) => "Cancelled · partial sizes",
        Some(ScanState::Failed(_)) => "Failed · partial sizes",
        _ => "Scanning · partial sizes",
    }
}

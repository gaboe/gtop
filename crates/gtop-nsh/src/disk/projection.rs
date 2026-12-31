//! What `ui/Disk*.tsx` reads and does. Each read is one memo, compared by value, and
//! `null` while the explorer is closed, when it computes nothing. No tile, row, hover,
//! wheel delta or list count crosses.

use super::*;
use crate::{
    palette_panel::format_hex,
    tsx::{self, DiskPart},
};

const RESTORE: &str = if cfg!(target_os = "macos") {
    "Finder Put Back is unavailable for items gtop moves to Trash. To restore this item, move it \
     from Trash to its original folder."
} else {
    "To restore this item, use the Trash of your file manager."
};

/// The buttons and menu rows of the explorer: their test ids and what each does.
const COMMANDS: [(&str, Command); 22] = [
    ("controls-top", Command::Key("d")),
    ("controls-source", Command::Menu(Disclosure::Source)),
    ("disk-cancel", Command::Key("c")),
    ("disk-rescan", Command::Key("r")),
    ("map-back", Command::Key("b")),
    ("map-forward", Command::Key("f")),
    ("controls-up", Command::Key("backspace")),
    ("map-mode-0", Command::Mode(Mode::Size)),
    ("map-mode-1", Command::Mode(Mode::Files)),
    ("map-mode-2", Command::Mode(Mode::Age)),
    ("controls-view", Command::Menu(Disclosure::View)),
    ("controls-help", Command::Menu(Disclosure::Help)),
    ("disk-home", Command::Home),
    ("disk-system", Command::Volume),
    ("map-choose-folder", Command::Choose),
    ("map-hidden", Command::Hidden),
    ("map-apparent", Command::Apparent),
    ("map-depth-less", Command::Key("[")),
    ("map-depth-more", Command::Key("]")),
    ("map-zoom-in", Command::Key("+")),
    ("map-zoom-out", Command::Key("-")),
    ("map-reset", Command::Key("0")),
];

fn command_of(id: &str) -> Option<Command> {
    COMMANDS
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, command)| *command)
}

fn id_of(command: Command) -> &'static str {
    COMMANDS
        .iter()
        .find(|(_, known)| *known == command)
        .map_or("map-command", |(id, _)| id)
}

/// The scan shelf. It also holds the two colors of the explorer that the frame's view
/// does not have.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ShelfView {
    pub root: String,
    pub status: String,
    pub scanning: bool,
    /// The map shows the result of the scan before the running one.
    pub previous: bool,
    /// Under a hovered button.
    pub plate2: String,
    pub hot: String,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Crumb {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct NavigationView {
    pub crumbs: Vec<Crumb>,
    /// A sibling menu is open.
    pub siblings: bool,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct KindLegend {
    pub label: String,
    pub color: String,
}

/// The map column: its mode, its two lines of text and its legend.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MapView {
    /// The id of the chosen mode's button.
    pub mode: String,
    pub hint: String,
    /// What the filter matched; empty without a filter.
    pub matched: String,
    pub kinds: Vec<KindLegend>,
    /// Behind the chosen mode and the chosen menu row.
    pub selection: String,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MenuRow {
    pub id: String,
    pub label: String,
    pub chosen: bool,
}

/// The open menu.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DisclosureView {
    /// `source`, `view` or `help`.
    pub menu: String,
    pub title: String,
    pub rows: Vec<MenuRow>,
    pub footer: String,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SelectedNode {
    pub path: String,
    pub name: String,
    pub figure: String,
    pub bytes: String,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct VolumeView {
    pub identity: String,
    pub free: String,
    pub space: String,
}

/// The inspector panel: the selection (a node, the count of a grouped tail or
/// neither), the volume and the status line.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct InspectorView {
    pub width: f64,
    /// The scan has a hierarchy; else the folder's own rows show.
    pub hierarchy: bool,
    pub node: Option<SelectedNode>,
    pub others: Option<u32>,
    pub details: Vec<String>,
    pub volume: VolumeView,
    pub status: String,
}

/// The move to Trash that waits for its answer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct QuestionView {
    /// Names the question for its answer.
    pub proposal: String,
    pub message: String,
    /// The text of the answer that destroys.
    pub on_led: String,
}

fn shelf(ex: &Explorer, tokens: Tokens) -> Option<ShelfView> {
    ex.read(|disk| ShelfView {
        root: disk
            .session
            .as_ref()
            .map_or(&disk.home, |session| &session.root)
            .display()
            .to_string(),
        status: disk.scan_shelf_status(),
        scanning: disk
            .session
            .as_ref()
            .is_some_and(|session| session.activity == ScanActivity::Running),
        previous: disk.map.previous_result,
        plate2: format_hex(tokens.plate2),
        hot: format_hex(tokens.base.hot),
    })
}

/// The folders from the scan root to the shown one.
fn crumbs(disk: &DiskSession) -> Vec<(String, PathBuf)> {
    let Some(folder) = disk.folder.as_ref() else {
        return Vec::new();
    };
    let mut ancestors: Vec<_> = folder
        .path
        .ancestors()
        .take_while(|path| path.starts_with(&folder.root))
        .collect();
    ancestors.reverse();
    ancestors
        .into_iter()
        .map(|path| {
            let label = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            (label, path.to_path_buf())
        })
        .collect()
}

fn navigation(ex: &Explorer, _: Tokens) -> Option<NavigationView> {
    ex.read(|disk| NavigationView {
        crumbs: crumbs(disk)
            .into_iter()
            .map(|(label, path)| Crumb {
                label,
                path: path.display().to_string(),
            })
            .collect(),
        siblings: disk.map.siblings.is_some(),
    })
}

fn map(ex: &Explorer, tokens: Tokens) -> Option<MapView> {
    ex.read(|disk| {
        let hint = match disk.map.mode {
            Mode::Files => "Area = file count · empty entries stay in the list",
            Mode::Age => "Area = space · colour = newest write · directory strips show kind",
            Mode::Size if disk.options.apparent_size => {
                "Area = apparent size · unknown space has no area"
            }
            Mode::Size => "Area = allocated space · unknown space has no area",
        };
        let matched = disk
            .folder
            .as_ref()
            .and_then(|folder| folder.hierarchy.as_ref())
            .and_then(|root| disk.map.matches(root))
            .map(|found| {
                format!(
                    "{} matched bytes · {} scan bytes{}",
                    found.bytes,
                    disk.scan_bytes.unwrap_or(0),
                    if disk.map.filtering {
                        " · Enter applies"
                    } else {
                        ""
                    }
                )
            });
        MapView {
            mode: id_of(Command::Mode(disk.map.mode)).to_owned(),
            hint: hint.to_owned(),
            matched: matched.unwrap_or_default(),
            kinds: Category::ALL
                .into_iter()
                .map(|kind| KindLegend {
                    label: kind.label().to_owned(),
                    color: format_hex(kind_style(&tokens, kind, 0).strip),
                })
                .collect(),
            selection: format_hex(tokens.selection),
        }
    })
}

fn disclosure(ex: &Explorer, _: Tokens) -> Option<DisclosureView> {
    ex.read(|disk| {
        let menu = disk.map.controls.disclosure?;
        let (name, title) = match menu {
            Disclosure::Source => ("source", "SCAN LOCATION"),
            Disclosure::View => ("view", "VIEW OPTIONS"),
            Disclosure::Help => ("help", "KEYBOARD"),
        };
        Some(DisclosureView {
            menu: name.to_owned(),
            title: title.to_owned(),
            rows: menu_rows(menu, disk)
                .into_iter()
                .enumerate()
                .map(|(position, (label, command))| MenuRow {
                    id: id_of(command).to_owned(),
                    label,
                    chosen: position == disk.map.controls.menu_index,
                })
                .collect(),
            footer: if menu == Disclosure::Help {
                "Esc closes keyboard help"
            } else {
                "↑ ↓ choose · Enter apply · Esc close"
            }
            .to_owned(),
        })
    })
    .flatten()
}

fn volume(disk: &DiskSession) -> VolumeView {
    let volume = disk.volume.as_ref();
    let space = volume.and_then(|volume| volume.space);
    VolumeView {
        identity: volume
            .map_or("Unknown", |volume| volume.identity_label())
            .to_string(),
        free: space.map_or_else(
            || "Unknown".to_string(),
            |space| format!("{} free", bytes(space.available)),
        ),
        space: space.map_or_else(
            || "Used Unknown · Total Unknown".to_string(),
            |space| {
                format!(
                    "{} used · {} total",
                    bytes(space.used()),
                    bytes(space.total)
                )
            },
        ),
    }
}

fn inspector(ex: &Explorer, width: f32) -> Option<InspectorView> {
    ex.read(|disk| InspectorView {
        width: width.into(),
        hierarchy: disk
            .folder
            .as_ref()
            .is_some_and(|folder| folder.hierarchy.is_some()),
        node: disk.map_row().map(|row| SelectedNode {
            path: row.path.display().to_string(),
            name: row
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            figure: bytes(row.allocated),
            bytes: format!("{} bytes", row.allocated),
        }),
        others: match &disk.map.selected {
            Some(TileKind::Others { count, .. }) => Some(*count as u32),
            _ => None,
        },
        details: disk.selection_details(),
        volume: volume(disk),
        status: disk.status.clone(),
    })
}

fn question(ex: &Explorer, tokens: Tokens) -> Option<QuestionView> {
    ex.read(|disk| {
        disk.confirmation.as_ref().map(|confirmation| QuestionView {
            proposal: disk.proposal_id.to_string(),
            message: format!(
                "Move {} to Trash? Scanned size {}. Allocated size is a past observation. \
                 Incomplete folders may contain more. Trash retains disk space. {RESTORE}",
                confirmation.path.display(),
                bytes(confirmation.allocated)
            ),
            on_led: format_hex(tokens.on_led),
        })
    })
    .flatten()
}

/// The memo of one read of the explorer: `project` while it is open.
fn memo<T: Clone + PartialEq + 'static>(
    part: DiskPart,
    project: fn(&Explorer, Tokens) -> Option<T>,
) -> Memo<Option<T>> {
    tsx::disk_memo(part, move |tokens| {
        let explorer = explorer();
        if !explorer.is_open() {
            return None;
        }
        project(&explorer, tokens.get())
    })
}

/// Enters the folder of the crumb at `index`, if it still is `path`.
fn crumb_at(ex: &Explorer, index: u32, path: &str) -> Option<PathBuf> {
    untracked(|| ex.read(crumbs))?
        .into_iter()
        .nth(index as usize)
        .map(|(_, crumb)| crumb)
        .filter(|crumb| crumb.display().to_string() == path)
}

/// The values and actions of the disk explorer.
#[module]
pub struct Disk;

#[module]
impl Disk {
    /// The scan shelf.
    pub fn shelf(_cx: &mut ModuleCx) -> Memo<Option<ShelfView>> {
        memo(DiskPart::Shelf, shelf)
    }

    /// The breadcrumbs.
    pub fn navigation(_cx: &mut ModuleCx) -> Memo<Option<NavigationView>> {
        memo(DiskPart::Navigation, navigation)
    }

    /// The map's mode, lines and legend.
    pub fn map(_cx: &mut ModuleCx) -> Memo<Option<MapView>> {
        memo(DiskPart::Map, map)
    }

    /// The open menu; null without one.
    pub fn disclosure(_cx: &mut ModuleCx) -> Memo<Option<DisclosureView>> {
        memo(DiskPart::Disclosure, disclosure)
    }

    /// The inspector panel.
    pub fn inspector(_cx: &mut ModuleCx) -> Memo<Option<InspectorView>> {
        tsx::disk_memo(DiskPart::Inspector, |_| {
            let explorer = explorer();
            if !explorer.is_open() {
                return None;
            }
            let width = tsx::inspector_width(explorer.0.window.get());
            inspector(&explorer, width)
        })
    }

    /// The Trash question; null without one.
    pub fn question(_cx: &mut ModuleCx) -> Memo<Option<QuestionView>> {
        memo(DiskPart::Question, question)
    }

    /// Does what the button or menu row `id` does.
    pub fn command(id: String, _cx: &mut ModuleCx) {
        if let Some(command) = command_of(&id) {
            explorer().command(command);
        }
    }

    /// Draws the map by the mode of the button `id`.
    pub fn set_mode(id: String, _cx: &mut ModuleCx) {
        if let Some(command @ Command::Mode(_)) = command_of(&id) {
            explorer().command(command);
        }
    }

    /// Opens the folder of a crumb, if the crumb at `index` still has `path`.
    pub fn enter_crumb(index: u32, path: String, _cx: &mut ModuleCx) {
        let explorer = explorer();
        if let Some(path) = crumb_at(&explorer, index, &path) {
            explorer.act(|disk| disk.enter(path));
        }
    }

    /// Opens or closes the sibling menu of a crumb, under the same rule.
    pub fn toggle_siblings(index: u32, path: String, _cx: &mut ModuleCx) {
        let explorer = explorer();
        if let Some(path) = crumb_at(&explorer, index, &path) {
            explorer.act(|disk| disk.toggle_siblings(&path));
        }
    }

    /// Asks to move the selected row to Trash, if it still is `path`.
    pub fn request_trash(path: String, _cx: &mut ModuleCx) {
        explorer().act(|disk| {
            if let Some(row) = disk.map_row()
                && row.path.display().to_string() == path
            {
                disk.request_trash(&row);
            }
        });
    }

    /// Answers the question `proposal`; nothing when another one waits, or none.
    pub fn answer_trash(proposal: String, yes: bool, _cx: &mut ModuleCx) {
        let Ok(proposal) = proposal.parse::<u64>() else {
            return;
        };
        let explorer = explorer();
        let waits = untracked(|| {
            explorer.read(|disk| disk.confirmation.is_some() && disk.proposal_id == proposal)
        });
        if waits != Some(true) {
            return;
        }
        explorer.act(|disk| {
            if yes {
                disk.confirm(proposal);
            } else {
                disk.confirmation = None;
            }
        });
    }
}

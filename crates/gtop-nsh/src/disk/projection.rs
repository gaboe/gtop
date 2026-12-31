//! What `ui/Disk*.tsx` reads and does. Each read is one memo, compared by value, and
//! `null` while the explorer is closed, when it computes nothing. No tile, row, hover,
//! wheel delta or list count crosses.

use std::{fmt::Write as _, path::Path};

use super::*;
use crate::{
    palette_panel::format_hex,
    tsx::{self, DiskPart, Sent},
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
    /// Names the folder for a press: see [`path_key`].
    pub key: String,
    /// Its sibling menu would have rows: without them there is no arrow.
    pub menu: bool,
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

/// The map column: its mode and its two lines of text.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MapView {
    /// The id of the chosen mode's button.
    pub mode: String,
    pub hint: String,
    /// What the filter matched; empty without a filter.
    pub matched: String,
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
    /// Names the item for a press: see [`path_key`].
    pub key: String,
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
    pub node: Option<SelectedNode>,
    pub others: Option<u32>,
    pub details: Vec<String>,
    /// `None` while the scan has no hierarchy: the folder's own rows show then.
    pub volume: Option<VolumeView>,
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

/// A path as a press carries it: every byte of it, because two names that show
/// the same text can be two folders.
fn path_key(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut key = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        key.push(char::from(HEX[usize::from(byte >> 4)]));
        key.push(char::from(HEX[usize::from(byte & 15)]));
    }
    key
}

impl Explorer {
    /// [`path_key`] of a path a read shows, made once for each path: a scan step
    /// computes it again for none.
    fn key_of(&self, path: &Path) -> String {
        let mut keys = self.0.keys.borrow_mut();
        if let Some(key) = keys.get(path) {
            return key.clone();
        }
        // The folders and items of a long session; the shown ones are made again.
        if keys.len() >= 512 {
            keys.clear();
        }
        keys.entry(path.to_path_buf())
            .or_insert_with(|| path_key(path))
            .clone()
    }
}

/// What the Trash question says. A path that is not text says so after the fixed
/// end of the question, where no valid path can put words, so the two never read
/// the same.
fn trash_message(path: &[u8], allocated: u64) -> String {
    let note = if std::str::from_utf8(path).is_ok() {
        ""
    } else {
        " Its name has bytes that are no text: each shows as \\xNN, and a backslash as \\\\."
    };
    format!(
        "Move {} to Trash? Scanned size {}. Allocated size is a past observation. Incomplete \
         folders may contain more. Trash retains disk space. {RESTORE}{note}",
        shown_path(path),
        bytes(allocated)
    )
}

/// A path as a question names it. A valid one is shown as it is. In another each
/// byte that is no text shows as `\xNN` and a backslash is doubled, so two such
/// names do not look the same.
fn shown_path(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut shown = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '\\' {
                shown.push('\\');
            }
            shown.push(c);
        }
        for byte in chunk.invalid() {
            // Writing to a string cannot fail.
            let _ = write!(shown, "\\x{byte:02x}");
        }
    }
    shown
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
                key: ex.key_of(&path),
                menu: !disk.map_siblings(&path).is_empty(),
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
            selection: format_hex(tokens.selection),
        }
    })
}

/// The kinds of the map with their colors: they change only with the palette.
fn legend(_: &Explorer, tokens: Tokens) -> Option<Vec<KindLegend>> {
    let kinds = Category::ALL.into_iter().map(|kind| KindLegend {
        label: kind.label().to_owned(),
        color: format_hex(kind_style(&tokens, kind, 0).strip),
    });
    Some(kinds.collect())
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
        node: disk.map_row().map(|row| SelectedNode {
            path: row.path.display().to_string(),
            key: ex.key_of(&row.path),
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
        volume: disk
            .folder
            .as_ref()
            .is_some_and(|folder| folder.hierarchy.is_some())
            .then(|| volume(disk)),
        status: disk.status.clone(),
    })
}

fn question(ex: &Explorer, tokens: Tokens) -> Option<QuestionView> {
    ex.read(|disk| {
        disk.confirmation.as_ref().map(|confirmation| QuestionView {
            proposal: disk.proposal_id.to_string(),
            message: trash_message(
                confirmation.path.as_os_str().as_encoded_bytes(),
                confirmation.allocated,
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
) -> Memo<Sent<T>> {
    tsx::disk_memo(part, move |tokens| {
        let explorer = explorer();
        if !explorer.is_open() {
            return None;
        }
        project(&explorer, tokens.get())
    })
}

/// The explorer while it is open: a closed one takes no order.
fn open_explorer() -> Option<Explorer> {
    let explorer = explorer();
    untracked(|| explorer.is_open()).then_some(explorer)
}

/// The folder of the crumb at `index`, if `key` still names it.
fn crumb_at(ex: &Explorer, index: u32, key: &str) -> Option<PathBuf> {
    untracked(|| ex.read(crumbs))?
        .into_iter()
        .nth(index as usize)
        .map(|(_, crumb)| crumb)
        .filter(|crumb| path_key(crumb) == key)
}

/// The values and actions of the disk explorer.
#[module]
pub struct Disk;

#[module]
impl Disk {
    /// The scan shelf.
    pub fn shelf(_cx: &mut ModuleCx) -> Memo<Sent<ShelfView>> {
        memo(DiskPart::Shelf, shelf)
    }

    /// The breadcrumbs.
    pub fn navigation(_cx: &mut ModuleCx) -> Memo<Sent<NavigationView>> {
        memo(DiskPart::Navigation, navigation)
    }

    /// The map's mode and lines.
    pub fn map(_cx: &mut ModuleCx) -> Memo<Sent<MapView>> {
        memo(DiskPart::Map, map)
    }

    /// The kinds of the map and their colors.
    pub fn legend(_cx: &mut ModuleCx) -> Memo<Sent<Vec<KindLegend>>> {
        memo(DiskPart::Legend, legend)
    }

    /// The open menu; null without one.
    pub fn disclosure(_cx: &mut ModuleCx) -> Memo<Sent<DisclosureView>> {
        memo(DiskPart::Disclosure, disclosure)
    }

    /// The inspector panel.
    pub fn inspector(_cx: &mut ModuleCx) -> Memo<Sent<InspectorView>> {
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
    pub fn question(_cx: &mut ModuleCx) -> Memo<Sent<QuestionView>> {
        memo(DiskPart::Question, question)
    }

    /// Does what the button or menu row `id` does.
    pub fn command(id: String, _cx: &mut ModuleCx) {
        if let (Some(explorer), Some(command)) = (open_explorer(), command_of(&id)) {
            explorer.command(command);
        }
    }

    /// Draws the map by the mode of the button `id`.
    pub fn set_mode(id: String, _cx: &mut ModuleCx) {
        if let (Some(explorer), Some(command @ Command::Mode(_))) =
            (open_explorer(), command_of(&id))
        {
            explorer.command(command);
        }
    }

    /// Opens the folder of a crumb, if `key` still names the crumb at `index`.
    pub fn enter_crumb(index: u32, key: String, _cx: &mut ModuleCx) {
        let Some(explorer) = open_explorer() else {
            return;
        };
        if let Some(path) = crumb_at(&explorer, index, &key) {
            explorer.act(|disk| disk.enter(path));
        }
    }

    /// Opens or closes the sibling menu of a crumb, under the same rule.
    pub fn toggle_siblings(index: u32, key: String, _cx: &mut ModuleCx) {
        let Some(explorer) = open_explorer() else {
            return;
        };
        if let Some(path) = crumb_at(&explorer, index, &key) {
            explorer.act(|disk| disk.toggle_siblings(&path));
        }
    }

    /// Asks to move the selected row to Trash, if `key` still names it.
    pub fn request_trash(key: String, _cx: &mut ModuleCx) {
        let Some(explorer) = open_explorer() else {
            return;
        };
        explorer.act(|disk| {
            if let Some(row) = disk.map_row()
                && path_key(&row.path) == key
            {
                disk.request_trash(&row);
            }
        });
    }

    /// The strip of the proposal `proposal` is on screen: keys answer it now.
    pub fn question_drawn(proposal: String, _cx: &mut ModuleCx) {
        if let (Some(explorer), Ok(proposal)) = (open_explorer(), proposal.parse()) {
            explorer.question_drawn(proposal);
        }
    }

    /// Answers the question `proposal`; nothing when another one waits, or none.
    pub fn answer_trash(proposal: String, yes: bool, _cx: &mut ModuleCx) {
        let (Some(explorer), Ok(proposal)) = (open_explorer(), proposal.parse::<u64>()) else {
            return;
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_shows_the_bytes_of_a_path_that_are_no_text() {
        assert_eq!(shown_path("/tmp/čaj \\xff".as_bytes()), "/tmp/čaj \\xff");
        assert_eq!(shown_path(b"/tmp/tie\xff"), "/tmp/tie\\xff");
        assert_ne!(shown_path(b"/tmp/tie\xfe"), shown_path(b"/tmp/tie\xff"));
        assert_ne!(
            shown_path(b"/tmp/tie\xff\xfe"),
            shown_path(b"/tmp/tie\\xff\xfe")
        );
        // The byte and the four characters that stand for it.
        assert_ne!(
            trash_message(b"/tmp/tie\xff", 1),
            trash_message(br"/tmp/tie\xff", 1)
        );
        assert!(trash_message(b"/tmp/tie", 1).ends_with(RESTORE));
    }

    #[cfg(unix)]
    #[test]
    fn a_key_keeps_every_byte_of_a_path_that_shows_the_same_as_another() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let broken = Path::new(OsStr::from_bytes(b"/tmp/tie\xff"));
        let replaced = Path::new("/tmp/tie\u{fffd}");
        assert_eq!(broken.display().to_string(), replaced.display().to_string());
        assert_ne!(path_key(broken), path_key(replaced));
    }
}

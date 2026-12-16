//! DiskSession methods of the map: selection, navigation, filter and caches.

use super::*;

impl DiskSession {
    pub fn inspect_finding(&mut self, crumbs: Vec<usize>) {
        self.map.filter.clear();
        self.map.committed_filter.clear();
        self.map.applied = false;
        self.map.filtering = false;
        self.map.viewport = Viewport::default();
        self.map.depth = self.map.draw_depth().max(crumbs.len() as u32 + 1);
        self.map_select(TileKind::Node { crumbs });
    }
    pub fn map_filtering(&self) -> bool {
        self.map.filtering
    }
    /// The filter field changed: its text is the filter's. The field owns the typing, so
    /// no key reaches `map_controls_key` for it.
    pub fn set_map_filter(&mut self, text: &str) {
        self.map.finding_cursor = None;
        self.map.filter = text.to_owned();
    }
    /// The filter field lost the keyboard: its text stays, the keys go back to the map.
    pub fn leave_map_filter(&mut self) {
        self.map.filtering = false;
    }
    pub fn set_map_mode(&mut self, mode: Mode) {
        self.invalidate_proposal();
        self.map.mode = mode;
    }
    pub fn remember_map_root(&mut self, folder: &Folder) {
        if folder.path == folder.root {
            if let Some(root) = &folder.hierarchy {
                self.map.scan_root = Some((folder.root.clone(), root.clone()));
            }
        }
    }
    pub fn map_siblings(&self, path: &Path) -> Vec<PathBuf> {
        let Some((base, root)) = &self.map.scan_root else {
            return Vec::new();
        };
        let Some(parent) = path.parent().filter(|parent| parent.starts_with(base)) else {
            return Vec::new();
        };
        let Ok(relative) = parent.strip_prefix(base) else {
            return Vec::new();
        };
        let mut node = root.as_ref();
        for part in relative.components() {
            let Some(child) = node
                .children
                .iter()
                .find(|child| child.filesystem_name() == part.as_os_str())
            else {
                return Vec::new();
            };
            node = child;
        }
        node.children
            .iter()
            .filter(|child| child.is_dir() && !child.in_cloud && !child.skipped_volume)
            .map(|child| parent.join(child.filesystem_name()))
            .collect()
    }
    pub fn map_visit(&mut self, path: PathBuf) {
        self.map.history.visit(path);
    }
    pub fn release_map_keyboard(&mut self) {
        self.map.controls.disclosure = None;
        self.map.siblings = None;
        self.map.filtering = false;
        self.map.leave_findings_navigation();
    }

    // Filter text and Enter survive a pointer-opened disclosure. Esc dismisses
    // that disclosure first. All other contexts have exactly one key owner.
    pub fn keyboard_owner(&self, key: &str) -> KeyboardOwner {
        if self.confirmation.is_some() {
            KeyboardOwner::Confirmation
        } else if self.map.filtering && key != "escape" {
            KeyboardOwner::Filter
        } else if self.map.controls.disclosure.is_some() {
            KeyboardOwner::Disclosure
        } else if self.map.siblings.is_some() {
            KeyboardOwner::Siblings
        } else if self.map.filtering {
            KeyboardOwner::Filter
        } else if self.map.finding_cursor.is_some() {
            KeyboardOwner::Findings
        } else {
            KeyboardOwner::Map
        }
    }

    pub fn toggle_siblings(&mut self, path: &Path) {
        self.invalidate_proposal();
        self.map.controls.disclosure = None;
        self.map.filtering = false;
        self.map.leave_findings_navigation();
        self.map.sibling_index = 0;
        self.map.siblings = if self.map.siblings.as_deref() == Some(path) {
            None
        } else {
            Some(path.to_path_buf())
        };
    }

    pub fn map_controls_key(&mut self, owner: KeyboardOwner, key: &str) -> bool {
        match owner {
            KeyboardOwner::Confirmation => unreachable!("Disk::key owns cleanup confirmation"),
            KeyboardOwner::Disclosure => self.controls_key(key),
            KeyboardOwner::Filter => {
                self.map.finding_cursor = None;
                match key {
                    "escape" => {
                        self.map.filter.clear();
                        self.map.committed_filter.clear();
                        self.map.filtering = false;
                        self.map.applied = false;
                    }
                    "enter" => {
                        self.map.controls.disclosure = None;
                        self.map.filtering = false;
                        self.map.applied = true;
                        self.map.committed_filter = self.map.filter.clone();
                        *self.map.listing.borrow_mut() = None;
                    }
                    "backspace" => {
                        self.map.filter.pop();
                    }
                    "space" => self.map.filter.push(' '),
                    key if key.chars().count() == 1 => self.map.filter.push_str(key),
                    _ => {}
                }
                true
            }
            KeyboardOwner::Siblings => {
                if matches!(key, "s" | "v" | "?") {
                    return self.controls_key(key);
                }
                if key == "/" {
                    return self.map_command(key);
                }
                let path = self.map.siblings.clone().unwrap();
                let siblings = self.map_siblings(&path);
                match key {
                    "escape" => self.map.siblings = None,
                    "down" | "j" | "tab" | "up" | "k" | "shift-tab" => {
                        self.map.sibling_index = if matches!(key, "down" | "j" | "tab") {
                            (self.map.sibling_index + 1).min(siblings.len().saturating_sub(1))
                        } else {
                            self.map.sibling_index.saturating_sub(1)
                        };
                        self.map.sibling_scroll =
                            Some(ScrollIntent::Nearest(self.map.sibling_index));
                    }
                    "enter" => {
                        if let Some(path) = siblings.get(self.map.sibling_index) {
                            self.enter(path.clone());
                        }
                    }
                    _ => {}
                }
                true
            }
            KeyboardOwner::Findings
                if matches!(
                    key,
                    "up" | "k" | "down" | "j" | "tab" | "shift-tab" | "enter" | "escape"
                ) =>
            {
                self.map_key(key)
            }
            KeyboardOwner::Findings | KeyboardOwner::Map => {
                self.map.finding_cursor = None;
                self.controls_key(key) || self.map_command(key)
            }
        }
    }

    pub fn map_command(&mut self, key: &str) -> bool {
        match key {
            "/" => {
                self.invalidate_proposal();
                self.map.siblings = None;
                self.map.filtering = true;
            }
            "m" => self.set_map_mode(self.map.mode.next()),
            "[" | "]" => self.map.depth = draw_depth(self.map.draw_depth(), key == "]"),
            "0" => self.map.viewport = Viewport::default(),
            "+" | "=" | "-" => {
                let (width, height) = self.map.frame.borrow().size;
                self.map.viewport.zoom(
                    if key == "-" { 0.8 } else { 1.25 },
                    width / 2.,
                    height / 2.,
                );
            }
            "escape" => match escape(
                !self.map.filter.is_empty(),
                self.map.viewport,
                self.map.selected.is_some(),
            ) {
                Escape::Filter => {
                    self.map.filter.clear();
                    self.map.committed_filter.clear();
                    self.map.applied = false;
                }
                Escape::Viewport => self.map.viewport = Viewport::default(),
                Escape::Selection => {
                    self.map.selected = None;
                    self.map.pending_selection = None;
                    self.invalidate_proposal();
                }
                Escape::Close => return false,
            },
            "h" | "left" | "l" | "right" | "up" | "k" | "down" | "j"
                if !self.map.frame.borrow().tiles.is_empty() =>
            {
                use gtop_disk::exploration::{spatial_neighbor, Direction};
                let direction = match key {
                    "h" | "left" => Direction::Left,
                    "l" | "right" => Direction::Right,
                    "up" | "k" => Direction::Up,
                    _ => Direction::Down,
                };
                let target = spatial_neighbor(
                    &self.map.frame.borrow().tiles,
                    self.map.selected.as_ref(),
                    direction,
                );
                if let Some(kind) = target {
                    self.map_select(kind);
                }
            }
            "b" | "f" => self.map_travel(key == "f"),
            _ => return false,
        }
        true
    }

    pub fn map_travel(&mut self, forward: bool) {
        let previous = self.map.history.clone();
        let generation = self.generation();
        let navigation = self.navigation;
        if let Some(path) = self.map.history.travel(forward) {
            if self
                .session
                .as_ref()
                .is_some_and(|session| path.starts_with(&session.root))
            {
                self.browse(path, 0);
            } else {
                self.start(path, false);
            }
            if self.generation() == generation && self.navigation == navigation {
                self.map.history = previous;
            }
        }
    }

    pub fn change_scan_option(&mut self, hidden: bool) {
        let folder = self.folder.clone();
        let previous = self.options.clone();
        if hidden {
            self.options.include_hidden = !self.options.include_hidden;
        } else {
            self.options.apparent_size = !self.options.apparent_size;
        }
        let generation = self.generation();
        self.start_over();
        if self.generation() == generation {
            self.options = previous;
        } else {
            self.folder = folder.map(|mut folder| {
                folder.state = ScanState::Scanning;
                folder
            });
            self.map.previous_result = self
                .folder
                .as_ref()
                .is_some_and(|folder| folder.hierarchy.is_some());
            self.set_scan_status(
                self.generation(),
                if self.map.previous_result {
                    "Previous result is stale. Scanning with new options…"
                } else {
                    "Scanning with new options…"
                },
            );
        }
    }

    pub fn restore_map_selection(&mut self, folder: &Folder) {
        let previous = self.map.pending_selection.take().or_else(|| self.map_row());
        self.map.reset_navigation();
        if folder.state == ScanState::Scanning
            || self.session.as_ref().is_some_and(|session| {
                session.activity == crate::disk_session::ScanActivity::Interrupted
            })
        {
            self.map.pending_selection = previous.clone();
        }
        if let (Some(row), Some(root)) = (previous, folder.hierarchy.as_ref()) {
            let Ok(relative) = row.path.strip_prefix(&folder.path) else {
                return;
            };
            let mut node = root.as_ref();
            let mut crumbs = Vec::new();
            for component in relative.components() {
                let Some(index) = node
                    .children
                    .iter()
                    .position(|child| child.filesystem_name() == component.as_os_str())
                else {
                    return;
                };
                crumbs.push(index);
                node = &node.children[index];
            }
            if node.identity() == Some((row.identity.device, row.identity.inode)) {
                self.map.selected = Some(TileKind::Node { crumbs });
            }
        }
    }
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn select_map_entry_for_test(&mut self, index: usize) {
        let root = self.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
        let kind = self.map.entries(root)[index].kind.clone();
        self.map_select(kind);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn selected_map_entry_for_test(&self) -> usize {
        let root = self.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
        self.map
            .entries(root)
            .iter()
            .position(|entry| Some(&entry.kind) == self.map.selected.as_ref())
            .unwrap()
    }

    pub fn map_select(&mut self, kind: TileKind) {
        self.release_map_keyboard();
        self.invalidate_proposal();
        self.map.selected = Some(kind);
        self.map.pending_selection = None;
    }

    pub fn map_row(&self) -> Option<disk_scan::Row> {
        let folder = self.folder.as_ref()?;
        let root = folder.hierarchy.as_ref()?;
        let TileKind::Node { crumbs } = self.map.selected.as_ref()? else {
            return None;
        };
        let node = root.resolve(crumbs)?;
        let path = node_path(root, &folder.path, crumbs)?;
        let (device, inode) = node.identity().unwrap_or_default();
        Some(disk_scan::Row {
            path,
            identity: disk_scan::FileId { device, inode },
            directory: node.is_dir(),
            allocated: node.bytes,
            descendants: node
                .files
                .saturating_add(u64::from(node.dirs))
                .saturating_sub(u64::from(node.is_dir())),
            unreadable: node.unreadable,
            shared: node.shared,
            skipped_volume: node.skipped_volume,
            in_cloud: node.in_cloud,
            cleanable: None,
        })
    }

    pub fn map_key(&mut self, key: &str) -> bool {
        let Some(root) = self
            .folder
            .as_ref()
            .and_then(|folder| folder.hierarchy.clone())
        else {
            return false;
        };
        let findings = self
            .map
            .findings(&root, self.folder.as_ref().unwrap().observed);
        let locations = finding_locations(&findings);
        if key == "w" && !locations.is_empty() {
            self.invalidate_proposal();
            self.map.finding_cursor = Some(0);
            self.map.finding_scroll = Some(ScrollIntent::Top);
            return true;
        }
        if let Some(index) = self.map.finding_cursor {
            match key {
                "up" | "k" | "shift-tab" | "down" | "j" | "tab" => {
                    let next = if matches!(key, "down" | "j" | "tab") {
                        (index + 1).min(locations.len().saturating_sub(1))
                    } else {
                        index.saturating_sub(1)
                    };
                    self.map.finding_cursor = Some(next);
                    self.map.finding_scroll = Some(ScrollIntent::Nearest(next));
                    return true;
                }
                "enter" => {
                    if let Some((_, crumbs, _)) = locations.get(index) {
                        self.inspect_finding(crumbs.clone());
                    }
                    return true;
                }
                "escape" => {
                    self.map.finding_cursor = None;
                    return true;
                }
                _ => self.map.finding_cursor = None,
            }
        }
        match key {
            "down" | "j" | "up" | "k" | "tab" | "shift-tab" => {
                let entries = self.map.entries(&root);
                let selected =
                    self.map.selected.as_ref().and_then(|selected| {
                        entries.iter().position(|entry| &entry.kind == selected)
                    });
                let forward = matches!(key, "down" | "j" | "tab");
                if matches!(key, "tab" | "shift-tab")
                    && (entries.is_empty()
                        || selected.is_some_and(|index| {
                            if forward {
                                index + 1 == entries.len()
                            } else {
                                index == 0
                            }
                        }))
                {
                    return false;
                }
                let next = match (selected, matches!(key, "down" | "j" | "tab")) {
                    (Some(index), true) => (index + 1).min(entries.len().saturating_sub(1)),
                    (Some(index), false) => index.saturating_sub(1),
                    (None, _) => 0,
                };
                if let Some(entry) = entries.get(next) {
                    self.map_select(entry.kind.clone());
                    self.map.entry_scroll = Some(ScrollIntent::Nearest(next));
                }
            }
            "enter" | "right" | "l" => {
                if let Some(selected @ TileKind::Others { .. }) = &self.map.selected {
                    let entries = self.map.entries(&root);
                    if let Some(next) = entries
                        .iter()
                        .position(|entry| &entry.kind == selected)
                        .and_then(|index| {
                            entries
                                .get(index + 1)
                                .map(|entry| (index + 1, entry.kind.clone()))
                        })
                    {
                        self.map_select(next.1);
                        self.map.entry_scroll = Some(ScrollIntent::Nearest(next.0));
                    }
                    return true;
                }
                if let Some(row) = self
                    .map_row()
                    .filter(|row| row.directory && !row.in_cloud && !row.skipped_volume)
                {
                    self.enter(row.path);
                }
            }
            "x" => {
                if let Some(row) = self.map_row() {
                    self.request_trash(&row);
                }
            }
            _ => return false,
        }
        true
    }
}

impl DiskSession {
    pub fn selection_details(&self) -> Vec<String> {
        let Some(folder) = &self.folder else {
            return vec![];
        };
        let Some(root) = &folder.hierarchy else {
            return vec![];
        };
        let Some(TileKind::Node { crumbs }) = &self.map.selected else {
            return vec![];
        };
        let Some(node) = root.resolve(crumbs) else {
            return vec![];
        };
        let parent = crumbs
            .split_last()
            .and_then(|(_, parent)| root.resolve(parent));
        let parent_bytes = parent.map(|node| node.bytes);
        let scan = self
            .scan_bytes
            .or_else(|| (folder.path == folder.root).then_some(root.bytes));
        let scan_share = scan.map_or_else(
            || "Unknown".into(),
            |denom| inspector_model::share(node.bytes, denom),
        );
        let mut coverage = vec![];
        if node.in_cloud {
            coverage.push("Cloud content was not read".to_string());
        }
        if node.skipped_volume {
            coverage.push("Other volume was not scanned".to_string());
        }
        if !node.complete || node.read_error {
            coverage.push("Incomplete; size can contain more".to_string());
        }
        if node.unreadable > 0 {
            coverage.push(format!("{} unreadable entries", node.unreadable));
        }
        if node.shared {
            coverage.push("Counted elsewhere".to_string());
        }
        if coverage.is_empty() {
            coverage.push("Complete observed coverage".to_string());
        }
        let last_write = if node.modified <= 0 {
            "Unknown".into()
        } else {
            chrono::DateTime::from_timestamp(node.modified, 0).map_or_else(
                || "Unknown".into(),
                |date| date.format("%Y-%m-%d %H:%M UTC").to_string(),
            )
        };
        vec![
            format!(
                "{} of parent · {} bytes",
                parent_bytes.map_or_else(
                    || "Unknown".into(),
                    |v| inspector_model::share(node.bytes, v)
                ),
                parent_bytes.map_or_else(|| "Unknown".into(), |v| v.to_string())
            ),
            format!(
                "{scan_share} of scan root · {}",
                scan.map_or_else(|| "Unknown bytes".into(), |v| format!("{v} bytes"))
            ),
            format!("{} files · {} directories", node.files, node.dirs),
            format!("Newest subtree write · {last_write}"),
            format!("Kind · {}", gtop_disk::classify::description(node)),
            coverage.join(" · "),
        ]
    }
}

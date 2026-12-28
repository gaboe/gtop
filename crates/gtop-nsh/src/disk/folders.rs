//! The volume and folder list.

use super::*;

/// The scan volume: identity and free space. Made again only when they change.
pub(super) fn volume(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let key = {
        let ex = ex.clone();
        computed(move || {
            ex.read(|disk| {
                let volume = disk.volume.as_ref();
                let space = volume.and_then(|volume| volume.space);
                (
                    volume
                        .map_or("Unknown", |volume| volume.identity_label())
                        .to_string(),
                    space.map_or_else(
                        || "Unknown".to_string(),
                        |space| format!("{} free", bytes(space.available)),
                    ),
                    space.map_or_else(
                        || "Used Unknown · Total Unknown".to_string(),
                        |space| {
                            format!(
                                "{} used · {} total",
                                bytes(space.used()),
                                bytes(space.total)
                            )
                        },
                    ),
                )
            })
            .unwrap_or_default()
        })
    };
    view()
        .test_id("disk-volume")
        .flex_col()
        .flex_none()
        .min_w(px(0.0))
        .overflow_hidden()
        .border_t_1()
        .border_color(rgb(t.rule))
        .py(px(8.0))
        .child(vfd::label("SCAN VOLUME", tokens))
        .child(dynamic_view(move || {
            let (identity, free, space) = key.get();
            view()
                .flex_col()
                .child(text(identity).text_size(px(10.0)).truncate())
                .child(vfd::lit(free, 22.0, false, &t))
                .child(text(space).text_size(px(10.0)))
        }))
}

/// The inspector before the scan has a hierarchy (and after a failed scan): the
/// scanned folder's own rows, paged.
pub(super) fn folder_rows(ex: &Explorer, tokens: Signal<Tokens>) -> AnyElement {
    let rows = element_ref();
    ex.0.lists.rows.set(Some(rows));
    let key = {
        let ex = ex.clone();
        computed(move || {
            ex.read(|disk| {
                disk.folder.as_ref().map(|folder| FolderKey {
                    path: folder.path.clone(),
                    root: folder.root.clone(),
                    state: state_text(folder),
                    totals: (folder.allocated, folder.items, folder.errors),
                    smaller: (folder.smaller_items, folder.smaller_bytes),
                    page: (folder.page, folder.pages),
                    selected: disk.selected,
                    rows: folder
                        .rows
                        .iter()
                        .map(|row| (row.path.clone(), row.allocated))
                        .collect(),
                    status: disk.status.clone(),
                })
            })
            .flatten()
        })
    };
    let ex = ex.clone();
    scroll()
        .test_id("disk-folder-rows")
        .element_ref(&rows)
        .flex_1()
        .min_h(px(0.0))
        .child(dynamic_view(move || folder_content(&ex, tokens, key.get())))
        .into_element()
}

/// What the folder rows show; the rows are made again only when it changes.
#[derive(Clone, PartialEq)]
pub(super) struct FolderKey {
    pub(super) path: PathBuf,
    pub(super) root: PathBuf,
    pub(super) state: String,
    pub(super) totals: (u64, u64, u64),
    pub(super) smaller: (u64, u64),
    pub(super) page: (usize, usize),
    pub(super) selected: usize,
    pub(super) rows: Vec<(PathBuf, u64)>,
    pub(super) status: String,
}

pub(super) fn state_text(folder: &Folder) -> String {
    match &folder.state {
        ScanState::Scanning => "Scanning · partial sizes".into(),
        ScanState::Complete if folder.cached => "Complete · session cache".into(),
        ScanState::Complete => "Complete".into(),
        ScanState::Cancelled => "Cancelled · partial sizes".into(),
        ScanState::Failed(error) => format!("Scan failed: {error}"),
    }
}

pub(super) fn folder_content(
    ex: &Explorer,
    tokens: Signal<Tokens>,
    key: Option<FolderKey>,
) -> View {
    let t = tokens.get();
    let mut body = view().flex_col().gap(px(6.0)).px(px(12.0)).py(px(10.0));
    let Some(key) = key else {
        let status = ex.read(|disk| disk.status.clone()).unwrap_or_default();
        return body.child(text(status));
    };
    let Some(folder) = ex.read(|disk| disk.folder.clone()).flatten() else {
        return body;
    };
    body = body
        .child(vfd::label(&key.state, tokens))
        .child(text(format!(
            "{} · {} items",
            bytes(key.totals.0),
            key.totals.1
        )))
        .child(small(
            "Attributed blocks · hard links and clones counted once · one volume",
            &t,
        ))
        .child(
            text(key.path.display().to_string())
                .test_id("disk-current-path")
                .text_size(px(10.0))
                .min_w(px(0.0))
                .whitespace_nowrap()
                .truncate(),
        );
    let mut ancestors: Vec<_> = key
        .path
        .ancestors()
        .take_while(|path| path.starts_with(&key.root))
        .collect();
    ancestors.reverse();
    let mut crumbs = view().flex_row().flex_wrap().gap(px(4.0));
    for (index, path) in ancestors.into_iter().enumerate() {
        let name = if path == key.root {
            "Root".to_string()
        } else {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let path = path.to_path_buf();
        let ex = ex.clone();
        crumbs = crumbs.child(button(
            &format!("disk-crumb-{index}"),
            name,
            tokens,
            move || {
                ex.act(|disk| disk.enter(path.clone()));
            },
        ));
    }
    body = body.child(crumbs).child(small(
        format!(
            "Observed {}s ago. Moving to Trash does not free space immediately.",
            folder.observed.elapsed().unwrap_or_default().as_secs()
        ),
        &t,
    ));
    if key.totals.2 > 0 {
        body = body.child(
            text(format!(
                "{} unreadable entries. Sizes are incomplete. Full Disk Access may allow more folders.",
                key.totals.2
            ))
            .text_color(rgb(t.base.hot))
            .text_size(px(11.0)),
        );
    }
    if key.smaller.0 > 0 {
        body = body.child(text(format!(
            "{} smaller items · {}. Open a folder to scan its contents.",
            key.smaller.0,
            bytes(key.smaller.1)
        )));
    }
    ex.act_quiet(|disk| disk.row_children.borrow_mut().clear());
    for (index, row) in folder.rows.iter().enumerate() {
        ex.act_quiet(|disk| {
            disk.row_children
                .borrow_mut()
                .push((row.path.clone(), index))
        });
        let path = row.path.clone();
        let directory = row.directory && !row.skipped_volume && !row.in_cloud;
        let share = row.allocated as f64 / key.totals.0.max(1) as f64;
        let suffix = if row.skipped_volume {
            " · other volume"
        } else if row.in_cloud {
            " · in cloud"
        } else if row.unreadable > 0 {
            " · unreadable"
        } else if row.shared {
            " · counted elsewhere"
        } else if row.directory {
            "/"
        } else {
            ""
        };
        let name = format!(
            "{}{suffix}",
            row.path.file_name().unwrap_or_default().to_string_lossy()
        );
        let size = if row.unreadable > 0 {
            format!("{} + unknown", bytes(row.allocated))
        } else {
            bytes(row.allocated)
        };
        let ex = ex.clone();
        body = body.child(
            view()
                .test_id("disk-row")
                .flex_col()
                .p(px(6.0))
                .border_b_1()
                .border_color(rgb(t.rule))
                .bg(if index == key.selected {
                    rgb(if t.light { t.selection } else { t.rule_hi })
                } else {
                    rgba(0)
                })
                .cursor(Cursor::Pointer)
                .on_press(move || {
                    ex.act(|disk| {
                        disk.select(index);
                        if directory {
                            disk.enter(path.clone());
                        }
                    });
                })
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .gap(px(8.0))
                        .child(text(name).min_w(px(0.0)).truncate())
                        .child(text(size)),
                )
                .child(small(
                    format!("{:.1}% · {} items", share * 100.0, row.descendants),
                    &t,
                ))
                .child(
                    view().h(px(3.0)).w_full().bg(rgb(t.seg_off)).child(
                        view()
                            .h_full()
                            .w(relative(share.clamp(0.0, 1.0) as f32))
                            .bg(rgb(t.base.led)),
                    ),
                ),
        );
    }
    let (previous, next) = (ex.clone(), ex.clone());
    body.child(
        view()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                button("disk-previous", "Prev", tokens, move || {
                    previous.act(|disk| disk.change_page(false));
                })
                .opacity(if key.page.0 == 0 { 0.4 } else { 1.0 }),
            )
            .child(text(format!("{} / {}", key.page.0 + 1, key.page.1)))
            .child(
                button("disk-next", "Next", tokens, move || {
                    next.act(|disk| disk.change_page(true));
                })
                .opacity(if key.page.0 + 1 >= key.page.1 {
                    0.4
                } else {
                    1.0
                }),
            ),
    )
}

impl Explorer {
    /// Like [`Self::act`], without telling the views: for the bookkeeping a view
    /// does while it is made.
    pub(super) fn act_quiet<R>(&self, change: impl FnOnce(&DiskSession) -> R) -> Option<R> {
        self.0.session.borrow().as_ref().map(change)
    }
}

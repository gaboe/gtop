//! The treemap canvas and the inspector with its entries and findings.

use super::*;

/// How an item comes back from the Trash.
const RESTORE: &str = if cfg!(target_os = "macos") {
    "Finder Put Back is unavailable for items gtop moves to Trash. To restore this item, move it \
     from Trash to its original folder."
} else {
    "To restore this item, use the Trash of your file manager."
};

/// The treemap canvas with its hit testing, hover, selection, drill-in and
/// wheel zoom and pan.
pub(super) fn treemap_canvas(ex: &Explorer, t: &Tokens) -> View {
    let t = *t;
    let area = signal((0.0_f32, 0.0_f32));
    let paint = {
        let ex = ex.clone();
        canvas(move || {
            ex.0.hover.get();
            let size = area.get();
            ex.read(|disk| {
                let (painter, drawn) =
                    treemap::paint_session(disk, size, &t, &treemap::platform_measure);
                let probe = &ex.0.probe;
                probe.paints.fetch_add(1, Ordering::AcqRel);
                probe.tiles.store(drawn.tiles, Ordering::Release);
                probe.hatched.store(drawn.hatched, Ordering::Release);
                probe.labelled.store(drawn.labelled, Ordering::Release);
                *probe.canvas.lock().unwrap_or_else(PoisonError::into_inner) = size;
                painter
            })
            .unwrap_or_default()
        })
    }
    .test_id("disk-treemap")
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .bottom_0()
    .on_layout(move |bounds: &Bounds<Points>| {
        area.set((bounds.size.width.0, bounds.size.height.0));
    })
    .on_press({
        let ex = ex.clone();
        move |event: &PressEvent| {
            let hit = ex
                .read(|disk| treemap::tile_at(&disk.map, event.position.x.0, event.position.y.0))
                .flatten();
            if let Some(kind) = hit {
                ex.act(|disk| {
                    disk.map_select(kind);
                    if event.clicks == 2 {
                        disk.map_key("enter");
                    }
                });
            }
        }
    })
    .on_mouse_move({
        let ex = ex.clone();
        move |event: &MouseEvent| {
            let hit = ex
                .read(|disk| treemap::tile_at(&disk.map, event.position.x.0, event.position.y.0))
                .flatten();
            ex.hover_to(hit);
        }
    })
    .on_mouse_leave({
        let ex = ex.clone();
        move |_: &MouseEvent| ex.hover_to(None)
    })
    .on_wheel({
        let ex = ex.clone();
        move |event: &WheelEvent| {
            let (x, y) = match event.delta {
                WheelDelta::Points(delta) => (delta.x.0, delta.y.0),
                WheelDelta::Lines(delta) => (delta.x * LINE_POINTS, delta.y * LINE_POINTS),
            };
            let (at_x, at_y) = (event.position.x.0, event.position.y.0);
            ex.act(|disk| {
                if event.modifiers.shift {
                    disk.map.viewport.pan(x, y);
                } else {
                    disk.map.viewport.zoom((y * 0.002).exp(), at_x, at_y);
                }
            });
        }
    });
    view()
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .overflow_hidden()
        .bg(rgb(t.well))
        .border_1()
        .border_color(rgb(t.well_rule))
        .child(paint)
}

/// The inspector panel at the right: its width follows the saved setting, its
/// left edge drags (a double press resets it).
pub(super) fn inspector(
    model: &AppModel,
    ex: &Explorer,
    tokens: Signal<Tokens>,
    window: Signal<f32>,
) -> View {
    let t = tokens.get();
    let settings = model.settings;
    let width = move || {
        settings
            .get()
            .disk_inspector_width
            .for_window(window.get())
            .pixels()
    };
    let handle = {
        let (start, drag, end) = (ex.clone(), ex.clone(), ex.clone());
        let last_press = Rc::new(Cell::new(None::<Instant>));
        let (drag_model, reset_model) = (model.clone(), model.clone());
        resize_handle()
            .edge(HandleEdge::Leading)
            .on_drag_start(move || {
                let now = settings
                    .get_untracked()
                    .disk_inspector_width
                    .for_window(window.get_untracked());
                start.act(|disk| disk.inspector_resize.begin(0.0, now));
            })
            .on_drag_move(move |offset: &Points| {
                let moved = drag
                    .read(|disk| disk.inspector_resize.width_at(offset.0))
                    .flatten();
                if let Some(next) = moved {
                    drag_model.edit_settings(|s| {
                        s.disk_inspector_width = next.for_window(window.get_untracked());
                    });
                }
            })
            .on_drag_end(move |offset: &Points| {
                end.act(|disk| disk.inspector_resize.finish());
                // The band takes the press as a drag: a release with no move is a
                // click, and two within DOUBLE_PRESS are a double press (reset).
                if offset.0 == 0.0 {
                    let now = Instant::now();
                    let double = last_press
                        .replace(Some(now))
                        .is_some_and(|before| now.duration_since(before) < DOUBLE_PRESS);
                    if double {
                        last_press.set(None);
                        reset_model.edit_settings(|s| s.disk_inspector_width = Default::default());
                    }
                } else {
                    last_press.set(None);
                }
            })
            .child(view().test_id("disk-inspector-resize").w(px(1.0)))
    };
    let has_hierarchy = {
        let ex = ex.clone();
        computed(move || {
            ex.read(|disk| {
                disk.folder
                    .as_ref()
                    .is_some_and(|folder| folder.hierarchy.is_some())
            })
            .unwrap_or(false)
        })
    };
    let body = {
        let (hierarchy_ex, rows_ex) = (ex.clone(), ex.clone());
        when(
            move || has_hierarchy.get(),
            move || hierarchy_body(&hierarchy_ex, tokens),
        )
        .otherwise(move || folder_rows(&rows_ex, tokens))
    };
    let status = {
        let ex = ex.clone();
        text(move || ex.read(|disk| disk.status.clone()).unwrap_or_default())
            .test_id("disk-status")
            .px(px(12.0))
            .py(px(10.0))
            .text_size(px(10.0))
    };
    let confirmation = {
        let ex = ex.clone();
        dynamic(move || {
            let asked = ex
                .read(|disk| {
                    disk.confirmation.as_ref().map(|confirmation| {
                        (
                            disk.proposal_id,
                            format!(
                                "Move {} to Trash? Scanned size {}. Allocated size is a past \
                                 observation. Incomplete folders may contain more. Trash retains \
                                 disk space. {RESTORE}",
                                confirmation.path.display(),
                                bytes(confirmation.allocated)
                            ),
                        )
                    })
                })
                .flatten();
            asked
                .map(|(proposal, message)| trash_confirmation(&ex, proposal, message, tokens))
                .into_iter()
                .collect::<Vec<_>>()
        })
    };
    let panel = view()
        .relative()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .bg(rgb(t.base.plate))
        .border_1()
        .border_color(rgb(t.rule_hi))
        .child(vfd::screws(&t, "disk"))
        .child(
            view()
                .test_id("disk-body")
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .child(body),
        )
        .child(confirmation)
        .child(status);
    view()
        .test_id("disk-inspector")
        .relative()
        .flex_col()
        .flex_none()
        .w(move || px(width()))
        .child(panel)
        .child(handle)
}

/// The strip that asks to move the proposed item to Trash: Y or Enter confirms
/// and N or Escape keeps (the session's own keys), and so do the two buttons.
/// `proposal` is the one the strip was made for; the session ignores any other.
fn trash_confirmation(
    ex: &Explorer,
    proposal: u64,
    message: String,
    tokens: Signal<Tokens>,
) -> View {
    let t = tokens.get();
    let (trash, keep) = (ex.clone(), ex.clone());
    view()
        .test_id("disk-confirmation")
        .role(AccessibilityRole::AlertDialog)
        .flex_col()
        .flex_none()
        .gap(px(8.0))
        .p(px(12.0))
        .border_1()
        .border_color(rgb(t.base.hot))
        .child(text(message))
        .child(
            view()
                .flex_row()
                .gap(px(8.0))
                .child(confirm::answer(
                    "disk-confirm",
                    "Move to Trash · Y",
                    true,
                    tokens,
                    move || {
                        trash.act(|disk| disk.confirm(proposal));
                    },
                ))
                .child(confirm::answer(
                    "disk-keep",
                    "Keep · N",
                    false,
                    tokens,
                    move || {
                        keep.act(|disk| {
                            if disk.proposal_id == proposal {
                                disk.confirmation = None;
                            }
                        });
                    },
                )),
        )
}

/// The inspector while the scan has a hierarchy: the selection, the findings
/// ("worth a look"), the folders and files, and the scan volume.
pub(super) fn hierarchy_body(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let selection = selection(ex, tokens);
    let has_findings = {
        let ex = ex.clone();
        computed(move || !finding_rows(&ex).is_empty())
    };
    let findings = {
        let ex = ex.clone();
        when(
            move || has_findings.get(),
            move || {
                let rows = element_ref();
                ex.0.lists.findings.set(Some(rows));
                let ex = ex.clone();
                let count = {
                    let ex = ex.clone();
                    move || finding_rows(&ex).len()
                };
                view()
                    .test_id("disk-findings")
                    .flex_col()
                    .h(px(FINDING_HEIGHT))
                    .flex_none()
                    .child(
                        list(count, move |at| finding_row(&ex, at, &t))
                            .estimated_item_size(px(FINDING_HEIGHT))
                            .element_ref(&rows)
                            .flex_1()
                            .min_h(px(0.0)),
                    )
            },
        )
        .otherwise(move || {
            small("No large inspection suggestions.", &t).test_id("disk-no-findings")
        })
    };
    let entries = {
        let rows = element_ref();
        ex.0.lists.entries.set(Some(rows));
        let count = {
            let ex = ex.clone();
            move || entries_of(&ex).len()
        };
        view()
            .test_id("map-folder-list")
            .flex_col()
            .flex_1()
            .min_h(px(52.0))
            .child(
                list(count, {
                    let ex = ex.clone();
                    move |at| entry_row(&ex, at, &t)
                })
                .estimated_item_size(px(ENTRY_HEIGHT))
                .element_ref(&rows)
                .flex_1()
                .min_h(px(0.0)),
            )
    };
    let volume = volume(ex, tokens);
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .px(px(12.0))
        .gap(px(6.0))
        .child(selection)
        .child(vfd::label("WORTH A LOOK · W", tokens))
        .child(findings)
        .child(vfd::label("FOLDERS AND FILES", tokens))
        .child(entries)
        .child(volume)
}

/// What the selection block shows: the selected node's path and size, or the
/// count of a grouped tail, and the detail lines.
#[derive(Clone, Default, PartialEq)]
pub(super) struct SelectionKey {
    pub(super) node: Option<(PathBuf, u64)>,
    pub(super) others: Option<usize>,
    pub(super) details: Vec<String>,
}

/// The selected tile: name, path, size and the cleanup button. Made again only
/// when the selection changes.
pub(super) fn selection(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let key = {
        let ex = ex.clone();
        computed(move || {
            ex.read(|disk| SelectionKey {
                node: disk.map_row().map(|row| (row.path, row.allocated)),
                others: match &disk.map.selected {
                    Some(TileKind::Others { count, .. }) => Some(*count),
                    _ => None,
                },
                details: disk.selection_details(),
            })
            .unwrap_or_default()
        })
    };
    let ex = ex.clone();
    dynamic_view(move || {
        let SelectionKey {
            node,
            others,
            details,
        } = key.get();
        let mut block = view()
            .test_id("disk-selection")
            .flex_col()
            .flex_none()
            .min_w(px(0.0))
            .overflow_hidden()
            .py(px(8.0))
            .child(vfd::label("SELECTION", tokens));
        if let Some((path, allocated)) = node {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let ex = ex.clone();
            block = block
                .child(
                    text(name)
                        .test_id("disk-selection-name")
                        .min_w(px(0.0))
                        .font_family(ARCHIVO_DISPLAY)
                        .text_size(px(24.0))
                        .truncate(),
                )
                .child(
                    text(path.display().to_string())
                        .test_id("disk-current-path")
                        .text_size(px(10.0))
                        .whitespace_nowrap()
                        .truncate(),
                )
                .child(vfd::lit(bytes(allocated), 42.0, false, &t))
                .child(text(format!("{allocated} bytes")).text_size(px(11.0)))
                .children(
                    details
                        .into_iter()
                        .map(|line| text(line).min_w(px(0.0)).text_size(px(10.0))),
                )
                .child(button(
                    "map-trash",
                    "Review cleanup · X",
                    tokens,
                    move || {
                        ex.act(|disk| {
                            if let Some(row) = disk.map_row() {
                                disk.request_trash(&row);
                            }
                        });
                    },
                ));
        } else if let Some(count) = others {
            block = block
                .child(text(format!("Other · {count} items")))
                .child(text("Grouped items cannot be moved to Trash as one item."));
        } else {
            block = block.child(text("Click a tile or choose a folder below."));
        }
        block
    })
}

/// The tree below the scan root, as the entries list shows it.
pub(super) fn entries_of(ex: &Explorer) -> Rc<Vec<gtop_model::disk_map::Entry>> {
    ex.read(|disk| {
        disk.folder
            .as_ref()
            .and_then(|folder| folder.hierarchy.as_ref())
            .map(|root| disk.map.entries(root))
    })
    .flatten()
    .unwrap_or_default()
}

pub(super) fn entry_row(ex: &Explorer, at: Position, t: &Tokens) -> View {
    let t = *t;
    let entry = {
        let ex = ex.clone();
        move || {
            let entries = entries_of(&ex);
            entries.get(at.index()).map(|entry| {
                (
                    entry.kind.clone(),
                    entry.visible_label.as_ref().unwrap_or(&entry.label).clone(),
                    entry.depth,
                )
            })
        }
    };
    let active = {
        let (ex, entry) = (ex.clone(), entry.clone());
        move || {
            let selected = ex.read(|disk| disk.map.selected.clone()).flatten();
            entry().is_some_and(|(kind, ..)| selected.as_ref() == Some(&kind))
        }
    };
    let label = {
        let entry = entry.clone();
        move || entry().map(|(_, label, _)| label).unwrap_or_default()
    };
    let indent = move || px(4.0 + entry().map_or(0, |(_, _, depth)| depth) as f32 * 10.0);
    let press = {
        let ex = ex.clone();
        move || {
            let entries = entries_of(&ex);
            if let Some(kind) = entries.get(at.index()).map(|entry| entry.kind.clone()) {
                ex.act(|disk| disk.map_select(kind));
            }
        }
    };
    view()
        .test_id("map-entry")
        .h(px(ENTRY_HEIGHT))
        .w_full()
        .flex_row()
        .items_center()
        .pl(indent)
        .pr(px(4.0))
        .overflow_hidden()
        .bg(move || rgb(if active() { t.selection } else { t.base.plate }))
        .cursor(Cursor::Pointer)
        .on_press(press)
        .child(text(label).text_size(px(11.0)).whitespace_nowrap())
}

/// One row of the findings list: its finding, the node it names, and whether it
/// is a child of an old subtotal.
pub(super) struct FindingRow {
    pub(super) title: String,
    pub(super) shown: u64,
    pub(super) reason: String,
    pub(super) path: String,
    pub(super) category: Category,
    pub(super) share: f32,
    pub(super) crumbs: Vec<usize>,
}

pub(super) fn finding_rows(ex: &Explorer) -> Vec<FindingRow> {
    ex.read(|disk| {
        let folder = disk.folder.as_ref()?;
        let root = folder.hierarchy.as_ref()?;
        let findings = disk.map.findings(root, folder.observed);
        Some(
            finding_locations(&findings)
                .into_iter()
                .filter_map(|(finding_index, crumbs, child)| {
                    let finding = &findings[finding_index];
                    let node = root.resolve(&crumbs)?;
                    let display = if child {
                        crumbs.as_slice()
                    } else {
                        finding.crumbs.as_slice()
                    };
                    let path = node_path(root, &folder.path, display)?;
                    let shown = if child { node.bytes } else { finding.bytes };
                    let reason = if child {
                        "Matching old experiment · inspect before cleanup".to_string()
                    } else {
                        finding.reason()
                    };
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let title = if !child && !finding.children.is_empty() {
                        format!("{name} · old subtotal")
                    } else {
                        name.into_owned()
                    };
                    Some(FindingRow {
                        title,
                        shown,
                        reason,
                        path: path.display().to_string(),
                        category: node.category,
                        share: if root.bytes == 0 {
                            0.0
                        } else {
                            (shown as f32 / root.bytes as f32).clamp(0.0, 1.0)
                        },
                        crumbs,
                    })
                })
                .collect(),
        )
    })
    .flatten()
    .unwrap_or_default()
}

pub(super) fn finding_row(ex: &Explorer, at: Position, t: &Tokens) -> View {
    let t = *t;
    let row = {
        let ex = ex.clone();
        move || -> Option<FindingRow> { finding_rows(&ex).into_iter().nth(at.index()) }
    };
    let cursor = {
        let ex = ex.clone();
        move || ex.read(|disk| disk.map.finding_cursor).flatten() == Some(at.index())
    };
    let field = |pick: fn(&FindingRow) -> String| {
        let row = row.clone();
        move || row().map(|row| pick(&row)).unwrap_or_default()
    };
    let press = {
        let (ex, row) = (ex.clone(), row.clone());
        move || {
            if let Some(row) = row() {
                ex.act(|disk| disk.inspect_finding(row.crumbs));
            }
        }
    };
    let share = {
        let row = row.clone();
        move || relative(row().map_or(0.0, |row| row.share))
    };
    let colour = {
        let row = row.clone();
        move || rgb(row().map_or(0, |row| kind_style(&t, row.category, 0).strip))
    };
    let (border, background) = (cursor.clone(), cursor);
    view()
        .test_id("disk-finding")
        .h(px(FINDING_HEIGHT))
        .w_full()
        .flex_col()
        .flex_none()
        .overflow_hidden()
        .border_1()
        .border_color(move || rgb(if border() { t.base.led } else { t.rule }))
        .bg(move || {
            rgb(if background() {
                t.selection
            } else {
                t.base.plate
            })
        })
        .px(px(4.0))
        .py(px(3.0))
        .cursor(Cursor::Pointer)
        .on_press(press)
        .child(
            view()
                .flex_row()
                .gap(px(4.0))
                .justify_between()
                .child(
                    text(field(|row| row.title.clone()))
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .truncate(),
                )
                .child(
                    text({
                        let row = row.clone();
                        move || row().map(|row| bytes(row.shown)).unwrap_or_default()
                    })
                    .flex_none()
                    .text_size(px(11.0)),
                ),
        )
        .child(
            text(field(|row| row.reason.clone()))
                .text_size(px(10.0))
                .text_color(rgb(t.silk_dim)),
        )
        .child(
            text(field(|row| row.path.clone()))
                .text_size(px(9.0))
                .truncate(),
        )
        .child(
            view()
                .h(px(3.0))
                .w_full()
                .bg(rgb(t.well))
                .child(view().h_full().w(share).bg(colour)),
        )
}

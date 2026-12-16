#![cfg_attr(
    dylint_lib = "gmac_lints",
    allow(large_file, reason = "split pending; tracked by the 800-line cap")
)]
use super::*;
use gtop_disk::exploration::{age_label, Mode};
use gtop_disk::treemap::{self, LayoutOptions, Rect, TileKind};
#[cfg(test)]
use gtop_model::inspector_model;
#[path = "controls.rs"]
mod controls;

#[derive(Default)]
pub(super) struct MapFrame {
    origin: Point<Pixels>,
    #[cfg(test)]
    painted: Vec<(TileKind, Rect, String, u32)>,
    #[cfg(test)]
    paint_count: usize,
    #[cfg(test)]
    hatched: Vec<(TileKind, Bounds<Pixels>)>,
    #[cfg(test)]
    coverage_labels: Vec<(TileKind, String, Bounds<Pixels>)>,
}

impl Monitor {
    pub(crate) fn treemap_workspace(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let disk = self.disk.as_ref().unwrap();
        let t = self.draft.unwrap_or(self.settings.base()).tokens();
        let hierarchy = disk
            .folder
            .as_ref()
            .and_then(|folder| folder.hierarchy.clone());
        let selected = disk.map.selected.clone();
        let hovered = disk.map.hovered.clone();
        let measured = disk.map.frame.clone();
        let paint_frame = disk.paint.clone();
        let paint_layout = measured.clone();
        #[cfg(test)]
        let paint_record = paint_frame.clone();
        let mode = disk.map.mode;
        let depth = disk.map.draw_depth();
        let viewport = disk.map.viewport;
        let filter = disk.map.committed_filter.clone();
        let matches = hierarchy
            .as_ref()
            .and_then(|root| disk.map.layout_matches(root));
        let paint_matches = hierarchy.as_ref().and_then(|root| disk.map.matches(root));
        let applied = disk.map.applied;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        #[cfg(test)]
        let now = disk.map.clock.unwrap_or(now);
        let canvas = div()
            .id("disk-treemap")
            .debug_selector(|| "disk-treemap".into())
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(t.well))
            .border_1()
            .border_color(rgb(t.well_rule))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    let disk = this.disk.as_mut().unwrap();
                    let hit = {
                        let frame = disk.map.frame.borrow();
                        let (x, y) = disk.map.viewport.inverse(
                            (event.position.x - disk.paint.borrow().origin.x).as_f32(),
                            (event.position.y - disk.paint.borrow().origin.y).as_f32(),
                        );
                        treemap::hit(&frame.tiles, x, y).map(|tile| tile.kind.clone())
                    };
                    if let Some(kind) = hit {
                        disk.map_select(kind);
                        if event.click_count == 2 {
                            disk.map_key("enter");
                        }
                    }
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let disk = this.disk.as_mut().unwrap();
                let delta = event.delta.pixel_delta(px(20.));
                let origin = disk.paint.borrow().origin;
                if event.modifiers.shift {
                    disk.map.viewport.pan(delta.x.as_f32(), delta.y.as_f32());
                } else {
                    disk.map.viewport.zoom(
                        (delta.y.as_f32() * 0.002).exp(),
                        (event.position.x - origin.x).as_f32(),
                        (event.position.y - origin.y).as_f32(),
                    );
                }
                window.focus(&this.focus, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let disk = this.disk.as_mut().unwrap();
                let hit = {
                    let frame = disk.map.frame.borrow();
                    let (x, y) = disk.map.viewport.inverse(
                        (event.position.x - disk.paint.borrow().origin.x).as_f32(),
                        (event.position.y - disk.paint.borrow().origin.y).as_f32(),
                    );
                    treemap::hit(&frame.tiles, x, y).map(|tile| tile.kind.clone())
                };
                if disk.map.hovered != hit {
                    disk.map.hovered = hit;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.disk.as_mut().unwrap().map.hovered = None;
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let mut frame = measured.borrow_mut();
                        let same_root = match (&frame.root, &hierarchy) {
                            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                            (None, None) => true,
                            _ => false,
                        };
                        if !same_root
                            || frame.size
                                != (bounds.size.width.as_f32(), bounds.size.height.as_f32())
                            || frame.mode != mode
                            || frame.depth != depth
                            || frame.filter != format!("{applied}:{filter}")
                        {
                            frame.tiles = hierarchy.as_ref().map_or_else(Vec::new, |root| {
                                treemap::layout_filtered(
                                    root,
                                    &[],
                                    Rect::new(
                                        0.,
                                        0.,
                                        bounds.size.width.as_f32(),
                                        bounds.size.height.as_f32(),
                                    ),
                                    mode.metric(),
                                    &LayoutOptions {
                                        max_depth: depth,
                                        ..Default::default()
                                    },
                                    if applied { matches.as_deref() } else { None },
                                )
                            });
                            frame.size = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                            frame.root = hierarchy.clone();
                            frame.mode = mode;
                            frame.depth = depth;
                            frame.filter = format!("{applied}:{filter}");
                        }
                        paint_frame.borrow_mut().origin = bounds.origin;
                        let mut tiles = frame.tiles.clone();
                        for tile in &mut tiles {
                            tile.rect = viewport.rect(tile.rect);
                            tile.header = tile.header.map(|band| viewport.rect(band));
                        }
                        (hierarchy.clone(), tiles)
                    },
                    move |bounds, (root, tiles), window, cx| {
                        let Some(root) = root else { return };
                        let matches = &paint_matches;
                        #[cfg(test)]
                        {
                            let mut frame = paint_record.borrow_mut();
                            frame.painted.clear();
                            frame.hatched.clear();
                            frame.coverage_labels.clear();
                            frame.paint_count += 1;
                        }
                        for tile in tiles {
                            let dimmed = matches
                                .as_ref()
                                .is_some_and(|found| found.keep(tile.crumbs()).is_none());
                            let age = root
                                .resolve(tile.crumbs())
                                .map(|node| age_label(node.modified, now));
                            let rect = Bounds::new(
                                bounds.origin + point(px(tile.rect.x), px(tile.rect.y)),
                                size(px(tile.rect.w), px(tile.rect.h)),
                            );
                            let edge = if selected.as_ref() == Some(&tile.kind) {
                                t.base.led
                            } else if hovered.as_ref() == Some(&tile.kind) {
                                t.rule_hi
                            } else {
                                t.rule
                            };
                            let node = root.resolve(tile.crumbs());
                            let style = crate::palette::kind_style(
                                &t,
                                node.map_or(Default::default(), |node| node.category),
                                tile.depth as usize,
                            );
                            let fill = if selected.as_ref() == Some(&tile.kind) {
                                t.selection
                            } else if dimmed {
                                t.well
                            } else if mode == Mode::Age {
                                match age {
                                    Some("Today") => t.selection,
                                    Some("This week") => {
                                        crate::palette::mix(t.base.led, t.well, 0.16)
                                    }
                                    Some("This month") => {
                                        crate::palette::mix(t.base.led, t.well, 0.1)
                                    }
                                    Some("This year") => {
                                        crate::palette::mix(t.base.hot, t.well, 0.1)
                                    }
                                    Some("Over a year") => {
                                        crate::palette::mix(t.base.hot, t.well, 0.16)
                                    }
                                    _ => t.base.plate,
                                }
                            } else {
                                style.fill
                            };
                            window.paint_quad(quad(
                                rect,
                                Corners::default(),
                                rgb(fill),
                                Edges::all(px(1.)),
                                rgb(edge),
                                BorderStyle::Solid,
                            ));
                            if !dimmed
                                && node.is_some_and(|node| node.reclaim.is_some() && !node.in_cloud)
                            {
                                let hatch_rect = tile.rect.inset(1.);
                                let clip = Bounds::new(
                                    bounds.origin + point(px(hatch_rect.x), px(hatch_rect.y)),
                                    size(px(hatch_rect.w), px(hatch_rect.h)),
                                );
                                window.with_content_mask(
                                    Some(ContentMask { bounds: clip }),
                                    |window| {
                                        #[cfg(test)]
                                        paint_record.borrow_mut().hatched.push((
                                            tile.kind.clone(),
                                            window.content_mask().bounds,
                                        ));
                                        let mut path = PathBuilder::stroke(px(1.));
                                        for [(x1, y1), (x2, y2)] in
                                            treemap::hatch_segments(hatch_rect)
                                        {
                                            path.move_to(bounds.origin + point(px(x1), px(y1)));
                                            path.line_to(bounds.origin + point(px(x2), px(y2)));
                                        }
                                        if let Ok(path) = path.build() {
                                            let hatch = if fill == style.fill {
                                                style.hatch
                                            } else {
                                                crate::palette::mix(
                                                    crate::palette::readable_text(
                                                        fill,
                                                        t.base.silk,
                                                    ),
                                                    fill,
                                                    0.10,
                                                )
                                            };
                                            window.paint_path(path, rgb(hatch));
                                        }
                                    },
                                );
                            }
                            if let Some(header) = tile.header {
                                window.paint_quad(gpui::fill(
                                    Bounds::new(
                                        bounds.origin + point(px(header.x + 1.), px(header.y + 1.)),
                                        size(px(3.), px((header.h - 2.).max(0.))),
                                    ),
                                    rgb(style.strip),
                                ));
                            }
                            let text = if fill == style.fill {
                                style.text
                            } else {
                                crate::palette::readable_text(fill, t.base.silk)
                            };
                            let (name, size_text) = match &tile.kind {
                                TileKind::Node { crumbs } => root.resolve(crumbs).map_or(
                                    (String::new(), String::new()),
                                    |node| {
                                        (node.name.to_string(), {
                                            let value = if mode == Mode::Age {
                                                format!(
                                                    "{} · {}",
                                                    bytes(node.bytes),
                                                    age_label(node.modified, now)
                                                )
                                            } else if mode == Mode::Files {
                                                format!("{} files", node.files)
                                            } else {
                                                bytes(node.bytes)
                                            };
                                            if let Some(tag) = coverage_tag(node) {
                                                format!("{tag} · {value}")
                                            } else {
                                                value
                                            }
                                        })
                                    },
                                ),
                                TileKind::Others { count, .. } => {
                                    (format!("Other · {count} items"), String::new())
                                }
                            };
                            #[cfg(test)]
                            paint_record.borrow_mut().painted.push((
                                tile.kind.clone(),
                                tile.rect,
                                size_text.clone(),
                                fill,
                            ));
                            let band = tile.header.unwrap_or(tile.rect);
                            let mask = Bounds::new(
                                bounds.origin + point(px(band.x), px(band.y)),
                                size(px(band.w), px(band.h)),
                            );
                            let minimum_height = if tile.header.is_some() { 12. } else { 16. };
                            if mask.size.width < px(44.) || mask.size.height < px(minimum_height) {
                                continue;
                            }
                            let size_line = (tile.header.is_some()
                                || node.is_some_and(|node| !coverage(node).is_empty()))
                            .then(|| {
                                window.text_system().shape_line(
                                    size_text.clone().into(),
                                    px(11.),
                                    &[TextRun {
                                        len: size_text.len(),
                                        font: font("JetBrains Mono"),
                                        color: rgb(text).into(),
                                        ..Default::default()
                                    }],
                                    None,
                                )
                            });
                            let size_line = size_line.map(|line| {
                                if line.width > mask.size.width - px(8.) {
                                    if let Some(tag) = node.and_then(coverage_tag) {
                                        return window.text_system().shape_line(
                                            tag.into(),
                                            px(11.),
                                            &[TextRun {
                                                len: tag.len(),
                                                font: font("JetBrains Mono"),
                                                color: rgb(text).into(),
                                                ..Default::default()
                                            }],
                                            None,
                                        );
                                    }
                                }
                                line
                            });
                            let label = if size_line.is_some() {
                                name
                            } else {
                                format!("{name} {size_text}")
                            };
                            let line = window.text_system().shape_line(
                                label.clone().into(),
                                px(if tile.depth == 0 { 12. } else { 11. }),
                                &[TextRun {
                                    len: label.len(),
                                    font: font("JetBrains Mono"),
                                    color: rgb(text).into(),
                                    ..Default::default()
                                }],
                                None,
                            );
                            let mut name_mask = mask;
                            if let Some(line) = &size_line {
                                name_mask.size.width =
                                    (mask.size.width - line.width - px(12.)).max(px(0.));
                            }
                            window.with_content_mask(
                                Some(ContentMask { bounds: name_mask }),
                                |window| {
                                    let _ = line.paint(
                                        mask.origin + point(px(6.), px(1.)),
                                        px(17.),
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                },
                            );
                            if let Some(line) = size_line {
                                #[cfg(test)]
                                if let Some(tag) = node.and_then(coverage_tag) {
                                    assert!(line.width <= mask.size.width - px(8.));
                                    assert!(line.text.starts_with(tag));
                                    paint_record.borrow_mut().coverage_labels.push((
                                        tile.kind.clone(),
                                        line.text.to_string(),
                                        mask,
                                    ));
                                }
                                window.with_content_mask(
                                    Some(ContentMask { bounds: mask }),
                                    |window| {
                                        let _ = line.paint(
                                            point(
                                                mask.right() - line.width - px(4.),
                                                mask.top() + px(1.),
                                            ),
                                            px(17.),
                                            TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                    },
                                );
                            }
                        }
                        // The selection edge stays visible over descendants.
                        if let Some(tile) = paint_layout
                            .borrow()
                            .tiles
                            .iter()
                            .find(|tile| selected.as_ref() == Some(&tile.kind))
                        {
                            let transformed = viewport.rect(tile.rect);
                            let rect = Bounds::new(
                                bounds.origin + point(px(transformed.x), px(transformed.y)),
                                size(px(transformed.w), px(transformed.h)),
                            );
                            window.paint_quad(quad(
                                rect,
                                Corners::default(),
                                transparent_black(),
                                Edges::all(px(2.)),
                                rgb(t.base.led),
                                BorderStyle::Solid,
                            ));
                        }
                    },
                )
                .size_full(),
            );
        let mut crumbs = div().flex().flex_wrap().gap(px(4.));
        if let Some(folder) = &disk.folder {
            let mut ancestors: Vec<_> = folder
                .path
                .ancestors()
                .take_while(|path| path.starts_with(&folder.root))
                .collect();
            ancestors.reverse();
            for (index, path) in ancestors.into_iter().enumerate() {
                let path = path.to_path_buf();
                let sibling_path = path.clone();
                let label = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                crumbs = crumbs.child(
                    Button::new(("map-crumb", index))
                        .label(label)
                        .debug_selector(move || format!("map-crumb-{index}"))
                        .max_w(px(180.))
                        .rack(&t)
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.disk.as_mut().unwrap().enter(path.clone());
                            window.focus(&this.focus, cx);
                            cx.notify();
                        })),
                );
                crumbs = crumbs.child(
                    div()
                        .debug_selector(move || format!("map-siblings-{index}"))
                        .child(
                            Button::new(("map-siblings", index))
                                .label("▾")
                                .rack(&t)
                                .small()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.disk.as_mut().unwrap().toggle_siblings(&sibling_path);
                                    window.focus(&this.focus, cx);
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        let siblings = disk.map.siblings.as_ref().map(|path| {
            let paths = disk.map_siblings(path);
            let selected = disk.map.sibling_index;
            div()
                .id("map-sibling-menu")
                .debug_selector(|| "map-sibling-menu".into())
                .h(px(160.))
                .flex_shrink_0()
                .overflow_hidden()
                .child(
                    uniform_list(
                        "map-sibling-rows",
                        paths.len(),
                        cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|index| {
                                    let path = paths[index].clone();
                                    div()
                                        .debug_selector(move || {
                                            format!("map-sibling-entry-{index}")
                                        })
                                        .h(px(28.))
                                        .w_full()
                                        .bg(rgb(if selected == index {
                                            t.selection
                                        } else {
                                            t.base.plate
                                        }))
                                        .cursor_pointer()
                                        .child(
                                            path.file_name()
                                                .unwrap_or_default()
                                                .to_string_lossy()
                                                .into_owned(),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                this.disk.as_mut().unwrap().enter(path.clone());
                                                window.focus(&this.focus, cx);
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&disk.siblings_scroll)
                    .size_full(),
                )
        });
        let hover = disk
            .map
            .hovered
            .as_ref()
            .and_then(|kind| {
                let TileKind::Node { crumbs } = kind else {
                    return None;
                };
                let folder = disk.folder.as_ref()?;
                node_path(folder.hierarchy.as_ref()?, &folder.path, crumbs)
                    .map(|path| path.display().to_string())
            })
            .unwrap_or_default();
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
            })
            .unwrap_or_default();
        let mut legend = div()
            .debug_selector(|| "map-kind-legend".into())
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .text_size(px(10.));
        for kind in gtop_disk::classify::Category::ALL {
            let style = crate::palette::kind_style(&t, kind, 0);
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .child(div().w(px(8.)).h(px(8.)).bg(rgb(style.strip)))
                    .child(kind.label()),
            );
        }
        legend = legend.child("//// Rebuildable or reclaimable · inspect before cleanup");
        let legend = legend
            .child(div().text_size(px(10.)).child(matched))
            .child(div().text_size(px(10.)).child(hover));
        self.controls_workspace(canvas, crumbs, siblings, legend, window, cx)
    }

    fn resizable_disk_inspector(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let width = self
            .settings
            .disk_inspector_width
            .for_window(window.bounds().size.width.into());
        let handle = crate::column_widths::handle_left()
            .debug_selector(|| "disk-inspector-resize".into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let disk = this.disk.as_mut().unwrap();
                    if event.click_count == 2 {
                        disk.inspector_resize.finish();
                        this.settings.disk_inspector_width = Default::default();
                        this.persist_settings(window, cx);
                    } else {
                        disk.inspector_resize.begin(
                            event.position.x.into(),
                            this.settings
                                .disk_inspector_width
                                .for_window(window.bounds().size.width.into()),
                        );
                    }
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            );
        let events = crate::column_widths::events(
            cx,
            self.disk.as_ref().unwrap().inspector_resize.active(),
            |_, _, _, _| {},
            |this, event, window, cx| {
                if let Some(width) = this
                    .disk
                    .as_ref()
                    .unwrap()
                    .inspector_resize
                    .width_at(event.position.x.into())
                {
                    this.settings.disk_inspector_width =
                        width.for_window(window.bounds().size.width.into());
                    cx.stop_propagation();
                    cx.notify();
                }
            },
            |this, _, window, cx| {
                if this.disk.as_mut().unwrap().inspector_resize.finish() {
                    this.persist_settings(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            },
        );
        div()
            .relative()
            .h_full()
            .flex_shrink_0()
            .w(px(width.pixels()))
            .children(self.disk_panel(
                gtop_model::details_width::DetailWidth::new(width.pixels()),
                cx,
            ))
            .child(handle)
            .child(events)
    }

    pub(super) fn treemap_inspector(&self, cx: &mut Context<Self>) -> Div {
        let disk = self.disk.as_ref().unwrap();
        let folder = disk.folder.as_ref().unwrap();
        let root = folder.hierarchy.as_ref().unwrap();
        let t = self.draft.unwrap_or(self.settings.base()).tokens();
        let mut selection = div()
            .id("disk-selection")
            .debug_selector(|| "disk-selection".into())
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .py(px(8.))
            .child(crate::rack::label("SELECTION", &t));
        if let Some(row) = disk.map_row() {
            selection = selection
                .child(
                    div()
                        .id("disk-selection-name")
                        .debug_selector(|| "disk-selection-name".into())
                        .min_w_0()
                        .font_family("Archivo Display")
                        .text_size(px(24.))
                        .truncate()
                        .child(
                            row.path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        ),
                )
                .child(current_path(row.path.display().to_string()))
                .child(crate::rack::lit(bytes(row.allocated), 42., false, &t))
                .child(
                    div()
                        .text_size(px(11.))
                        .child(format!("{} bytes", row.allocated)),
                )
                .children(
                    disk.selection_details()
                        .into_iter()
                        .map(|text| div().min_w_0().text_size(px(10.)).child(text)),
                )
                .child(
                    Button::new("map-trash")
                        .debug_selector(|| "map-trash".into())
                        .label("Review cleanup · X")
                        .rack(&t)
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.disk.as_mut().unwrap().request_trash(&row);
                            window.focus(&this.focus, cx);
                            cx.notify();
                        })),
                );
        } else if let Some(TileKind::Others { count, .. }) = &disk.map.selected {
            selection = selection
                .child(format!("Other · {count} items"))
                .child("Grouped items cannot be moved to Trash as one item.");
        } else {
            selection = selection.child("Click a tile or choose a folder below.");
        }
        let entries = disk.map.entries(root);
        let findings = disk.map.findings(root, folder.observed);
        let finding_rows = finding_locations(&findings);
        let has_findings = !finding_rows.is_empty();
        let finding_root = root.clone();
        let finding_base = folder.path.clone();
        let finding_cursor = disk.map.finding_cursor;
        let finding_scan_bytes = root.bytes;
        let finding_list = uniform_list(
            "disk-findings-rows",
            finding_rows.len(),
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let (finding_index, crumbs, child) = &finding_rows[index];
                        let finding = &findings[*finding_index];
                        let node = finding_root.resolve(crumbs).unwrap();
                        let display = if *child {
                            crumbs.as_slice()
                        } else {
                            finding.crumbs.as_slice()
                        };
                        let path = node_path(&finding_root, &finding_base, display).unwrap();
                        let shown_bytes = if *child { node.bytes } else { finding.bytes };
                        let reason = if *child {
                            "Matching old experiment · inspect before cleanup".to_string()
                        } else {
                            finding.reason()
                        };
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        let title = if !*child && !finding.children.is_empty() {
                            format!("{name} · old subtotal")
                        } else {
                            name.into_owned()
                        };
                        let colour = crate::palette::kind_style(&t, node.category, 0).strip;
                        let label = format!(
                            "{} · {} · {} · {}",
                            path.display(),
                            bytes(shown_bytes),
                            reason,
                            gtop_disk::classify::description(node)
                        );
                        let target = crumbs.clone();
                        div()
                            .id(("disk-finding", index))
                            .debug_selector(move || format!("disk-finding-{index}"))
                            .role(Role::ListItem)
                            .aria_label(label)
                            .aria_selected(finding_cursor == Some(index))
                            .h(px(76.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .border_1()
                            .border_color(rgb(if finding_cursor == Some(index) {
                                t.base.led
                            } else {
                                t.rule
                            }))
                            .bg(rgb(if finding_cursor == Some(index) {
                                t.selection
                            } else {
                                t.base.plate
                            }))
                            .px(px(if *child { 10. } else { 4. }))
                            .py(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(4.))
                                    .justify_between()
                                    .child(
                                        div().min_w_0().truncate().text_size(px(11.)).child(title),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .child(bytes(shown_bytes)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.silk_dim))
                                    .child(reason),
                            )
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .truncate()
                                    .child(path.display().to_string()),
                            )
                            .child(
                                div().h(px(3.)).w_full().bg(rgb(t.well)).child(
                                    div()
                                        .h_full()
                                        .w(relative(if finding_scan_bytes == 0 {
                                            0.
                                        } else {
                                            (shown_bytes as f32 / finding_scan_bytes as f32)
                                                .clamp(0., 1.)
                                        }))
                                        .bg(rgb(colour)),
                                ),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.disk.as_mut().unwrap().inspect_finding(target.clone());
                                    window.focus(&this.focus, cx);
                                    cx.notify();
                                }),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&disk.findings_scroll)
        .flex_1()
        .min_h_0();
        let selected = disk.map.selected.clone();
        let list = uniform_list(
            "map-folder-rows",
            entries.len(),
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let entry = &entries[index];
                        let kind = entry.kind.clone();
                        let active = selected.as_ref() == Some(&kind);
                        let other = matches!(kind, TileKind::Others { .. });
                        div()
                            .id(("map-entry", index))
                            .debug_selector(move || {
                                if other {
                                    "map-entry-other".into()
                                } else {
                                    format!("map-entry-{index}")
                                }
                            })
                            .role(Role::ListItem)
                            .aria_label(entry.label.clone())
                            .aria_selected(active)
                            .h(px(26.))
                            .flex_shrink_0()
                            .pl(px(4. + entry.depth as f32 * 10.))
                            .pr(px(4.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(11.))
                            .bg(rgb(if active { t.selection } else { t.base.plate }))
                            .child(entry.visible_label.as_ref().unwrap_or(&entry.label).clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.disk.as_mut().unwrap().map_select(kind.clone());
                                    window.focus(&this.focus, cx);
                                    cx.notify();
                                }),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&disk.entries_scroll)
        .flex_1()
        .min_h_0();
        div()
            .flex()
            .flex_col()
            .h_full()
            .min_h_0()
            .px(px(12.))
            .gap(px(6.))
            .child(selection)
            .child(crate::rack::label("WORTH A LOOK · W", &t))
            .when(has_findings, |this| {
                this.child(
                    div()
                        .id("disk-findings")
                        .debug_selector(|| "disk-findings".into())
                        .role(Role::List)
                        .flex()
                        .flex_col()
                        .h(px(76.))
                        .flex_shrink_0()
                        .child(finding_list),
                )
            })
            .when(!has_findings, |this| {
                this.child(
                    div()
                        .text_size(px(10.))
                        .child("No large inspection suggestions."),
                )
            })
            .child(crate::rack::label("FOLDERS AND FILES", &t))
            .child(
                div()
                    .id("map-folder-list")
                    .debug_selector(|| "map-folder-list".into())
                    .role(Role::List)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(52.))
                    .child(list),
            )
            .child(self.disk_volume_readout())
    }

    fn disk_volume_readout(&self) -> Stateful<Div> {
        let t = self.draft.unwrap_or(self.settings.base()).tokens();
        let disk = self.disk.as_ref().unwrap();
        let volume = disk.volume.as_ref();
        let space = volume.and_then(|v| v.space);
        let identity = volume.map_or("Unknown", |v| v.identity_label());
        let identity_selector = identity.to_string();
        let space_selector = space.map_or_else(
            || "Free Unknown · Used Unknown · Total Unknown".into(),
            |v| {
                format!(
                    "{} free · {} used · {} total",
                    bytes(v.available),
                    bytes(v.used()),
                    bytes(v.total)
                )
            },
        );
        let free = space.map_or_else(
            || "Unknown".into(),
            |v| format!("{} free", bytes(v.available)),
        );
        div()
            .id("disk-volume")
            .debug_selector(|| "disk-volume".into())
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .border_t_1()
            .border_color(rgb(t.rule))
            .py(px(8.))
            .child(crate::rack::label("SCAN VOLUME", &t))
            .child(
                div()
                    .id("disk-volume-identity")
                    .debug_selector(move || identity_selector.clone())
                    .role(Role::Label)
                    .aria_label(identity.to_string())
                    .truncate()
                    .text_size(px(10.))
                    .child(identity.to_string()),
            )
            .child(crate::rack::lit(free, 22., false, &t))
            .child(
                div()
                    .id("disk-volume-space")
                    .debug_selector(move || space_selector.clone())
                    .role(Role::Label)
                    .aria_label(space.map_or_else(
                        || "Free Unknown · Used Unknown · Total Unknown".into(),
                        |v| {
                            format!(
                                "{} free · {} used · {} total",
                                bytes(v.available),
                                bytes(v.used()),
                                bytes(v.total)
                            )
                        },
                    ))
                    .text_size(px(10.))
                    .child(space.map_or_else(
                        || "Used Unknown · Total Unknown".into(),
                        |v| format!("{} used · {} total", bytes(v.used()), bytes(v.total)),
                    )),
            )
    }
}

#[cfg(all(test, target_os = "macos"))]
pub(crate) fn capture_test_build(output: PathBuf) {
    tests::capture(output);
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    use std::{fs, time::Duration};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "gtop-treemap-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir_all(path.join("projects/gtop/target")).unwrap();
            fs::write(path.join("projects/gtop/target/binary"), vec![1; 2 << 20]).unwrap();
            fs::write(path.join("projects/gtop/target/symbols"), vec![1; 1 << 20]).unwrap();
            fs::write(path.join("projects/gtop/equal-a"), vec![1; 128 << 10]).unwrap();
            fs::write(path.join("projects/gtop/equal-b"), vec![1; 128 << 10]).unwrap();
            fs::write(path.join("projects/gtop/zero"), []).unwrap();
            fs::create_dir_all(path.join("tiny")).unwrap();
            for i in 0..160 {
                fs::write(path.join("tiny").join(format!("file-{i:03}")), [1; 4096]).unwrap();
            }
            fs::create_dir_all(path.join("a-very-long-directory-name-".repeat(7))).unwrap();
            fs::write(
                path.join("a-very-long-directory-name-".repeat(7))
                    .join("document"),
                vec![1; 512 << 10],
            )
            .unwrap();
            fs::create_dir_all(path.join("unknown")).unwrap();
            fs::write(path.join("unknown/observed"), vec![1; 32 << 10]).unwrap();
            Self(path.canonicalize().unwrap())
        }
        fn shared_pair() -> Self {
            let path = std::env::temp_dir().join(format!(
                "gtop-treemap-shared-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("a"), [1; 4096]).unwrap();
            fs::hard_link(path.join("a"), path.join("b")).unwrap();
            Self(path.canonicalize().unwrap())
        }
        fn disk(&self) -> Disk {
            let mut disk = Disk::with_home(self.0.clone());
            wait_folder(&mut disk, &self.0);
            let folder = disk.folder.as_mut().unwrap();
            let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
            let unknown = root
                .children
                .iter_mut()
                .find(|node| &*node.name == "unknown")
                .unwrap();
            unknown.complete = false;
            unknown.unreadable = 1;
            folder.errors = 1;
            disk
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn wait_folder(disk: &mut Disk, path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            disk.consume_mailbox();
            if disk
                .folder
                .as_ref()
                .is_some_and(|folder| folder.path == path && folder.state == ScanState::Complete)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "folder scan did not finish: {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn init(cx: &mut App) {
        gpui_component::init(cx);
        crate::theme::init(cx);
    }

    fn open_control(visual: &mut VisualTestContext, monitor: &Entity<Monitor>, selector: &str) {
        let trigger = match selector {
            "map-depth-less" | "map-depth-more" | "map-reset" | "map-hidden" | "map-apparent" => {
                "controls-view"
            }
            "map-choose-folder" => "controls-source",
            _ => return,
        };
        let bounds = visual.debug_bounds(trigger).unwrap();
        visual.simulate_click(bounds.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[gpui::test]
    async fn kinds_narrow_cloud_tile_keeps_coverage_outside_filename(cx: &mut TestAppContext) {
        cx.update(init);
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(kinds_snapshot_disk());
            monitor
        });
        for (width, height) in [(1200., 720.), (1480., 930.)] {
            visual.simulate_resize(size(px(width), px(height)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                let frame = disk.map.frame.borrow();
                let paint = disk.paint.borrow();
                let root = frame.root.as_ref().unwrap();
                let cloud = frame
                    .tiles
                    .iter()
                    .find(|tile| {
                        root.resolve(tile.crumbs())
                            .is_some_and(|node| &*node.name == "CloudStorage")
                    })
                    .unwrap();
                let (_, tag, mask) = paint
                    .coverage_labels
                    .iter()
                    .find(|(kind, _, _)| *kind == cloud.kind)
                    .unwrap();
                assert!(tag.starts_with("CLOUD"));
                assert!(mask.size.width >= px(44.));
            });
        }
        monitor.update(visual, |monitor, _| monitor.disk = None);
    }

    #[gpui::test]
    async fn shared_hardlink_tile_shows_counted_elsewhere_in_files_mode(cx: &mut TestAppContext) {
        cx.update(init);
        let fixture = Fixture::shared_pair();
        let mut disk = Disk::with_home(fixture.0.clone());
        wait_folder(&mut disk, &fixture.0);
        disk.map.mode = Mode::Files;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let frame = disk.map.frame.borrow();
            let paint = disk.paint.borrow();
            let root = frame.root.as_ref().unwrap();
            let (index, shared) = root
                .children
                .iter()
                .enumerate()
                .find(|(_, node)| node.shared)
                .unwrap();
            assert_eq!(shared.bytes, 0);
            assert_eq!(shared.files, 1);
            let kind = TileKind::Node {
                crumbs: vec![index],
            };
            let (_, label, _) = paint
                .coverage_labels
                .iter()
                .find(|(tile, _, _)| *tile == kind)
                .unwrap();
            assert!(label.starts_with("SHARED · 1 files"), "{label}");
        });
        monitor.update(visual, |monitor, _| monitor.disk = None);
        drop(fixture);
    }

    #[gpui::test]
    async fn kinds_palette_changes_repaint_without_rescan_and_keep_focus_then_settle(
        cx: &mut TestAppContext,
    ) {
        cx.update(init);
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(kinds_snapshot_disk());
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("map-kind-legend").is_some());
        let original = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            (
                disk.folder
                    .as_ref()
                    .unwrap()
                    .hierarchy
                    .as_ref()
                    .unwrap()
                    .clone(),
                disk.generation(),
            )
        });
        let click = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let frame = disk.map.frame.borrow();
            let paint = disk.paint.borrow();
            let tile = frame
                .tiles
                .iter()
                .find(|tile| {
                    tile.crumbs().len() > 1
                        && original
                            .0
                            .resolve(tile.crumbs())
                            .is_some_and(|node| &*node.name == "target")
                })
                .unwrap();
            let band = tile.header.unwrap_or(tile.rect);
            paint.origin + point(px(band.x + band.w / 2.), px(band.y + band.h / 2.))
        });
        visual.simulate_click(click, Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let stable = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            disk.paint
                .borrow()
                .painted
                .iter()
                .find(|tile| {
                    Some(&tile.0) != disk.map.selected.as_ref()
                        && original
                            .0
                            .resolve(match &tile.0 {
                                TileKind::Node { crumbs } => crumbs,
                                _ => return false,
                            })
                            .is_some()
                })
                .unwrap()
                .clone()
        });
        monitor.update(visual, |monitor, cx| {
            monitor.settings.active = 4;
            cx.notify();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(Arc::ptr_eq(
                &original.0,
                disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap()
            ));
            assert_eq!(original.1, disk.generation());
            let frame = disk.map.frame.borrow();
            let paint = disk.paint.borrow();
            let witness = paint
                .painted
                .iter()
                .find(|tile| tile.0 == stable.0)
                .unwrap();
            let layout = frame
                .tiles
                .iter()
                .find(|tile| tile.kind == stable.0)
                .unwrap();
            let node = original.0.resolve(layout.crumbs()).unwrap();
            let expected = crate::palette::kind_style(
                &crate::palette::presets()[4].base.tokens(),
                node.category,
                layout.depth as usize,
            )
            .fill;
            assert_eq!(
                witness.3, expected,
                "unselected tile must use the new palette"
            );
            assert_ne!(stable.3, witness.3);
            assert!(disk.selection_details()[4].contains("build output"));
            let frame = disk.map.frame.borrow();
            let paint = disk.paint.borrow();
            assert!(!paint.hatched.is_empty());
            for (kind, clip) in &paint.hatched {
                let tile = paint.painted.iter().find(|tile| &tile.0 == kind).unwrap();
                let inset = tile.1.inset(1.);
                let expected = Bounds::new(
                    paint.origin + point(px(inset.x), px(inset.y)),
                    size(px(inset.w), px(inset.h)),
                );
                for (actual, expected) in [
                    (clip.left(), expected.left()),
                    (clip.top(), expected.top()),
                    (clip.right(), expected.right()),
                    (clip.bottom(), expected.bottom()),
                ] {
                    assert!(
                        (f32::from(actual) - f32::from(expected)).abs() < 0.0001,
                        "applied hatch mask differs: {clip:?} vs {expected:?}"
                    );
                }
                let layout_tile = frame.tiles.iter().find(|tile| &tile.kind == kind).unwrap();
                let node = original.0.resolve(layout_tile.crumbs()).unwrap();
                assert!(!node.in_cloud);
                assert!(node.reclaim.is_some());
            }
            for name in ["target", "CloudStorage"] {
                let index = original
                    .0
                    .children
                    .iter()
                    .position(|node| &*node.name == name)
                    .unwrap();
                assert!(!paint.hatched.iter().any(|(kind, _)| *kind
                    == TileKind::Node {
                        crumbs: vec![index]
                    }));
            }
            let entries = disk.map.entries(&original.0);
            for entry in entries.iter() {
                if let TileKind::Node { crumbs } = &entry.kind {
                    assert!(!entry
                        .visible_label
                        .as_ref()
                        .unwrap()
                        .contains("inspect before cleanup"));
                    assert!(entry.label.contains(&gtop_disk::classify::description(
                        original.0.resolve(crumbs).unwrap()
                    )));
                }
            }
        });
        visual.run_until_parked();
        // Public key dispatch draws dirty windows before it delivers the unhandled key.
        for _ in 0..3 {
            visual.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("f24").unwrap(),
            });
            visual.run_until_parked();
        }
        let before = monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().paint.borrow().paint_count
        });
        for _ in 0..120 {
            visual.update(|window, cx| assert_eq!(window.simulate_next_frame(cx), 0));
            visual.executor().advance_clock(Duration::from_millis(16));
            visual.run_until_parked();
            visual.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("f24").unwrap(),
            });
            visual.run_until_parked();
        }
        assert_eq!(
            before,
            monitor.read_with(visual, |monitor, _| monitor
                .disk
                .as_ref()
                .unwrap()
                .paint
                .borrow()
                .paint_count)
        );
        monitor.update(visual, |monitor, _| monitor.disk = None);
    }

    #[gpui::test]
    async fn fix1_filter_cache_age_and_painted_zoom(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = age_snapshot_disk();
        disk.map.mode = Mode::Age;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        monitor.read_with(visual, |monitor, _| {
            let t = monitor.settings.base().tokens();
            let disk = monitor.disk.as_ref().unwrap();
            let paint = disk.paint.borrow();
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            for (index, label, fill) in [
                (0, "Today", t.selection),
                (
                    1,
                    "This week",
                    crate::palette::mix(t.base.led, t.well, 0.16),
                ),
                (
                    2,
                    "This month",
                    crate::palette::mix(t.base.led, t.well, 0.1),
                ),
                (3, "Unknown age", t.base.plate),
            ] {
                let kind = TileKind::Node {
                    crumbs: vec![index],
                };
                let painted = paint.painted.iter().find(|tile| tile.0 == kind).unwrap();
                assert!(
                    painted.2.contains(label),
                    "{}: {}",
                    root.children[index].name,
                    painted.2
                );
                assert_eq!(painted.3, fill, "age fill {label}");
            }
        });
        for key in ["/", "n", "o", "m", "a", "t", "c", "h", "enter", "/", "z"] {
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let searches = monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().map.filter_searches.get()
        });
        for _ in 0..5 {
            monitor.update(visual, |_, cx| cx.notify());
            visual.update(|window, cx| window.draw(cx).clear(cx));
        }
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(
                monitor.disk.as_ref().unwrap().map.filter_searches.get(),
                searches,
                "unchanged redraw searches"
            )
        });
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            let root = disk
                .folder
                .as_ref()
                .unwrap()
                .hierarchy
                .as_ref()
                .unwrap()
                .clone();
            disk.map.filter.push_str("-edited");
            disk.map.matches(&root);
            assert_eq!(disk.map.filter_searches.get(), searches + 1);
            disk.map.mode = Mode::Files;
            disk.map.matches(&root);
            assert_eq!(disk.map.filter_searches.get(), searches + 2);
            disk.map.mode = Mode::Age;
            let changed_tree = Arc::new((*root).clone());
            disk.map.matches(&changed_tree);
            assert_eq!(disk.map.filter_searches.get(), searches + 3);
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let (origin, extent) = monitor.read_with(visual, |monitor, _| {
            let frame = monitor.disk.as_ref().unwrap().map.frame.borrow();
            let paint = monitor.disk.as_ref().unwrap().paint.borrow();
            (paint.origin, frame.size)
        });
        let pointer = origin + point(px(extent.0 * 0.23), px(extent.1 * 0.31));
        for (shift, delta) in [
            (false, point(px(0.), px(220.))),
            (true, point(px(37.), px(-11.))),
        ] {
            visual.update(|window, cx| {
                window.dispatch_event(
                    ScrollEvent {
                        position: pointer,
                        delta: ScrollDelta::Pixels(delta),
                        modifiers: Modifiers {
                            shift,
                            ..Default::default()
                        },
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }
                    .to_platform_input(),
                    cx,
                );
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
            });
        }
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let points = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let frame = disk.map.frame.borrow();
            let paint = disk.paint.borrow();
            let scale = (220f32 * 0.002).exp();
            assert!((disk.map.viewport.scale - scale).abs() < 0.0001);
            let anchor_x = extent.0 * 0.23;
            let anchor_y = extent.1 * 0.31;
            assert!((disk.map.viewport.x - (anchor_x * (1. - scale) + 37.)).abs() < 0.001);
            assert!((disk.map.viewport.y - (anchor_y * (1. - scale) - 11.)).abs() < 0.001);
            for (kind, rect, _, _) in &paint.painted {
                let old = frame
                    .tiles
                    .iter()
                    .find(|tile| &tile.kind == kind)
                    .unwrap()
                    .rect;
                assert!((rect.x - (old.x * scale + anchor_x * (1. - scale) + 37.)).abs() < 0.001);
                assert!((rect.w - old.w * scale).abs() < 0.001);
                assert!((rect.y - (old.y * scale + anchor_y * (1. - scale) - 11.)).abs() < 0.001);
                assert!((rect.h - old.h * scale).abs() < 0.001);
            }
            let mut points = Vec::new();
            for y in (5..extent.1 as usize).step_by(13) {
                for x in (5..extent.0 as usize).step_by(13) {
                    let expected = paint
                        .painted
                        .iter()
                        .rev()
                        .find(|tile| tile.1.contains(x as f32, y as f32));
                    if let Some(expected) = expected {
                        let old = treemap::hit(&frame.tiles, x as f32, y as f32);
                        if old.is_none_or(|old| old.kind != expected.0) {
                            points.push((
                                origin + point(px(x as f32), px(y as f32)),
                                expected.0.clone(),
                            ));
                            if points.len() == 3 {
                                return points;
                            }
                        }
                    }
                }
            }
            points
        });
        assert_eq!(points.len(), 3, "clicks must cross old paint boundaries");
        for (point, expected) in points {
            visual.simulate_click(point, Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.read_with(visual, |monitor, _| {
                assert_eq!(monitor.disk.as_ref().unwrap().map.selected, Some(expected))
            });
        }
    }

    #[gpui::test]
    async fn fix1_list_boundaries_leave_focus_and_escape_returns(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
        disk.map.selected = disk
            .map
            .entries(root)
            .last()
            .map(|entry| entry.kind.clone());
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_keystrokes("tab");
        visual.update(|window, cx| {
            assert_ne!(
                window.focused(cx),
                Some(monitor.read(cx).focus.clone()),
                "Tab leaves final row"
            )
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            disk.map.selected = disk
                .map
                .entries(root)
                .first()
                .map(|entry| entry.kind.clone());
        });
        visual.simulate_keystrokes("shift-tab");
        visual.update(|window, cx| {
            assert_ne!(
                window.focused(cx),
                Some(monitor.read(cx).focus.clone()),
                "Shift-Tab leaves first row"
            )
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
    }

    #[gpui::test]
    async fn fix1_hundreds_of_siblings_scroll_by_key_and_pointer(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let (sender, pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        let mut parent = Node::directory("root");
        parent.children = (0..400)
            .map(|index| {
                let mut node = Node::directory(format!("sibling-{index:03}-long-directory-name"));
                node.children
                    .push(Node::entry("file", gtop_disk::tree::NodeKind::File, 4096));
                gtop_disk::tree::aggregate(&mut node, Metric::Bytes);
                node
            })
            .collect();
        gtop_disk::tree::aggregate(&mut parent, Metric::Bytes);
        disk.map.scan_root = Some(("/Users/demo".into(), Arc::new(parent.clone())));
        disk.map.siblings =
            Some(Path::new("/Users/demo").join(parent.children[0].filesystem_name()));
        let last = Path::new("/Users/demo").join(parent.children[399].filesystem_name());
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let canvas = visual.debug_bounds("disk-treemap").unwrap();
        assert!(
            canvas.size.height > px(100.),
            "sibling choices must leave the canvas usable"
        );
        let menu = visual.debug_bounds("map-sibling-menu").unwrap();
        assert!(menu.size.height <= px(160.));
        for _ in 0..399 {
            visual.simulate_keystrokes("down");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let last_bounds = visual.debug_bounds("map-sibling-entry-399").unwrap();
        assert!(last_bounds.top() >= menu.top() && last_bounds.bottom() <= menu.bottom());
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        let Command::Browse(path, ..) = pending.recv().unwrap() else {
            panic!("browse")
        };
        assert_eq!(path, last);
        monitor.update(visual, |monitor, cx| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.map.siblings = Some("/Users/demo/sibling-000-long-directory-name".into());
            disk.map.sibling_index = 0;
            disk.siblings_scroll
                .scroll_to_item(0, ScrollStrategy::Nearest);
            cx.notify();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.update(|window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position: menu.center(),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-20000.))),
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let last_bounds = visual.debug_bounds("map-sibling-entry-399").unwrap();
        assert!(last_bounds.top() >= menu.top() && last_bounds.bottom() <= menu.bottom());
        visual.simulate_click(last_bounds.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        let Command::Browse(path, ..) = pending.recv().unwrap() else {
            panic!("browse")
        };
        assert_eq!(path, last);
    }

    #[gpui::test]
    async fn fix1_filter_preview_changes_only_highlights(cx: &mut TestAppContext) {
        cx.update(init);
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(snapshot_disk());
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let rectangles = |visual: &gpui::VisualTestContext| {
            monitor.read_with(visual, |monitor, _| {
                monitor
                    .disk
                    .as_ref()
                    .unwrap()
                    .map
                    .frame
                    .borrow()
                    .tiles
                    .iter()
                    .map(|tile| (tile.kind.clone(), tile.rect))
                    .collect::<Vec<_>>()
            })
        };
        let unfiltered = rectangles(visual);
        for key in ["/", "t", "a", "r", "g", "e", "t"] {
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(rectangles(visual), unfiltered);
        }
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let applied_rectangles = rectangles(visual);
        assert_ne!(applied_rectangles, unfiltered);
        for key in ["/", "z", "backspace"] {
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(
                rectangles(visual),
                applied_rectangles,
                "editing an applied query previews without filtering geometry"
            );
        }
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(rectangles(visual), unfiltered);
    }

    #[test]
    fn fix1_terminal_folder_reply_keeps_previous_label() {
        for state in [
            ScanState::Cancelled,
            ScanState::Failed("root missing".into()),
        ] {
            let mut disk = snapshot_disk();
            let (sender, _pending) = mpsc::sync_channel(4);
            disk.sender = sender;
            disk.change_scan_option(true);
            let mut failed = disk.folder.clone().unwrap();
            failed.hierarchy = None;
            failed.state = state.clone();
            disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, failed));
            assert!(disk.consume_mailbox());
            assert_eq!(disk.folder.as_ref().unwrap().state, state);
            assert!(disk.folder.as_ref().unwrap().hierarchy.is_some());
            assert!(disk.status.starts_with("Previous result"));
            assert!(!disk.status.contains("Scanning"));
        }
        let mut disk = snapshot_disk();
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        disk.start("/new-root".into(), false);
        disk.mailbox.lock().unwrap().outcome.push_back((
            disk.generation(),
            0,
            ScanReply::Outcome(ScanState::Cancelled),
        ));
        disk.consume_mailbox();
        assert_eq!(disk.status, "Scan cancelled.");
        assert!(disk.folder.is_none());
    }

    #[test]
    fn fix1_reopening_filter_keeps_preview_geometry() {
        let mut disk = snapshot_disk();
        disk.key("/");
        disk.key("t");
        disk.key("enter");
        disk.key("/");
        disk.key("z");
        assert!(disk.map.filtering);
        assert!(disk.map.applied);
        assert_eq!(disk.map.committed_filter, "t");
        assert_eq!(disk.map.filter, "tz");
    }

    #[test]
    fn fix1_filtered_list_has_no_obsolete_other() {
        let mut disk = snapshot_disk();
        disk.map.filter = "file-159".into();
        disk.map.committed_filter = disk.map.filter.clone();
        disk.map.applied = true;
        let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
        let rows = disk.map.entries(root);
        assert!(!rows
            .iter()
            .any(|row| matches!(row.kind, TileKind::Others { .. })));
        assert!(rows.iter().any(|row| row.label.contains("file-159")));
    }

    #[test]
    fn fix3_other_reports_only_tail_bytes_in_each_mode() {
        let mut disk = snapshot_disk();
        for mode in [Mode::Size, Mode::Files, Mode::Age] {
            for filter in ["", "file-"] {
                disk.map.mode = mode;
                disk.map.filter = filter.into();
                disk.map.committed_filter = filter.into();
                disk.map.applied = !filter.is_empty();
                disk.map.listing.borrow_mut().take();
                let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
                let rows = disk.map.entries(root);
                let other = rows
                    .iter()
                    .find(|row| matches!(row.kind, TileKind::Others { .. }))
                    .expect("tiny folder has an Other row");
                assert_eq!(
                    other.label, "Other · 64 items · 262.1 KB",
                    "mode {mode:?}, filter {filter:?}"
                );
            }
        }
    }

    #[test]
    fn fix3_partial_other_reports_only_matched_tail_bytes() {
        use gtop_disk::tree::{aggregate, NodeKind};

        let mut root = Node::directory("Home");
        for index in 0..97 {
            let mut directory = Node::directory(format!("directory-{index:02}"));
            directory.children = vec![
                Node::entry("matching-file", NodeKind::File, 4096),
                Node::entry("unmatched-file", NodeKind::File, 1 << 20),
            ];
            aggregate(&mut directory, Metric::Bytes);
            root.children.push(directory);
        }
        aggregate(&mut root, Metric::Bytes);
        let root = Arc::new(root);
        let mut disk = snapshot_disk();
        disk.map.mode = Mode::Size;
        disk.map.filter = "matching-file".into();
        disk.map.committed_filter = disk.map.filter.clone();
        disk.map.applied = true;
        disk.map.listing.borrow_mut().take();

        let rows = disk.map.entries(&root);
        let other = rows
            .iter()
            .find(|row| matches!(row.kind, TileKind::Others { .. }))
            .expect("the 97th matching directory is in Other");
        assert_eq!(other.label, "Other · 1 items · 4.1 KB");
    }

    #[gpui::test]
    async fn fix2_filtered_zero_byte_match_stays_keyboard_reachable(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let target = vec![0, 0, 3];
        for mode in [Mode::Size, Mode::Files, Mode::Age] {
            disk.map.mode = mode;
            disk.map.filter = "zero".into();
            disk.map.committed_filter = "zero".into();
            disk.map.applied = true;
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            let rows = disk.map.entries(root);
            assert!(
                rows.iter().any(|row| {
                    matches!(&row.kind, TileKind::Node { crumbs } if crumbs == &target)
                }),
                "zero-byte match missing in {mode:?}"
            );
        }
        disk.map.mode = Mode::Size;
        disk.map.listing.borrow_mut().take();
        let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
        let expected = disk.map.entries(root).len();
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for _ in 0..expected {
            visual.simulate_keystrokes("tab");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            let selected = disk.map.selected.as_ref().unwrap();
            assert!(matches!(selected, TileKind::Node { crumbs } if crumbs == &target));
            assert!(disk.map.entries(root).iter().any(|row| {
                matches!(&row.kind, TileKind::Node { crumbs } if crumbs == &target)
            }));
        });
    }

    #[gpui::test]
    async fn fix2_successful_scans_clear_rendered_scanning_status(cx: &mut TestAppContext) {
        cx.update(init);
        let fixture = Fixture::new();
        let root = fixture.0.clone();
        let disk_root = root.clone();
        let (monitor, visual) = cx.add_window_view(move |window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(Disk::with_home(disk_root));
            monitor.disk.as_mut().unwrap().open = true;
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        for scan in 0..2 {
            if scan == 1 {
                monitor.update(visual, |monitor, _| {
                    let disk = monitor.disk.as_mut().unwrap();
                    disk.change_scan_option(true);
                    assert!(disk.map.previous_result);
                    assert!(disk.status.starts_with("Previous result"));
                    assert!(disk.status.contains("Scanning"));
                });
            }
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let complete = monitor.update(visual, |monitor, _| {
                    let disk = monitor.disk.as_mut().unwrap();
                    disk.consume_mailbox();
                    disk.session
                        .as_ref()
                        .is_some_and(|session| session.outcome == Some(ScanState::Complete))
                        && disk.folder.as_ref().is_some_and(|folder| {
                            folder.path == root && folder.state == ScanState::Complete
                        })
                });
                visual.update(|window, cx| window.draw(cx).clear(cx));
                if complete {
                    break;
                }
                assert!(Instant::now() < deadline, "scan did not complete");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(visual.debug_bounds("disk-status").is_some());
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert!(disk.status.is_empty(), "rendered status: {}", disk.status);
                assert!(disk.folder.as_ref().unwrap().path == root);
            });
        }
    }

    #[gpui::test]
    async fn fix3_option_rescan_without_previous_hierarchy_clears_status(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let mut completed_folder = disk.folder.take().unwrap();
        completed_folder.state = ScanState::Complete;
        disk.session.as_mut().unwrap().outcome = None;
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        disk.status = "Scanning…".into();

        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_keystrokes("v");
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let hidden_button = visual.debug_bounds("map-hidden").unwrap();
        visual.simulate_click(hidden_button.center(), Modifiers::default());
        let generation = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(!disk.map.previous_result);
            assert!(disk.status.contains("Scanning with new options"));
            disk.generation()
        });
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            let mut mailbox = disk.mailbox.lock().unwrap();
            mailbox.folder = Some((generation, 0, completed_folder));
            mailbox
                .outcome
                .push_back((generation, 0, ScanReply::Outcome(ScanState::Complete)));
            drop(mailbox);
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("disk-status").is_some());
        monitor.read_with(visual, |monitor, _| {
            assert!(monitor.disk.as_ref().unwrap().status.is_empty());
        });
    }

    #[gpui::test]
    async fn fix4_cancel_after_progress_folder_reports_cancelled(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let mut progress = disk.folder.clone().unwrap();
        progress.hierarchy = None;
        progress.state = ScanState::Scanning;
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let rescan = visual.debug_bounds("disk-rescan").unwrap();
        visual.simulate_click(rescan.center(), Modifiers::default());
        let generation = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert_eq!(disk.status, "Scanning…");
            disk.generation()
        });
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.mailbox.lock().unwrap().folder = Some((generation, 0, progress.clone()));
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.folder.as_ref().unwrap().hierarchy.is_none());
            assert!(!disk.map.previous_result);
        });
        let cancel_button = visual.debug_bounds("disk-cancel").unwrap();
        visual.simulate_click(cancel_button.center(), Modifiers::default());
        let cancel = monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().cancel.clone()
        });
        assert!(cancel.load(Ordering::Relaxed));
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            let mut terminal = progress;
            terminal.state = ScanState::Cancelled;
            let generation = disk.generation();
            let mut mailbox = disk.mailbox.lock().unwrap();
            mailbox.folder = Some((generation, 0, terminal));
            mailbox
                .outcome
                .push_back((generation, 0, ScanReply::Outcome(ScanState::Cancelled)));
            drop(mailbox);
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("disk-status").is_some());
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(monitor.disk.as_ref().unwrap().status, "Scan cancelled.");
        });
    }

    #[gpui::test]
    async fn fix4_cancel_after_hidden_rescan_progress_reports_cancelled(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let mut progress = disk.folder.clone().unwrap();
        progress.hierarchy = None;
        progress.state = ScanState::Scanning;
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let rescan = visual.debug_bounds("disk-rescan").unwrap();
        visual.simulate_click(rescan.center(), Modifiers::default());
        let first_generation = monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().generation()
        });
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.mailbox.lock().unwrap().folder = Some((first_generation, 0, progress.clone()));
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.folder.as_ref().unwrap().hierarchy.is_none());
            assert!(!disk.map.previous_result);
        });
        visual.simulate_keystrokes("v");
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let hidden = visual.debug_bounds("map-hidden").unwrap();
        visual.simulate_click(hidden.center(), Modifiers::default());
        let generation = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.generation() > first_generation);
            assert!(disk.status.contains("Scanning with new options"));
            disk.generation()
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let cancel_button = visual.debug_bounds("disk-cancel").unwrap();
        visual.simulate_click(cancel_button.center(), Modifiers::default());
        assert!(monitor.read_with(visual, |monitor, _| {
            monitor
                .disk
                .as_ref()
                .unwrap()
                .cancel
                .load(Ordering::Relaxed)
        }));
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            let mut terminal = progress;
            terminal.state = ScanState::Cancelled;
            let mut mailbox = disk.mailbox.lock().unwrap();
            mailbox.folder = Some((generation, 0, terminal));
            mailbox
                .outcome
                .push_back((generation, 0, ScanReply::Outcome(ScanState::Cancelled)));
            drop(mailbox);
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("disk-status").is_some());
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(monitor.disk.as_ref().unwrap().status, "Scan cancelled.");
        });
    }

    #[gpui::test]
    async fn fix4_failure_after_progress_folder_reports_failure(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let mut progress = disk.folder.clone().unwrap();
        progress.hierarchy = None;
        progress.state = ScanState::Scanning;
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let rescan = visual.debug_bounds("disk-rescan").unwrap();
        visual.simulate_click(rescan.center(), Modifiers::default());
        let generation = monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().generation()
        });
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.mailbox.lock().unwrap().folder = Some((generation, 0, progress.clone()));
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("disk-status").is_some());
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.folder.as_ref().unwrap().hierarchy.is_none());
            assert!(!disk.map.previous_result);
        });
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            let error = "disk vanished";
            let mut terminal = progress;
            terminal.state = ScanState::Failed(error.into());
            let mut mailbox = disk.mailbox.lock().unwrap();
            mailbox.folder = Some((generation, 0, terminal));
            mailbox.outcome.push_back((
                generation,
                0,
                ScanReply::Outcome(ScanState::Failed(error.into())),
            ));
            drop(mailbox);
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("disk-status").is_some());
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(
                monitor.disk.as_ref().unwrap().status,
                "Scan failed: disk vanished"
            );
        });
    }

    #[gpui::test]
    async fn fix4_top_disk_entry_opens_disk_and_keeps_treemap_focus(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        disk.open = false;
        let (sender, _pending) = mpsc::sync_channel(4);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("disk-open-hint").is_some());
        let disk_entry = visual.debug_bounds("disk-open").unwrap();
        visual.simulate_click(disk_entry.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        assert!(monitor.read_with(visual, |monitor, _| { monitor.disk.as_ref().unwrap().open }));
        visual.simulate_keystrokes("m");
        assert!(monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().map.mode == Mode::Files
        }));
    }

    #[test]
    fn fix1_rejected_history_preserves_next_destination() {
        let mut disk = snapshot_disk();
        let (sender, pending) = mpsc::sync_channel(1);
        disk.sender = sender;
        for path in ["/Users/demo/a", "/Users/demo/b", "/Users/demo/c"] {
            disk.map_visit(path.into());
        }
        disk.sender
            .try_send(Command::Browse(
                "/busy".into(),
                0,
                1,
                1,
                disk.cancel.clone(),
            ))
            .unwrap();
        disk.map_travel(false);
        pending.recv().unwrap();
        disk.map_travel(false);
        let Command::Browse(path, ..) = pending.recv().unwrap() else {
            panic!("browse")
        };
        assert_eq!(path, Path::new("/Users/demo/b"));
    }

    #[test]
    fn fix1_terminal_replacement_reports_failure_and_cancel() {
        for state in [
            ScanState::Failed("root missing".into()),
            ScanState::Cancelled,
        ] {
            let mut disk = snapshot_disk();
            let (sender, _pending) = mpsc::sync_channel(4);
            disk.sender = sender;
            disk.change_scan_option(true);
            let generation = disk.generation();
            disk.mailbox.lock().unwrap().outcome.push_back((
                generation,
                0,
                ScanReply::Outcome(state.clone()),
            ));
            disk.consume_mailbox();
            assert!(!disk.status.contains("Scanning"), "{}", disk.status);
            assert!(disk.status.contains("Previous result"), "{}", disk.status);
            assert!(
                disk.status
                    .contains(if matches!(state, ScanState::Cancelled) {
                        "cancelled"
                    } else {
                        "root missing"
                    }),
                "{}",
                disk.status
            );
        }
    }

    #[test]
    fn fix1_closed_cancel_reply_preserves_restart_selection() {
        use std::os::unix::ffi::OsStringExt;
        let mut disk = snapshot_disk();
        let root = Arc::make_mut(disk.folder.as_mut().unwrap().hierarchy.as_mut().unwrap());
        let node = &mut root.children[0].children[0].children[0].children[0];
        node.inode = Some((42, std::num::NonZeroU64::new(99).unwrap()));
        node.raw_name =
            Some(std::ffi::OsString::from_vec(b"binary-\xff".to_vec()).into_boxed_os_str());
        disk.map_select(TileKind::Node {
            crumbs: vec![0, 0, 0, 0],
        });
        let selected = disk.map_row().unwrap();
        let complete = disk.folder.clone().unwrap();
        let (sender, _pending) = mpsc::sync_channel(8);
        disk.sender = sender;
        disk.start_over();
        disk.close();
        let mut cancelled = complete.clone();
        Arc::make_mut(cancelled.hierarchy.as_mut().unwrap())
            .children
            .clear();
        cancelled.state = ScanState::Cancelled;
        {
            let mut mailbox = disk.mailbox.lock().unwrap();
            mailbox.folder = Some((disk.generation(), 0, cancelled));
            mailbox.outcome.push_back((
                disk.generation(),
                0,
                ScanReply::Outcome(ScanState::Cancelled),
            ));
        }
        disk.consume_mailbox();
        disk.reopen(std::time::Instant::now(), false);
        disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, complete));
        assert!(disk.consume_mailbox());
        let restored = disk
            .map_row()
            .expect("restart must restore the selected item");
        assert_eq!(restored.path, selected.path);
        assert_eq!(restored.identity, selected.identity);
    }

    #[test]
    fn fix1_replacement_scan_restores_selection() {
        for option in [false, true] {
            let mut disk = snapshot_disk();
            let root = Arc::make_mut(disk.folder.as_mut().unwrap().hierarchy.as_mut().unwrap());
            root.children[0].inode = Some((42, std::num::NonZeroU64::new(99).unwrap()));
            disk.map_select(TileKind::Node { crumbs: vec![0] });
            let selected = disk.map_row().unwrap();
            let mut replacement = disk.folder.clone().unwrap();
            Arc::make_mut(replacement.hierarchy.as_mut().unwrap())
                .children
                .reverse();
            let (sender, _pending) = mpsc::sync_channel(4);
            disk.sender = sender;
            if option {
                disk.change_scan_option(true);
            } else {
                disk.start_over();
                disk.start_over();
            }
            let mut starting = replacement.clone();
            starting.state = ScanState::Scanning;
            starting.hierarchy = None;
            disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, starting));
            assert!(disk.consume_mailbox());
            let mut partial = replacement.clone();
            Arc::make_mut(partial.hierarchy.as_mut().unwrap())
                .children
                .clear();
            partial.state = ScanState::Scanning;
            disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, partial));
            assert!(disk.consume_mailbox());
            assert!(disk.map.selected.is_none());
            disk.mailbox.lock().unwrap().folder = Some((disk.generation(), 0, replacement));
            assert!(disk.consume_mailbox());
            let restored = disk
                .map_row()
                .expect("selection restored after production start");
            assert_eq!(restored.path, selected.path);
            assert_eq!(restored.identity, selected.identity);
        }
    }

    #[gpui::test]
    async fn fix1_visible_controls_do_not_type(cx: &mut TestAppContext) {
        cx.update(init);
        let disk = snapshot_disk();
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        for key in ["+", "/", "t"] {
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for selector in [
            "map-reset",
            "map-depth-more",
            "map-depth-less",
            "map-filter",
        ] {
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!(disk.map.filter, "t");
                if selector == "map-reset" {
                    assert_eq!(disk.map.viewport, Viewport::default());
                }
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    #[test]
    fn resort_restores_raw_path_and_identity_and_rejects_replacement() {
        let mut disk = snapshot_disk();
        let root = Arc::make_mut(disk.folder.as_mut().unwrap().hierarchy.as_mut().unwrap());
        root.children[0].inode = Some((42, std::num::NonZeroU64::new(99).unwrap()));
        disk.map_select(TileKind::Node { crumbs: vec![0] });
        let selected = disk.map_row().unwrap();
        let mut replacement = disk.folder.clone().unwrap();
        Arc::make_mut(replacement.hierarchy.as_mut().unwrap())
            .children
            .reverse();
        disk.restore_map_selection(&replacement);
        disk.folder = Some(replacement.clone());
        let restored = disk.map_row().unwrap();
        assert_eq!(restored.path, selected.path);
        assert_eq!(restored.identity, selected.identity);
        let TileKind::Node { crumbs } = disk.map.selected.as_ref().unwrap() else {
            panic!("node");
        };
        let index = crumbs[0];
        Arc::make_mut(replacement.hierarchy.as_mut().unwrap()).children[index].inode =
            Some((42, std::num::NonZeroU64::new(100).unwrap()));
        disk.restore_map_selection(&replacement);
        assert!(disk.map.selected.is_none());
    }

    #[test]
    fn map_selection_uses_raw_names_and_observed_identity() {
        use std::os::unix::ffi::OsStringExt;
        let mut disk = snapshot_disk();
        let folder = disk.folder.as_mut().unwrap();
        let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
        for (index, byte) in [0xff, 0xfe].into_iter().enumerate() {
            let raw = std::ffi::OsString::from_vec(vec![b'f', byte]);
            let node = &mut root.children[index];
            node.name = raw.to_string_lossy().into_owned().into();
            node.raw_name = Some(raw.into_boxed_os_str());
            node.inode = Some((42, std::num::NonZeroU64::new(index as u64 + 10).unwrap()));
        }
        for (index, byte) in [0xff, 0xfe].into_iter().enumerate() {
            disk.map_select(TileKind::Node {
                crumbs: vec![index],
            });
            let row = disk.map_row().unwrap();
            assert_eq!(
                row.path,
                Path::new("/Users/demo").join(std::ffi::OsString::from_vec(vec![b'f', byte]))
            );
            assert_eq!(
                row.identity,
                disk_scan::FileId {
                    device: 42,
                    inode: index as u64 + 10
                }
            );
        }
    }

    #[gpui::test]
    async fn modes_filter_depth_zoom_and_pending_scan_options(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let (sender, pending) = mpsc::sync_channel(32);
        disk.sender = sender;
        {
            let folder = disk.folder.clone().unwrap();
            disk.remember_map_root(&folder);
        }
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1480.), px(930.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let rectangles = monitor.read_with(visual, |monitor, _| {
            monitor
                .disk
                .as_ref()
                .unwrap()
                .map
                .frame
                .borrow()
                .tiles
                .iter()
                .map(|tile| (tile.kind.clone(), tile.rect))
                .collect::<Vec<_>>()
        });
        for (selector, mode) in [
            ("map-mode-2", Mode::Age),
            ("map-mode-1", Mode::Files),
            ("map-mode-0", Mode::Size),
        ] {
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!(disk.map.mode, mode);
                let current = disk
                    .map
                    .frame
                    .borrow()
                    .tiles
                    .iter()
                    .map(|tile| (tile.kind.clone(), tile.rect))
                    .collect::<Vec<_>>();
                if mode == Mode::Age {
                    assert_eq!(current, rectangles);
                }
                if mode == Mode::Files {
                    assert_ne!(current, rectangles);
                }
            });
        }
        for key in [
            "]", "[", "m", "m", "m", "down", "j", "up", "k", "left", "h", "right", "l", "tab", "+",
            "-", "0",
        ] {
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        for selector in [
            "map-depth-less",
            "map-depth-more",
            "map-reset",
            "map-filter",
        ] {
            visual.update(|window, cx| window.draw(cx).clear(cx));
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        assert!(pending.try_recv().is_err(), "view controls must never scan");
        let center = visual.debug_bounds("disk-treemap").unwrap().center();
        let before = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            disk.map.viewport.inverse(
                (center.x - disk.paint.borrow().origin.x).as_f32(),
                (center.y - disk.paint.borrow().origin.y).as_f32(),
            )
        });
        visual.update(|window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position: center,
                    delta: ScrollDelta::Pixels(point(px(0.), px(250.))),
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let after = disk.map.viewport.inverse(
                (center.x - disk.paint.borrow().origin.x).as_f32(),
                (center.y - disk.paint.borrow().origin.y).as_f32(),
            );
            assert!((before.0 - after.0).abs() < 0.001 && (before.1 - after.1).abs() < 0.001);
        });
        let expected = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let frame = disk.map.frame.borrow();
            let (x, y) = disk.map.viewport.inverse(
                (center.x - disk.paint.borrow().origin.x).as_f32(),
                (center.y - disk.paint.borrow().origin.y).as_f32(),
            );
            treemap::hit(&frame.tiles, x, y).unwrap().kind.clone()
        });
        visual.simulate_click(center, Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(monitor.disk.as_ref().unwrap().map.selected, Some(expected))
        });
        visual.update(|window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position: center,
                    delta: ScrollDelta::Pixels(point(px(10.), px(-15.))),
                    modifiers: Modifiers {
                        shift: true,
                        ..Default::default()
                    },
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        visual.simulate_keystrokes("/");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        for key in ["t", "a", "r", "g", "e", "t", "enter"] {
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.map.filter.is_empty());
            assert_ne!(disk.map.viewport, Viewport::default());
            assert!(disk.map.selected.is_some());
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert_eq!(disk.map.viewport, Viewport::default());
            assert!(disk.map.selected.is_some());
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            assert!(monitor.disk.as_ref().unwrap().map.selected.is_none())
        });
        let stale = monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().folder.clone().unwrap()
        });
        for selector in ["map-hidden", "map-apparent"] {
            visual.update(|window, cx| window.draw(cx).clear(cx));
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
        let Command::Scan(_, true, first_token, first_generation, first_options, _) =
            pending.try_recv().unwrap()
        else {
            panic!("first scan");
        };
        let Command::Scan(root, true, _, generation, options, _) = pending.try_recv().unwrap()
        else {
            panic!("second scan while first pending");
        };
        assert!(first_token.load(Ordering::Relaxed));
        assert!(!first_options.include_hidden && !first_options.apparent_size);
        assert!(!options.include_hidden && options.apparent_size);
        assert!(generation > first_generation);
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.mailbox.lock().unwrap().folder = Some((first_generation, 0, stale.clone()));
            assert!(!disk.consume_mailbox());
            assert_eq!(disk.session.as_ref().unwrap().root, root);
            assert_eq!(disk.generation(), generation);
            assert!(disk.map.selected.is_none());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_keystrokes("s");
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let choose = visual.debug_bounds("map-choose-folder").unwrap();
        visual.simulate_click(choose.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        assert!(visual.did_prompt_for_paths());
        visual.simulate_path_prompt_response(|options| {
            assert!(!options.files && options.directories && !options.multiple);
            Some(vec![PathBuf::from("/Volumes/External/chosen")])
        });
        visual.run_until_parked();
        let Command::Scan(chosen, false, _, chosen_generation, _, _) = pending.try_recv().unwrap()
        else {
            panic!("chosen root scan");
        };
        assert_eq!(chosen, Path::new("/Volumes/External/chosen"));
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.mailbox.lock().unwrap().folder = Some((generation, 0, stale));
            assert!(!disk.consume_mailbox());
            assert_eq!(disk.session.as_ref().unwrap().root, chosen);
            assert_eq!(disk.generation(), chosen_generation);
        });
        monitor.update(visual, |monitor, _| monitor.disk = None);
    }

    #[gpui::test]
    async fn sibling_choices_and_history_use_observed_paths(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let original = disk.folder.clone().unwrap();
        disk.remember_map_root(&original);
        disk.map_visit(original.path.clone());
        let root = original.hierarchy.as_ref().unwrap();
        let index = root
            .children
            .iter()
            .position(|node| &*node.name == "projects")
            .unwrap();
        let child = root.children[index].clone();
        disk.map_select(TileKind::Node {
            crumbs: vec![index],
        });
        let (sender, pending) = mpsc::sync_channel(32);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1480.), px(930.)));
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        let Command::Browse(projects, _, generation, navigation, _) = pending.try_recv().unwrap()
        else {
            panic!("browse");
        };
        let mut folder = original;
        folder.path = projects.clone();
        folder.allocated = child.bytes;
        folder.hierarchy = Some(Arc::new(child));
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.mailbox.lock().unwrap().folder = Some((generation, navigation, folder));
            assert!(disk.consume_mailbox());
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let arrow = visual.debug_bounds("map-siblings-1").unwrap();
        visual.simulate_click(arrow.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let (target_index, target) = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            disk.map_siblings(&projects)
                .into_iter()
                .enumerate()
                .find(|(_, path)| path.file_name().is_some_and(|name| name == "tiny"))
                .unwrap()
        });
        assert_eq!(target_index, 1);
        let option = visual.debug_bounds("map-sibling-entry-1").unwrap();
        visual.simulate_click(option.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        assert!(
            matches!(pending.try_recv().unwrap(),Command::Browse(path,_,_,_,_) if path==target)
        );
        for (selector, expected) in [("map-back", projects), ("map-forward", target)] {
            visual.update(|window, cx| window.draw(cx).clear(cx));
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            assert!(
                matches!(pending.try_recv().unwrap(),Command::Browse(path,_,_,_,_) if path==expected)
            );
        }
        monitor.update(visual, |monitor, _| monitor.disk = None);
    }

    #[gpui::test]
    async fn treemap_real_click_navigation_other_and_immediate_focus(cx: &mut TestAppContext) {
        cx.update(init);
        let fixture = Fixture::new();
        let disk = fixture.disk();
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1480.), px(930.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            visual.debug_bounds("memory-window").is_none(),
            "Treemap must use the whole window without the system tower"
        );
        let (position, kind, path) = monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let folder = disk.folder.as_ref().unwrap();
            let root = folder.hierarchy.as_ref().unwrap();
            let frame = disk.map.frame.borrow();
            let paint = disk.paint.borrow();
            let tile = frame.tiles.iter().find(|tile| {
                tile.header.is_some() && matches!(&tile.kind, TileKind::Node { crumbs } if root.resolve(crumbs).is_some_and(|node| &*node.name == "projects"))
            }).unwrap();
            let band = tile.header.unwrap();
            (paint.origin + point(px(band.x + band.w / 2.), px(band.y + band.h / 2.)), tile.kind.clone(),
                node_path(root, &folder.path, tile.crumbs()).unwrap())
        });
        let (leaf_position, leaf_kind) = monitor.read_with(visual, |monitor, _| {
            let frame = monitor.disk.as_ref().unwrap().map.frame.borrow();
            let paint = monitor.disk.as_ref().unwrap().paint.borrow();
            let leaf = frame
                .tiles
                .iter()
                .find(|tile| tile.depth == 3 && tile.header.is_none())
                .unwrap();
            let position = paint.origin
                + point(
                    px(leaf.rect.x + leaf.rect.w / 2.),
                    px(leaf.rect.y + leaf.rect.h / 2.),
                );
            assert_eq!(
                treemap::hit(
                    &frame.tiles,
                    (position.x - paint.origin.x).as_f32(),
                    (position.y - paint.origin.y).as_f32()
                )
                .unwrap()
                .kind,
                leaf.kind
            );
            (position, leaf.kind.clone())
        });
        visual.simulate_click(leaf_position, Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.simulate_mouse_move(position, cx));
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(
                monitor.disk.as_ref().unwrap().map.selected.as_ref(),
                Some(&leaf_kind),
                "hover must not change the selected action target"
            );
        });
        visual.simulate_click(position, Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(
                monitor.disk.as_ref().unwrap().map.selected.as_ref(),
                Some(&kind)
            )
        });
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.update(visual, |monitor, _| {
            wait_folder(monitor.disk.as_mut().unwrap(), &path)
        });
        assert_eq!(
            monitor.read_with(visual, |m, _| m
                .disk
                .as_ref()
                .unwrap()
                .folder
                .as_ref()
                .unwrap()
                .path
                .clone()),
            path
        );
        visual.simulate_keystrokes("backspace");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.update(visual, |monitor, _| {
            wait_folder(monitor.disk.as_mut().unwrap(), &fixture.0)
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let other_index = monitor.read_with(visual, |monitor, _| {
            let root = monitor
                .disk
                .as_ref()
                .unwrap()
                .folder
                .as_ref()
                .unwrap()
                .hierarchy
                .as_ref()
                .unwrap();
            entries(root)
                .iter()
                .position(|entry| matches!(entry.kind, TileKind::Others { .. }))
                .unwrap()
        });
        for _ in 0..=other_index {
            visual.simulate_keystrokes("tab");
        }
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let list = visual.debug_bounds("map-folder-list").unwrap();
        let other = visual.debug_bounds("map-entry-other").unwrap_or_else(|| {
            panic!(
                "selected {:?}",
                monitor.read_with(visual, |monitor, _| monitor
                    .disk
                    .as_ref()
                    .unwrap()
                    .map
                    .selected
                    .clone())
            )
        });
        assert!(other.top() >= list.top() && other.bottom() <= list.bottom());
        visual.simulate_click(other.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(matches!(
                disk.map.selected,
                Some(TileKind::Others { count: 64, .. })
            ));
            assert!(disk.map_row().is_none(), "Other has no actionable path");
        });
        visual.simulate_keystrokes("d");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        assert!(!monitor.read_with(visual, |monitor, _| monitor.disk.as_ref().unwrap().open));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("memory-window").is_some());
        visual.simulate_keystrokes("d");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        assert!(monitor.read_with(visual, |monitor, _| monitor.disk.as_ref().unwrap().open));
        monitor.update(visual, |monitor, _| monitor.disk = None);
    }

    #[gpui::test]
    async fn inspector_fixed_sections_resize_persist_and_unknown_volume(cx: &mut TestAppContext) {
        use futures::StreamExt;
        cx.update(init);
        let mut disk = snapshot_disk();
        let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
        let long = root
            .children
            .iter()
            .position(|node| node.name.starts_with("a-very-long"))
            .unwrap();
        disk.map_select(TileKind::Node { crumbs: vec![long] });
        let (writes, mut saved) = futures::channel::mpsc::unbounded();
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            monitor.settings_writes = Some(writes);
            window.focus(&monitor.focus, cx);
            monitor
        });
        for (width, height) in [(1480., 930.), (1200., 720.)] {
            visual.simulate_resize(size(px(width), px(height)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let selection = visual.debug_bounds("disk-selection").unwrap();
            let name = visual.debug_bounds("disk-selection-name").unwrap();
            let volume = visual.debug_bounds("disk-volume").unwrap();
            let list = visual.debug_bounds("map-folder-list").unwrap();
            let canvas = visual.debug_bounds("disk-treemap").unwrap();
            assert!(name.size.width <= selection.size.width);
            assert!(selection.right() <= px(width));
            assert!(volume.bottom() <= px(height));
            assert!(
                list.size.height > px(20.),
                "middle must remain usable: {list:?}"
            );
            assert!(canvas.size.width >= px(600.));
            assert!(list.top() >= selection.bottom());
            assert!(list.bottom() <= volume.top());
            let first = visual.debug_bounds("map-entry-0").unwrap();
            visual.update(|window, cx| {
                window.dispatch_event(
                    MouseMoveEvent {
                        position: list.center(),
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    ScrollEvent {
                        position: list.center(),
                        delta: ScrollDelta::Pixels(point(px(0.), px(-10000.))),
                        modifiers: Modifiers::default(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }
                    .to_platform_input(),
                    cx,
                );
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(visual.debug_bounds("disk-selection").unwrap(), selection);
            assert_eq!(visual.debug_bounds("disk-volume").unwrap(), volume);
            assert!(visual
                .debug_bounds("map-entry-0")
                .is_none_or(|bounds| bounds != first));
            monitor.update(visual, |monitor, cx| {
                monitor
                    .disk
                    .as_mut()
                    .unwrap()
                    .entries_scroll
                    .scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            });
        }
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let start = visual
            .debug_bounds("disk-inspector-resize")
            .unwrap()
            .center();
        let end = start - point(px(110.), px(0.));
        visual.update(|window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    position: start,
                    button: MouseButton::Left,
                    click_count: 1,
                    modifiers: Modifiers::default(),
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
            window.dispatch_event(
                MouseMoveEvent {
                    position: end,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
            window.dispatch_event(
                MouseUpEvent {
                    position: end,
                    button: MouseButton::Left,
                    click_count: 1,
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        let stored = saved.next().await.unwrap();
        assert_eq!(stored.disk_inspector_width.pixels(), 490.);
        assert_eq!(
            stored.detail_width,
            gtop_model::details_width::DetailWidth::default()
        );
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        fs::write(&path, serde_json::to_vec(&stored).unwrap()).unwrap();
        monitor.update(visual, |monitor, cx| {
            monitor.settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            cx.notify();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let inspector = visual.debug_bounds("disk-selection").unwrap();
        assert_eq!(inspector.size.width, px(464.));
        let position = visual
            .debug_bounds("disk-inspector-resize")
            .unwrap()
            .center();
        visual.update(|window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 2,
                    modifiers: Modifiers::default(),
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
            window.dispatch_event(
                MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 2,
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        assert_eq!(
            saved.next().await.unwrap().disk_inspector_width,
            inspector_model::InspectorWidth::default()
        );
        monitor.update(visual, |monitor, cx| {
            let root = Path::new("/Volumes/External/projects");
            monitor.disk.as_mut().unwrap().volume = Some(
                gtop_disk::inspector::VolumeReadout::query_with(root, |received| {
                    assert_eq!(received, root);
                    Ok((
                        "External · /dev/disk9".into(),
                        gtop_disk::space::SpaceInfo {
                            total: 100,
                            free: 40,
                            available: 30,
                        },
                    ))
                }),
            );
            cx.notify();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("External · /dev/disk9").is_some());
        assert!(visual
            .debug_bounds("30.0 B free · 60.0 B used · 100.0 B total")
            .is_some());
        monitor.update(visual, |monitor, cx| {
            monitor.disk.as_mut().unwrap().volume =
                Some(gtop_disk::inspector::VolumeReadout::query_with(
                    Path::new("/Volumes/External/projects"),
                    |_| Err(std::io::Error::other("injected query failure")),
                ));
            cx.notify();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual
            .debug_bounds("Free Unknown · Used Unknown · Total Unknown")
            .is_some());
        assert!(visual
            .debug_bounds("30.0 B free · 60.0 B used · 100.0 B total")
            .is_none());
        monitor.update(visual, |monitor, _| monitor.disk = None);
    }

    #[gpui::test]
    async fn closing_treemap_finishes_an_interrupted_inspector_resize(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = snapshot_disk();
        let (sender, _receiver) = std::sync::mpsc::sync_channel(4);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let original_width = monitor.read_with(visual, |monitor, _| {
            monitor
                .settings
                .disk_inspector_width
                .for_window(1200.)
                .pixels()
        });
        let handle = visual
            .debug_bounds("disk-inspector-resize")
            .unwrap()
            .center();

        visual.update(|window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    position: handle,
                    button: MouseButton::Left,
                    click_count: 1,
                    modifiers: Modifiers::default(),
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        visual.simulate_keystrokes("d");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        assert!(!monitor.read_with(visual, |monitor, _| monitor.disk.as_ref().unwrap().open));
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let top_release = visual.debug_bounds("memory-window").unwrap().center();
        visual.update(|window, cx| {
            window.dispatch_event(
                MouseUpEvent {
                    position: top_release,
                    button: MouseButton::Left,
                    click_count: 1,
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        visual.simulate_keystrokes("d");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let canvas = visual.debug_bounds("disk-treemap").unwrap();
        let down = canvas.center();
        let moved = down + point(px(120.), px(0.));
        visual.update(|window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    position: down,
                    button: MouseButton::Left,
                    click_count: 1,
                    modifiers: Modifiers::default(),
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
            window.dispatch_event(
                MouseMoveEvent {
                    position: moved,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()));
        });
        assert_eq!(
            monitor.read_with(visual, |monitor, _| {
                monitor
                    .settings
                    .disk_inspector_width
                    .for_window(1200.)
                    .pixels()
            }),
            original_width
        );
        monitor.update(visual, |monitor, _| monitor.disk = None);
    }

    #[test]
    fn inspector_selection_metadata_preserves_scan_denominator_while_browsing() {
        let mut disk = snapshot_disk();
        let root = disk
            .folder
            .as_ref()
            .unwrap()
            .hierarchy
            .as_ref()
            .unwrap()
            .clone();
        let index = root
            .children
            .iter()
            .position(|node| &*node.name == "projects")
            .unwrap();
        let mut viewed = root.children[index].clone();
        viewed.modified = 1_700_000_000;
        viewed.in_cloud = true;
        viewed.complete = false;
        viewed.unreadable = 3;
        let bytes = viewed.bytes;
        let files = viewed.files;
        let dirs = viewed.dirs;
        disk.folder.as_mut().unwrap().hierarchy = Some(Arc::new(viewed));
        disk.folder.as_mut().unwrap().path.push("projects");
        disk.map_select(TileKind::Node { crumbs: vec![] });
        let lines = disk.selection_details();
        assert_eq!(lines[0], "Unknown of parent · Unknown bytes");
        assert_eq!(
            lines[1],
            format!(
                "{} of scan root · {} bytes",
                inspector_model::share(bytes, root.bytes),
                root.bytes
            )
        );
        assert_eq!(lines[2], format!("{files} files · {dirs} directories"));
        assert_eq!(lines[3], "Newest subtree write · 2023-11-14 22:13 UTC");
        assert_eq!(lines[4], "Kind · Cloud entry · content not read");
        assert!(lines[5].contains("Cloud content was not read"));
        assert!(lines[5].contains("Incomplete"));
        assert!(lines[5].contains("3 unreadable entries"));
        disk.mailbox.lock().unwrap().scan_bytes = Some((1, root.bytes + 1));
        disk.consume_mailbox();
        assert_eq!(disk.scan_bytes, Some(root.bytes + 1));
        disk.mailbox.lock().unwrap().scan_bytes = Some((0, 1));
        disk.consume_mailbox();
        assert_eq!(disk.scan_bytes, Some(root.bytes + 1));
    }

    #[test]
    fn inspector_nested_selection_uses_parent_and_scan_root_denominators() {
        let mut disk = snapshot_disk();
        let root = disk
            .folder
            .as_ref()
            .unwrap()
            .hierarchy
            .as_ref()
            .unwrap()
            .clone();
        let projects = root
            .children
            .iter()
            .position(|node| &*node.name == "projects")
            .unwrap();
        let gtop = root.children[projects]
            .children
            .iter()
            .position(|node| &*node.name == "gtop")
            .unwrap();
        let target = root.children[projects].children[gtop]
            .children
            .iter()
            .position(|node| &*node.name == "target")
            .unwrap();
        let target_bytes = root.children[projects].children[gtop].children[target].bytes;
        disk.map_select(TileKind::Node {
            crumbs: vec![projects, gtop, target],
        });

        let lines = disk.selection_details();

        assert_eq!(target_bytes, 3_145_728);
        assert_eq!(lines[0], "92.3% of parent · 3407872 bytes");
        assert_eq!(lines[1], "68.1% of scan root · 4620288 bytes");
    }

    #[gpui::test]
    async fn treemap_other_members_remain_reachable(cx: &mut TestAppContext) {
        cx.update(init);
        for count in [97, 320] {
            let fixture = Fixture(
                std::env::temp_dir().join(format!("gtop-other-{}-{count}", std::process::id())),
            );
            fs::create_dir_all(&fixture.0).unwrap();
            for i in 0..96 {
                fs::write(fixture.0.join(format!("large-{i:03}")), [1; 8192]).unwrap();
            }
            fs::create_dir_all(fixture.0.join("omitted-dir")).unwrap();
            fs::write(fixture.0.join("omitted-dir/inside"), [1; 4096]).unwrap();
            for i in 97..count {
                fs::write(fixture.0.join(format!("small-{i:03}")), [1; 4096]).unwrap();
            }
            let path = fixture.0.canonicalize().unwrap();
            let mut disk = Disk::with_home(path.clone());
            wait_folder(&mut disk, &path);
            let mut children = disk
                .folder
                .as_ref()
                .unwrap()
                .hierarchy
                .as_ref()
                .unwrap()
                .children
                .iter()
                .collect::<Vec<_>>();
            children.sort_by_key(|child| std::cmp::Reverse(child.bytes));
            let omitted = children[96..]
                .iter()
                .map(|node| path.join(node.filesystem_name()))
                .collect::<Vec<_>>();
            assert!(omitted.contains(&path.join("omitted-dir")));
            let (monitor, visual) = cx.add_window_view(|window, cx| {
                let mut monitor = crate::draw_benchmark::fixture(window, cx);
                monitor.disk = Some(disk);
                window.focus(&monitor.focus, cx);
                monitor
            });
            visual.simulate_resize(size(px(1200.), px(720.)));
            for _ in 0..97 {
                visual.simulate_keystrokes("tab");
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
            }
            monitor.read_with(visual, |monitor, _| {
                assert!(monitor.disk.as_ref().unwrap().map_row().is_none())
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let other = visual.debug_bounds("map-entry-other").unwrap_or_else(|| {
                panic!(
                    "selected {:?}",
                    monitor.read_with(visual, |monitor, _| monitor
                        .disk
                        .as_ref()
                        .unwrap()
                        .map
                        .selected
                        .clone())
                )
            });
            visual.simulate_click(other.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            visual.simulate_keystrokes("enter");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            for (index, expected) in omitted.iter().enumerate() {
                if index > 0 {
                    visual.simulate_keystrokes("tab");
                    visual.update(|window, cx| {
                        assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                    });
                }
                monitor.read_with(visual, |monitor, _| {
                    assert_eq!(
                        monitor.disk.as_ref().unwrap().map_row().map(|row| row.path),
                        Some(expected.clone()),
                        "child {} must be reachable",
                        index + 97
                    )
                });
            }
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let list = visual.debug_bounds("map-folder-list").unwrap();
            let last = visual
                .debug_bounds(if count == 97 {
                    "map-entry-97"
                } else {
                    "map-entry-320"
                })
                .unwrap();
            assert!(last.top() >= list.top() && last.bottom() <= list.bottom());
            for _ in 1..omitted.len() {
                visual.simulate_keystrokes("shift-tab");
            }
            let directory_index = omitted
                .iter()
                .position(|item| item == &path.join("omitted-dir"))
                .unwrap();
            for _ in 0..directory_index {
                visual.simulate_keystrokes("tab");
            }
            visual.simulate_keystrokes("enter");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.update(visual, |monitor, _| {
                wait_folder(monitor.disk.as_mut().unwrap(), &path.join("omitted-dir"))
            });
            visual.simulate_keystrokes("backspace");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.update(visual, |monitor, _| {
                wait_folder(monitor.disk.as_mut().unwrap(), &path)
            });
            if count > 97 {
                for _ in 0..97 {
                    visual.simulate_keystrokes("tab");
                }
                visual.simulate_keystrokes("enter");
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
                let file_index = omitted
                    .iter()
                    .position(|item| {
                        item.file_name()
                            .unwrap()
                            .to_string_lossy()
                            .starts_with("small-")
                    })
                    .unwrap();
                for _ in 0..file_index {
                    visual.simulate_keystrokes("tab");
                }
                visual.simulate_keystrokes("x");
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
                monitor.update(visual, |monitor, _| {
                    let disk = monitor.disk.as_mut().unwrap();
                    let deadline = Instant::now() + Duration::from_secs(30);
                    while disk.confirmation.is_none() && Instant::now() < deadline {
                        disk.consume_mailbox();
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    assert_eq!(
                        disk.confirmation.as_ref().map(|proposal| &proposal.path),
                        Some(&omitted[file_index]),
                        "{}",
                        disk.status
                    );
                });
                assert!(omitted[file_index].exists());
            }
            monitor.update(visual, |monitor, _| monitor.disk = None);
        }
    }

    #[test]
    #[ignore = "headless Metal captures require GTOP_TREEMAP_RENDER_DIR"]
    fn treemap_headless_captures() {
        let output = PathBuf::from(
            std::env::var_os("GTOP_TREEMAP_RENDER_DIR").expect("capture output directory"),
        );
        capture(output);
    }

    pub(super) fn capture(output: PathBuf) {
        fs::create_dir_all(&output).unwrap();
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(gpui_apple::AppleTextSystem::new()),
            Arc::new(gpui_kit_assets::Assets),
            || {
                Ok(Some(Box::new(
                    gpui_apple::metal_renderer::MetalHeadlessRenderer::new()?,
                )))
            },
        );
        cx.update(init);
        for bytes in [
            include_bytes!("../../assets/fonts/DotoDisplay.ttf").as_slice(),
            include_bytes!("../../assets/fonts/ArchivoDisplay.ttf").as_slice(),
            include_bytes!("../../assets/fonts/JetBrainsMono.ttf").as_slice(),
            include_bytes!("../../assets/fonts/ArchivoLabels.ttf").as_slice(),
            include_bytes!("../../assets/fonts/Silkscreen.ttf").as_slice(),
        ] {
            cx.text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(bytes)])
                .unwrap();
        }
        for (width, height, state) in [
            (1480., 930., "final"),
            (1200., 720., "final"),
            (1200., 720., "keys"),
            (1200., 720., "source"),
            (1200., 720., "view"),
            (1200., 720., "scanning"),
        ] {
            let mut disk = insights_snapshot_disk();
            if state == "scanning" {
                disk.session.as_mut().unwrap().activity = ScanActivity::Running;
                disk.folder.as_mut().unwrap().state = ScanState::Scanning;
            }
            let folder = disk.folder.as_ref().unwrap();
            let findings = disk
                .map
                .findings(folder.hierarchy.as_ref().unwrap(), folder.observed);
            let stale = findings
                .iter()
                .find(|finding| !finding.children.is_empty())
                .unwrap();
            disk.inspect_finding(stale.locations()[0].clone());
            match state {
                "keys" => {
                    disk.controls_key("?");
                }
                "source" => {
                    disk.controls_key("s");
                }
                "view" => {
                    disk.controls_key("v");
                }
                _ => {}
            }
            let handle = cx
                .open_window(size(px(width), px(height)), |window, cx| {
                    let monitor = cx.new(|cx| {
                        let mut monitor = crate::draw_benchmark::fixture(window, cx);
                        monitor.disk = Some(disk);
                        monitor
                    });
                    cx.new(|cx| gpui_component::Root::new(monitor, window, cx))
                })
                .unwrap();
            cx.update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.capture_screenshot(handle.into())
                .unwrap()
                .save(output.join(format!("controls-v2-{state}-{width:.0}x{height:.0}.png")))
                .unwrap();
        }
        for (palette_index, width, height) in [
            (0, 1480., 930.),
            (0, 1200., 720.),
            (4, 1200., 720.),
            (1, 1200., 720.),
            (2, 1200., 720.),
            (3, 1200., 720.),
        ] {
            let mut disk = kinds_snapshot_disk();
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            let project = root
                .children
                .iter()
                .position(|node| &*node.name == "projects")
                .unwrap();
            let target = root.children[project].children[0]
                .children
                .iter()
                .position(|node| &*node.name == "target")
                .unwrap();
            disk.map_select(TileKind::Node {
                crumbs: vec![project, 0, target],
            });
            let handle = cx
                .open_window(size(px(width), px(height)), |window, cx| {
                    let monitor = cx.new(|cx| {
                        let mut monitor = crate::draw_benchmark::fixture(window, cx);
                        monitor.settings.active = palette_index;
                        monitor.disk = Some(disk);
                        monitor
                    });
                    cx.new(|cx| gpui_component::Root::new(monitor, window, cx))
                })
                .unwrap();
            cx.update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.capture_screenshot(handle.into())
                .unwrap()
                .save(output.join(format!(
                    "kinds-{}-{width:.0}x{height:.0}.png",
                    crate::palette::presets()[palette_index].name.to_lowercase()
                )))
                .unwrap();
        }
        for (width, height, ages) in [
            (1480., 930., false),
            (1200., 720., false),
            (1200., 720., true),
        ] {
            let mut disk = if ages {
                age_snapshot_disk()
            } else {
                snapshot_disk()
            };
            disk.map.mode = Mode::Age;
            let index = disk
                .folder
                .as_ref()
                .unwrap()
                .hierarchy
                .as_ref()
                .unwrap()
                .children
                .iter()
                .position(|node| &*node.name == "projects")
                .unwrap();
            disk.map_select(TileKind::Node {
                crumbs: vec![index],
            });
            let handle = cx
                .open_window(size(px(width), px(height)), |window, cx| {
                    let monitor = cx.new(|cx| {
                        let mut monitor = crate::draw_benchmark::fixture(window, cx);
                        monitor.disk = Some(disk);
                        monitor
                    });
                    cx.new(|cx| gpui_component::Root::new(monitor, window, cx))
                })
                .unwrap();
            cx.update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.capture_screenshot(handle.into())
                .unwrap()
                .save(output.join(format!(
                    "modes-{}{width:.0}x{height:.0}.png",
                    if ages { "age-" } else { "" }
                )))
                .unwrap();
        }
        let handle = cx
            .open_window(size(px(1200.), px(720.)), |window, cx| {
                let monitor = cx.new(|cx| crate::draw_benchmark::fixture(window, cx));
                cx.new(|cx| gpui_component::Root::new(monitor, window, cx))
            })
            .unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.capture_screenshot(handle.into())
            .unwrap()
            .save(output.join("top-disk-entry-1200x720.png"))
            .unwrap();
    }

    const AGE_NOW: i64 = 1_800_000_000;

    fn click_controls_fix1(
        visual: &mut VisualTestContext,
        monitor: &Entity<Monitor>,
        selector: &'static str,
    ) {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds(selector).expect(selector);
        visual.simulate_click(bounds.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
    }

    fn assert_cancelled_queued_scan_shows_terminal_shelf(option_rescan: bool) {
        let fixture = Fixture::new();
        let home = fixture.0.clone();
        let mut disk = Disk::with_home(home.clone());
        let (started, ready) = mpsc::sync_channel(1);
        let (resume, suspended) = mpsc::sync_channel(1);
        disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
        disk.start(home.clone(), true);
        ready.recv_timeout(Duration::from_secs(10)).unwrap();

        if option_rescan {
            disk.change_scan_option(true);
        } else {
            assert!(disk.key("r"));
        }
        let generation = disk.generation();
        assert!(disk.key("c"));
        resume.send(()).unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            disk.consume_mailbox();
            if disk
                .session
                .as_ref()
                .is_some_and(|session| session.outcome == Some(ScanState::Cancelled))
            {
                break;
            }
            assert!(Instant::now() < deadline, "cancelled scan did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(disk.generation(), generation);
        assert!(
            disk.scan_shelf_status().starts_with("Cancelled"),
            "{}",
            disk.scan_shelf_status()
        );
        drop(disk);
    }

    #[test]
    fn controls_v2_fix2_queued_cancel_shows_terminal_shelf() {
        assert_cancelled_queued_scan_shows_terminal_shelf(false);
    }

    #[test]
    fn controls_v2_fix2_option_rescan_cancel_shows_terminal_shelf() {
        assert_cancelled_queued_scan_shows_terminal_shelf(true);
    }

    fn key_controls_fix1(visual: &mut VisualTestContext, monitor: &Entity<Monitor>, key: &str) {
        visual.simulate_keystrokes(key);
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
    }

    fn wait_fix3_cancelled(visual: &mut VisualTestContext, monitor: &Entity<Monitor>) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let cancelled = monitor.update(visual, |monitor, cx| {
                let disk = monitor.disk.as_mut().unwrap();
                disk.consume_mailbox();
                cx.notify();
                disk.scan_shelf_status().starts_with("Cancelled")
            });
            if cancelled {
                break;
            }
            assert!(Instant::now() < deadline, "shelf did not end at Cancelled");
            std::thread::sleep(Duration::from_millis(5));
        }
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("disk-cancel").is_none());
    }

    #[test]
    fn controls_v2_fix3_shelf_command_end_retention_table() {
        let fixture = Fixture::shared_pair();
        let mut scanned = Disk::with_home(fixture.0.clone());
        wait_folder(&mut scanned, &fixture.0);
        let row = scanned.folder.as_ref().unwrap().rows[0].clone();
        drop(scanned);
        for command in [
            "root scan",
            "option rescan",
            "child Browse",
            "Trash refresh",
        ] {
            for (end, state, label) in [
                ("Complete", ScanState::Complete, "Complete"),
                ("Partial", ScanState::Complete, "Partial · partial sizes"),
                (
                    "Failed",
                    ScanState::Failed("denied".into()),
                    "Failed · partial sizes",
                ),
                (
                    "Cancelled running",
                    ScanState::Cancelled,
                    "Cancelled · partial sizes",
                ),
                (
                    "Cancelled queued",
                    ScanState::Cancelled,
                    "Cancelled · partial sizes",
                ),
            ] {
                for retained in ["none", "without hierarchy", "with hierarchy"] {
                    for previous in [false, true] {
                        let mut disk = insights_snapshot_disk();
                        let (sender, commands) = mpsc::sync_channel(32);
                        disk.sender = sender;
                        let mut folder = disk.folder.take().unwrap();
                        folder.state = ScanState::Scanning;
                        folder.errors = 0;
                        if retained == "without hierarchy" {
                            folder.hierarchy = None;
                        }
                        disk.folder = Some(folder.clone());
                        let root = disk.session.as_ref().unwrap().root.clone();
                        match command {
                            "root scan" => disk.start(root, true),
                            "option rescan" => disk.change_scan_option(true),
                            "child Browse" => disk.browse(root.join("worktrees"), 0),
                            "Trash refresh" => {
                                disk.confirmation = Some(
                                    Confirmation::new(
                                        &row.path,
                                        row.allocated,
                                        row.identity,
                                        &fixture.0,
                                    )
                                    .unwrap(),
                                );
                                {
                                    let proposal = disk.proposal_id;
                                    disk.confirm(proposal);
                                }
                            }
                            _ => unreachable!(),
                        }
                        let accepted = commands.try_recv().unwrap();
                        assert!(match command {
                            "root scan" | "option rescan" => matches!(accepted, Command::Scan(..)),
                            "child Browse" => matches!(accepted, Command::Browse(..)),
                            "Trash refresh" => matches!(accepted, Command::Trash(..)),
                            _ => unreachable!(),
                        });
                        assert!(disk.session.as_ref().unwrap().outcome.is_none());
                        disk.folder = (retained != "none").then_some(folder);
                        disk.map.previous_result = previous;
                        disk.scan_bytes = Some(0);
                        let session = disk.session.as_mut().unwrap();
                        session.activity = ScanActivity::Running;
                        session.outcome = Some(ScanState::Complete);
                        assert_eq!(
                            disk.scan_shelf_status(),
                            "Scanning · partial sizes · 0.0 B observed · 0 unreadable",
                            "{command}/{end}/{retained}/{previous} while running",
                        );
                        let generation = disk.generation();
                        let reply = if matches!(end, "Complete" | "Partial") {
                            let mut current = insights_snapshot_disk().folder.take().unwrap();
                            current.state = ScanState::Complete;
                            current.errors = u64::from(end == "Partial");
                            Arc::make_mut(current.hierarchy.as_mut().unwrap()).complete = true;
                            ScanReply::Folder(current)
                        } else {
                            ScanReply::Outcome(state.clone())
                        };
                        disk.mailbox.lock().unwrap().outcome.push_back((
                            generation,
                            disk.navigation,
                            reply,
                        ));
                        disk.consume_mailbox();
                        assert!(disk.session.as_ref().unwrap().activity == ScanActivity::Finished);
                        let unreadable = u64::from(end == "Partial");
                        assert_eq!(
                            disk.scan_shelf_status(),
                            format!("{label} · 0.0 B observed · {unreadable} unreadable"),
                            "{command}/{end}/{retained}/{previous}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn controls_v2_fix3_terminal_identity_does_not_end_newer_command() {
        let mut disk = insights_snapshot_disk();
        let (sender, commands) = mpsc::sync_channel(32);
        disk.sender = sender;
        let root = disk.session.as_ref().unwrap().root.clone();
        disk.browse(root.join("worktrees"), 0);
        let generation = disk.generation();
        let navigation = disk.navigation;
        disk.apply_outcome(generation - 1, navigation, ScanState::Cancelled);
        disk.apply_outcome(generation, navigation - 1, ScanState::Complete);
        assert!(disk.scan_shelf_status().starts_with("Scanning"));
        disk.apply_outcome(generation, navigation, ScanState::Cancelled);
        assert!(disk.scan_shelf_status().starts_with("Cancelled"));
        disk.browse(root, 0);
        disk.apply_outcome(generation, navigation, ScanState::Failed("old".into()));
        assert!(disk.scan_shelf_status().starts_with("Scanning"));
        assert_eq!(commands.try_iter().count(), 2);
    }

    #[gpui::test]
    async fn controls_v2_fix3_queued_option_with_retained_progress(cx: &mut TestAppContext) {
        cx.update(init);
        let fixture = Fixture::new();
        let mut disk = Disk::with_home(fixture.0.clone());
        wait_folder(&mut disk, &fixture.0);
        let (started, ready) = mpsc::sync_channel(1);
        let (resume, suspended) = mpsc::sync_channel(1);
        disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
        disk.start(fixture.0.clone(), true);
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        disk.consume_mailbox();
        let progress = disk.folder.as_ref().expect("published progress");
        assert_eq!(progress.state, ScanState::Scanning);
        assert!(progress.hierarchy.is_none());
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        click_controls_fix1(visual, &monitor, "controls-view");
        click_controls_fix1(visual, &monitor, "map-apparent");
        key_controls_fix1(visual, &monitor, "c");
        resume.send(()).unwrap();
        wait_fix3_cancelled(visual, &monitor);
    }

    #[gpui::test]
    async fn controls_v2_fix3_queued_child_browse(cx: &mut TestAppContext) {
        cx.update(init);
        let fixture = Fixture::new();
        let mut disk = Disk::with_home(fixture.0.clone());
        wait_folder(&mut disk, &fixture.0);
        let (started, ready) = mpsc::sync_channel(1);
        let (resume, suspended) = mpsc::sync_channel(1);
        disk.mailbox.lock().unwrap().scan_gate = Some((started, suspended));
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        click_controls_fix1(visual, &monitor, "controls-view");
        click_controls_fix1(visual, &monitor, "map-apparent");
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        click_controls_fix1(visual, &monitor, "map-entry-1");
        key_controls_fix1(visual, &monitor, "enter");
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            let session = disk.session.as_ref().unwrap();
            assert_ne!(session.view.path, session.root);
            assert!(disk.map.previous_result);
            assert!(disk.scan_shelf_status().starts_with("Scanning"));
        });
        key_controls_fix1(visual, &monitor, "c");
        resume.send(()).unwrap();
        wait_fix3_cancelled(visual, &monitor);
    }

    #[gpui::test]
    async fn controls_v2_fix1_owner_transitions_and_escape(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = insights_snapshot_disk();
        {
            let folder = disk.folder.clone().unwrap();
            disk.remember_map_root(&folder);
        }
        let (sender, commands) = mpsc::sync_channel(32);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        key_controls_fix1(visual, &monitor, "w");
        key_controls_fix1(visual, &monitor, "down");
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(monitor.disk.as_ref().unwrap().map.finding_cursor, Some(1));
        });
        key_controls_fix1(visual, &monitor, "enter");
        key_controls_fix1(visual, &monitor, "escape");
        key_controls_fix1(visual, &monitor, "w");
        click_controls_fix1(visual, &monitor, "map-filter");
        key_controls_fix1(visual, &monitor, "a");
        click_controls_fix1(visual, &monitor, "controls-view");
        key_controls_fix1(visual, &monitor, "b");
        key_controls_fix1(visual, &monitor, "escape");
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert_eq!(disk.map.filter, "ab");
            assert!(disk.map.controls.disclosure.is_none());
        });
        key_controls_fix1(visual, &monitor, "escape");
        key_controls_fix1(visual, &monitor, "w");
        click_controls_fix1(visual, &monitor, "controls-view");
        key_controls_fix1(visual, &monitor, "down");
        key_controls_fix1(visual, &monitor, "enter");
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(monitor.disk.as_ref().unwrap().map.draw_depth(), 5);
        });
        for trigger in ["controls-source", "controls-view", "controls-help"] {
            monitor.update(visual, |monitor, cx| {
                let disk = monitor.disk.as_mut().unwrap();
                disk.folder.as_mut().unwrap().path = disk.home.join("worktrees");
                cx.notify();
            });
            click_controls_fix1(visual, &monitor, "map-siblings-1");
            key_controls_fix1(visual, &monitor, "z");
            key_controls_fix1(visual, &monitor, "down");
            click_controls_fix1(visual, &monitor, trigger);
            monitor.read_with(visual, |monitor, _| {
                assert!(monitor.disk.as_ref().unwrap().map.siblings.is_none());
            });
            key_controls_fix1(visual, &monitor, "z");
            key_controls_fix1(visual, &monitor, "escape");
            click_controls_fix1(visual, &monitor, "map-siblings-1");
            key_controls_fix1(visual, &monitor, "/");
            key_controls_fix1(visual, &monitor, "q");
            monitor.read_with(visual, |monitor, _| {
                assert_eq!(monitor.disk.as_ref().unwrap().map.filter, "q");
            });
            key_controls_fix1(visual, &monitor, "enter");
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!(disk.map.committed_filter, "q");
                assert!(disk.map.siblings.is_none());
            });
            key_controls_fix1(visual, &monitor, "escape");
        }
        assert!(
            commands.try_recv().is_err(),
            "switching owners never executes a menu row"
        );
    }

    #[gpui::test]
    async fn controls_v2_fix1_menu_enter_never_confirms_trash(cx: &mut TestAppContext) {
        cx.update(init);
        let fixture = Fixture::shared_pair();
        let mut disk = Disk::with_home(fixture.0.clone());
        wait_folder(&mut disk, &fixture.0);
        disk.map_select(TileKind::Node { crumbs: vec![0] });
        let (sender, commands) = mpsc::sync_channel(32);
        disk.sender = sender.clone();
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        for trigger in ["controls-source", "controls-view", "controls-help"] {
            let mut disk = Disk::with_home(fixture.0.clone());
            wait_folder(&mut disk, &fixture.0);
            disk.map_select(TileKind::Node { crumbs: vec![0] });
            disk.sender = sender.clone();
            monitor.update(visual, |monitor, cx| {
                monitor.disk = Some(disk);
                cx.notify();
            });
            click_controls_fix1(visual, &monitor, "map-trash");
            let Command::Prepare(path, allocated, identity, generation, _, proposal) =
                commands.try_recv().unwrap()
            else {
                panic!("Review cleanup prepares one item")
            };
            monitor.update(visual, |monitor, cx| {
                let disk = monitor.disk.as_mut().unwrap();
                assert!(disk.apply_proposal(
                    generation,
                    proposal,
                    Confirmation::new(&path, allocated, identity, &fixture.0)
                        .map_err(|e| e.to_string()),
                ));
                assert!(disk.confirmation.is_some());
                cx.notify();
            });
            click_controls_fix1(visual, &monitor, trigger);
            visual.simulate_keystrokes("enter");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            while let Ok(command) = commands.try_recv() {
                assert!(
                    !matches!(command, Command::Trash(..)),
                    "menu Enter must never confirm Trash"
                );
            }
            monitor.update(visual, |monitor, cx| {
                let disk = monitor.disk.as_mut().unwrap();
                assert!(disk.confirmation.is_none());
                assert!(
                    !disk.apply_proposal(
                        generation,
                        proposal,
                        Confirmation::new(&path, allocated, identity, &fixture.0)
                            .map_err(|e| e.to_string()),
                    ),
                    "opening a menu also rejects a late Prepare reply"
                );
                disk.map.controls.disclosure = None;
                cx.notify();
            });
        }
        assert_eq!(fs::read(fixture.0.join("a")).unwrap(), vec![1; 4096]);
    }

    #[gpui::test]
    async fn controls_v2_fix1_siblings_take_each_disclosure(cx: &mut TestAppContext) {
        cx.update(init);
        let (sender, commands) = mpsc::sync_channel(32);
        let mut disk = insights_snapshot_disk();
        {
            let folder = disk.folder.clone().unwrap();
            disk.remember_map_root(&folder);
        }
        disk.sender = sender;
        let home = disk.folder.as_ref().unwrap().path.clone();
        let child = home.join("worktrees");
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        for trigger in ["controls-source", "controls-view", "controls-help"] {
            monitor.update(visual, |monitor, cx| {
                monitor.disk.as_mut().unwrap().folder.as_mut().unwrap().path = child.clone();
                cx.notify();
            });
            key_controls_fix1(visual, &monitor, "/");
            key_controls_fix1(visual, &monitor, "a");
            click_controls_fix1(visual, &monitor, trigger);
            click_controls_fix1(visual, &monitor, "map-siblings-1");
            visual.simulate_keystrokes("down");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!(
                    disk.map.sibling_index, 1,
                    "siblings take keys from {trigger}"
                );
                assert!(disk.map.controls.disclosure.is_none());
                assert!(!disk.map.filtering);
            });
            visual.simulate_keystrokes("enter");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            assert!(matches!(commands.try_recv().unwrap(), Command::Browse(..)));
        }
    }

    #[gpui::test]
    async fn controls_v2_fix1_filter_keeps_text_and_enter(cx: &mut TestAppContext) {
        cx.update(init);
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(insights_snapshot_disk());
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        for trigger in ["controls-source", "controls-view", "controls-help"] {
            for key in ["/", "a", "b"] {
                visual.simulate_keystrokes(key);
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
            }
            click_controls_fix1(visual, &monitor, trigger);
            for key in ["c", "down", "enter"] {
                visual.simulate_keystrokes(key);
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
            }
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!(disk.map.filter, "abc", "filter keeps text with {trigger}");
                assert_eq!(disk.map.committed_filter, "abc");
                assert!(!disk.map.filtering);
                assert!(disk.map.controls.disclosure.is_none());
                assert_eq!(disk.map.draw_depth(), 4);
            });
            visual.simulate_keystrokes("escape");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
        }
    }

    #[test]
    fn controls_v2_fix1_shelf_tracks_browse_and_retained_result() {
        let mut disk = insights_snapshot_disk();
        let (sender, commands) = mpsc::sync_channel(32);
        disk.sender = sender;
        let path = disk.folder.as_ref().unwrap().path.join("worktrees");
        disk.enter(path.clone());
        assert!(matches!(commands.try_recv().unwrap(), Command::Browse(..)));
        assert!(disk.scan_shelf_status().starts_with("Scanning"));
        disk.mailbox.lock().unwrap().outcome.push_back((
            disk.generation(),
            0,
            ScanReply::Outcome(ScanState::Complete),
        ));
        disk.consume_mailbox();
        assert!(
            disk.scan_shelf_status().starts_with("Scanning"),
            "a root outcome does not finish a running child Browse"
        );
        for state in [
            ScanState::Scanning,
            ScanState::Cancelled,
            ScanState::Failed("denied".into()),
            ScanState::Complete,
        ] {
            let mut folder = disk.folder.as_ref().unwrap().clone();
            folder.path = path.clone();
            folder.state = state.clone();
            if state == ScanState::Complete {
                folder.errors = 0;
                Arc::make_mut(folder.hierarchy.as_mut().unwrap()).complete = true;
            }
            disk.mailbox.lock().unwrap().folder =
                Some((disk.generation(), disk.navigation, folder));
            if state != ScanState::Scanning {
                disk.mailbox.lock().unwrap().outcome.push_back((
                    disk.generation(),
                    disk.navigation,
                    ScanReply::Outcome(state.clone()),
                ));
            }
            disk.consume_mailbox();
            let expected = match state {
                ScanState::Scanning => "Scanning",
                ScanState::Cancelled => "Cancelled",
                ScanState::Failed(_) => "Failed",
                _ => "Complete",
            };
            assert!(
                disk.scan_shelf_status().starts_with(expected),
                "{}",
                disk.scan_shelf_status()
            );
        }
    }

    #[gpui::test]
    async fn controls_v2_fix1_previous_result_survives_action_status(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = insights_snapshot_disk();
        let (sender, commands) = mpsc::sync_channel(32);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        click_controls_fix1(visual, &monitor, "controls-view");
        click_controls_fix1(visual, &monitor, "map-apparent");
        assert!(matches!(commands.try_recv().unwrap(), Command::Scan(..)));
        monitor.update(visual, |monitor, cx| {
            let disk = monitor.disk.as_mut().unwrap();
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            let index = root
                .children
                .iter()
                .position(|node| &*node.name == "worktrees")
                .unwrap();
            disk.map_select(TileKind::Node {
                crumbs: vec![index],
            });
            cx.notify();
        });
        visual.simulate_keystrokes("x");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert_eq!(disk.status, "Finish the scan before cleanup");
            assert!(disk.map.previous_result);
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            visual.debug_bounds("controls-previous-result").is_some(),
            "retained data has a warning independent of action status"
        );
    }

    #[gpui::test]
    async fn controls_v2_fix2_previous_result_survives_breadcrumb_before_reply(
        cx: &mut TestAppContext,
    ) {
        cx.update(init);
        let mut disk = insights_snapshot_disk();
        let (sender, commands) = mpsc::sync_channel(32);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));

        monitor.update(visual, |monitor, cx| {
            monitor.disk.as_mut().unwrap().change_scan_option(false);
            cx.notify();
        });
        assert!(matches!(commands.try_recv().unwrap(), Command::Scan(..)));
        click_controls_fix1(visual, &monitor, "map-crumb-0");
        assert!(matches!(commands.try_recv().unwrap(), Command::Browse(..)));
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.map.previous_result);
            assert!(disk.scan_shelf_status().starts_with("Scanning"));
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("controls-previous-result").is_some());

        monitor.update(visual, |monitor, cx| {
            let disk = monitor.disk.as_mut().unwrap();
            let root = disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap();
            let index = root
                .children
                .iter()
                .position(|node| &*node.name == "worktrees")
                .unwrap();
            disk.map_select(TileKind::Node {
                crumbs: vec![index],
            });
            cx.notify();
        });
        key_controls_fix1(visual, &monitor, "x");
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert_eq!(disk.status, "Finish the scan before cleanup");
            assert!(disk.map.previous_result);
            assert!(disk.scan_shelf_status().starts_with("Scanning"));
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("controls-previous-result").is_some());
    }

    #[gpui::test]
    async fn controls_v2_fix1_findings_end_on_row_boundaries(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = insights_snapshot_disk();
        let folder = disk.folder.as_ref().unwrap();
        let findings = disk
            .map
            .findings(folder.hierarchy.as_ref().unwrap(), folder.observed);
        let stale = findings
            .iter()
            .find(|finding| !finding.children.is_empty())
            .unwrap();
        disk.inspect_finding(stale.locations()[0].clone());
        let (_, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            monitor
        });
        for (width, height) in [(1200., 720.), (1480., 930.)] {
            visual.simulate_resize(size(px(width), px(height)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let area = visual.debug_bounds("disk-findings").unwrap();
            let row = visual.debug_bounds("disk-finding-0").unwrap();
            let rows = area.size.height.as_f32() / row.size.height.as_f32();
            assert!(
                (rows - rows.round()).abs() < 0.01,
                "findings viewport ends on a whole row at {width}x{height}: {rows}"
            );
        }
    }

    #[gpui::test]
    async fn controls_v2_reachability_and_immediate_focus(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = insights_snapshot_disk();
        let folder = disk.folder.as_ref().unwrap();
        let findings = disk
            .map
            .findings(folder.hierarchy.as_ref().unwrap(), folder.observed);
        let old_experiments = findings
            .iter()
            .find(|finding| !finding.children.is_empty())
            .unwrap();
        disk.inspect_finding(old_experiments.locations()[0].clone());
        let (sender, pending) = mpsc::sync_channel(32);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        macro_rules! focus {
            () => {
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                })
            };
        }
        macro_rules! key {
            ($key:expr) => {{
                visual.simulate_keystrokes($key);
                focus!();
            }};
        }
        macro_rules! click {
            ($selector:expr) => {{
                visual.update(|window, cx| window.draw(cx).clear(cx));
                let bounds = visual.debug_bounds($selector).expect($selector);
                visual.simulate_click(bounds.center(), Modifiers::default());
                focus!();
            }};
        }
        for (width, height) in [(1200., 720.), (1480., 930.)] {
            visual.simulate_resize(size(px(width), px(height)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let shelf = visual.debug_bounds("controls-scan-shelf").unwrap();
            let navigation = visual.debug_bounds("controls-navigation").unwrap();
            let findings = visual.debug_bounds("disk-findings").unwrap();
            let list = visual.debug_bounds("map-folder-list").unwrap();
            let finding = visual.debug_bounds("disk-finding-0").unwrap();
            assert!(finding.top() >= findings.top() && finding.bottom() <= findings.bottom());
            for selector in ["map-entry-0", "map-entry-1"] {
                let row = visual.debug_bounds(selector).unwrap();
                assert!(row.top() >= list.top() && row.bottom() <= list.bottom());
            }
            assert!(shelf.bottom() <= navigation.top());
            assert!(findings.size.height >= px(76.));
            assert!(list.size.height >= px(52.), "two file rows fit: {list:?}");
            assert!(list.bottom() <= px(height));
        }
        visual.simulate_resize(size(px(1200.), px(720.)));
        for (selector, mode) in [
            ("map-mode-1", Mode::Files),
            ("map-mode-2", Mode::Age),
            ("map-mode-0", Mode::Size),
        ] {
            key!("w");
            click!(selector);
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!(disk.map.mode, mode);
                assert_eq!(disk.map.finding_cursor, None);
            });
        }
        key!("m");
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(monitor.disk.as_ref().unwrap().map.mode, Mode::Files)
        });
        for trigger in ["controls-source", "controls-view", "controls-help"] {
            key!("w");
            click!(trigger);
            monitor.read_with(visual, |monitor, _| {
                assert!(monitor.disk.as_ref().unwrap().map.finding_cursor.is_none())
            });
            key!("escape");
            monitor.read_with(visual, |monitor, _| {
                assert!(monitor.disk.as_ref().unwrap().open)
            });
        }
        for (selector, key_value) in [
            ("map-depth-less", "["),
            ("map-depth-more", "]"),
            ("map-zoom-in", "+"),
            ("map-zoom-out", "-"),
            ("map-reset", "0"),
        ] {
            let before = monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                (disk.map.draw_depth(), disk.map.viewport)
            });
            let expected = monitor.update(visual, |monitor, _| {
                let disk = monitor.disk.as_mut().unwrap();
                disk.map_command(key_value);
                let expected = (disk.map.draw_depth(), disk.map.viewport);
                disk.map.depth = before.0;
                disk.map.viewport = before.1;
                expected
            });
            key!("v");
            click!(selector);
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!((disk.map.draw_depth(), disk.map.viewport), expected);
                assert!(disk.map.controls.disclosure.is_none());
            });
        }
        key!("v");
        key!("down");
        key!("enter");
        key!("?");
        key!("?");
        monitor.read_with(visual, |monitor, _| {
            assert!(monitor
                .disk
                .as_ref()
                .unwrap()
                .map
                .controls
                .disclosure
                .is_none())
        });
        click!("map-filter");
        for text in ["s", "v", "?"] {
            key!(text);
        }
        monitor.read_with(visual, |monitor, _| {
            assert_eq!(monitor.disk.as_ref().unwrap().map.filter, "sv?")
        });
        click!("controls-view");
        key!("escape");
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.map.filtering);
            assert_eq!(disk.map.filter, "sv?");
        });
        key!("escape");
        key!("w");
        key!("down");
        key!("enter");
        monitor.read_with(visual, |monitor, _| {
            assert!(monitor.disk.as_ref().unwrap().map_row().is_some())
        });
        for selector in ["map-hidden", "map-apparent"] {
            key!("v");
            click!(selector);
            assert!(matches!(
                pending.try_recv().unwrap(),
                Command::Scan(_, true, _, _, _, _)
            ));
        }
        for index in 0..7 {
            let before = monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                (
                    disk.map.draw_depth(),
                    disk.map.viewport.scale,
                    disk.options.clone(),
                )
            });
            key!("v");
            for _ in 0..index {
                key!("down");
            }
            key!("enter");
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert!(disk.map.controls.disclosure.is_none());
                match index {
                    0 => assert_eq!(disk.map.draw_depth(), before.0.saturating_sub(1).max(1)),
                    1 => assert_eq!(disk.map.draw_depth(), (before.0 + 1).min(16)),
                    2 => assert!(disk.map.viewport.scale > before.1),
                    3 => assert!(disk.map.viewport.scale < before.1),
                    4 => assert_eq!(disk.map.viewport, Viewport::default()),
                    5 => assert_eq!(disk.options.include_hidden, !before.2.include_hidden),
                    6 => assert_eq!(disk.options.apparent_size, !before.2.apparent_size),
                    _ => unreachable!(),
                }
            });
            if index >= 5 {
                assert!(matches!(
                    pending.try_recv().unwrap(),
                    Command::Scan(_, true, _, _, _, _)
                ));
            }
        }
        key!("r");
        assert!(matches!(
            pending.try_recv().unwrap(),
            Command::Scan(_, true, _, _, _, _)
        ));
        click!("disk-rescan");
        assert!(matches!(
            pending.try_recv().unwrap(),
            Command::Scan(_, true, _, _, _, _)
        ));
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let shelf = visual.debug_bounds("controls-scan-shelf").unwrap();
        for selector in ["disk-cancel", "disk-rescan"] {
            let bounds = visual.debug_bounds(selector).unwrap();
            assert!(bounds.right() <= shelf.right());
            assert!(bounds.top() >= shelf.top() && bounds.bottom() <= shelf.bottom());
        }
        click!("disk-cancel");
        monitor.read_with(visual, |monitor, _| {
            assert!(monitor
                .disk
                .as_ref()
                .unwrap()
                .cancel
                .load(Ordering::Relaxed))
        });
        for keyboard in [false, true] {
            for (index, selector) in ["disk-home", "disk-system", "map-choose-folder"]
                .into_iter()
                .enumerate()
            {
                if keyboard {
                    key!("s");
                    monitor.read_with(visual, |monitor, _| {
                        let disk = monitor.disk.as_ref().unwrap();
                        assert!(
                            disk.map.controls.disclosure == Some(controls::Disclosure::Source),
                            "source open for {index}; filtering={} open={}",
                            disk.map.filtering,
                            disk.open
                        );
                    });
                    for _ in 0..index {
                        key!("down");
                    }
                    key!("enter");
                } else {
                    click!("controls-source");
                    click!(selector);
                }
                if index == 2 {
                    assert!(visual.did_prompt_for_paths());
                    visual.simulate_path_prompt_response(|options| {
                        assert!(!options.files && options.directories && !options.multiple);
                        Some(vec![PathBuf::from("/Volumes/External/controls-v2")])
                    });
                    focus!();
                    visual.run_until_parked();
                    focus!();
                }
                monitor.read_with(visual, |monitor, _| {
                    assert!(
                        !monitor.disk.as_ref().unwrap().map.filtering,
                        "source clicks do not activate Filter below the menu"
                    )
                });
                let command = pending
                    .try_recv()
                    .unwrap_or_else(|error| panic!("source {index}, keyboard={keyboard}: {error}"));
                let Command::Scan(path, false, _, _, _, _) = command else {
                    panic!("source starts a scan");
                };
                let expected = match index {
                    0 => monitor.read_with(visual, |monitor, _| {
                        monitor.disk.as_ref().unwrap().home.clone()
                    }),
                    1 => disk_scan::system_root(),
                    _ => PathBuf::from("/Volumes/External/controls-v2"),
                };
                assert_eq!(path, expected);
            }
        }
        click!("controls-top");
        monitor.read_with(visual, |monitor, _| {
            assert!(!monitor.disk.as_ref().unwrap().open)
        });
    }

    fn insights_snapshot_disk() -> Disk {
        use gtop_disk::tree::{aggregate, NodeKind};
        fn dir(name: &str, children: Vec<Node>) -> Node {
            let mut node = Node::directory(name);
            node.children = children;
            node
        }
        fn file(name: &str, mib: u64, days: i64) -> Node {
            let mut node = Node::entry(name, NodeKind::File, mib << 20);
            node.modified = AGE_NOW - days * 86_400;
            node
        }
        let mut disk = kinds_snapshot_disk();
        disk.map.clock = Some(AGE_NOW);
        let folder = disk.folder.as_mut().unwrap();
        let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
        let mut unknown = file("unknown-write", 128, 60);
        unknown.modified = 0;
        root.children.retain(|node| &*node.name != "worktrees");
        root.children.extend([
            dir(
                ".cache",
                vec![dir("nested-cache", vec![file("cache-data", 900, 1)])],
            ),
            dir(
                "worktrees",
                vec![
                    dir("feature-a", vec![file("source", 700, 45)]),
                    dir("feature-b", vec![file("source", 400, 2)]),
                ],
            ),
            dir(
                "experiments",
                vec![
                    dir(
                        "old-parser",
                        vec![
                            file("Cargo.toml", 1, 70),
                            dir("target", vec![file("build", 500, 60)]),
                        ],
                    ),
                    dir("old-layout", vec![file("sketch", 300, 50)]),
                    dir(
                        "fresh-editor",
                        vec![
                            file("source", 400, 1),
                            dir("node_modules", vec![file("dependency", 200, 1)]),
                        ],
                    ),
                    dir("unknown-time", vec![file("old-known", 200, 70), unknown]),
                ],
            ),
        ]);
        aggregate(root, Metric::Bytes);
        gtop_disk::classify::classify(root);
        folder.allocated = root.bytes;
        folder.items = root.files + u64::from(root.dirs) - 1;
        disk.scan_bytes = Some(root.bytes);
        disk
    }

    #[gpui::test]
    async fn insights_pointer_and_keyboard_inspect_every_location_without_cleanup(
        cx: &mut TestAppContext,
    ) {
        cx.update(init);
        let scratch = Fixture::shared_pair();
        let sentinel = fs::read(scratch.0.join("a")).unwrap();
        let mut disk = insights_snapshot_disk();
        disk.home = scratch.0.clone();
        disk.folder.as_mut().unwrap().path = scratch.0.clone();
        disk.folder.as_mut().unwrap().root = scratch.0.clone();
        let (sender, commands) = mpsc::sync_channel(1);
        disk.sender = sender;
        let folder = disk.folder.as_ref().unwrap();
        let root = folder.hierarchy.as_ref().unwrap().clone();
        let findings = disk.map.findings(&root, folder.observed);
        let rows = finding_locations(&findings);
        let fixture_path = |parts: &[&str]| {
            let mut node = root.as_ref();
            let mut crumbs = Vec::new();
            for part in parts {
                let (index, child) = node
                    .children
                    .iter()
                    .enumerate()
                    .find(|(_, child)| child.filesystem_name() == std::ffi::OsStr::new(part))
                    .unwrap_or_else(|| panic!("fixture path component {part:?} exists"));
                crumbs.push(index);
                node = child;
            }
            crumbs
        };
        let expected_paths = [
            fixture_path(&["worktrees"]),
            fixture_path(&[".cache"]),
            fixture_path(&["experiments", "old-parser"]),
            fixture_path(&["experiments", "old-parser"]),
            fixture_path(&["experiments", "old-layout"]),
            fixture_path(&["experiments", "fresh-editor", "node_modules"]),
        ];
        assert_eq!(rows.len(), expected_paths.len());
        for (row, expected) in rows.iter().zip(expected_paths.iter()) {
            assert_eq!(&row.1, expected, "finding path comes from fixture names");
        }
        assert_eq!(
            rows[2].1,
            fixture_path(&["experiments", "old-parser"]),
            "the subtotal header selects its first matching child"
        );
        assert_ne!(
            rows[2].1,
            fixture_path(&["experiments"]),
            "the subtotal header never selects the mixed parent"
        );
        assert_eq!(rows[3].1, fixture_path(&["experiments", "old-parser"]));
        assert_eq!(rows[4].1, fixture_path(&["experiments", "old-layout"]));
        let selectors = [
            "disk-finding-0",
            "disk-finding-1",
            "disk-finding-2",
            "disk-finding-3",
            "disk-finding-4",
            "disk-finding-5",
        ];
        assert_eq!(rows.len(), selectors.len());
        let subtotal = findings
            .iter()
            .position(|finding| !finding.children.is_empty())
            .unwrap();
        let matching: Vec<_> = rows
            .iter()
            .filter(|(index, _, child)| *index == subtotal && *child)
            .collect();
        assert_eq!(matching.len(), 2);
        assert!(matching.iter().all(|(_, crumbs, _)| root
            .resolve(crumbs)
            .unwrap()
            .name
            .starts_with("old-")));
        disk.inspect_finding(rows[0].1.clone());
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        for (width, height) in [(1480., 930.), (1200., 720.)] {
            visual.simulate_resize(size(px(width), px(height)));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let selection = visual.debug_bounds("disk-selection").unwrap();
            let volume = visual.debug_bounds("disk-volume").unwrap();
            let area = visual.debug_bounds("disk-findings").unwrap();
            assert!(area.size.height >= px(76.));
            assert!(area.top() >= selection.bottom() && area.bottom() <= volume.top());
            for (index, (_, target, _)) in rows.iter().enumerate() {
                visual.simulate_keystrokes("w");
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
                for _ in 0..index {
                    visual.simulate_keystrokes("down");
                    visual.update(|window, cx| {
                        assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                    });
                }
                monitor.read_with(visual, |monitor, _| {
                    assert_eq!(
                        monitor.disk.as_ref().unwrap().map.finding_cursor,
                        Some(index)
                    )
                });
                visual.update(|window, cx| window.draw(cx).clear(cx));
                let area = visual.debug_bounds("disk-findings").unwrap();
                let row = visual.debug_bounds(selectors[index]).unwrap();
                assert!(
                    row.top() >= area.top() - px(0.1) && row.bottom() <= area.bottom() + px(0.1),
                    "keyboard scroll reaches finding {index}"
                );
                visual.simulate_keystrokes("enter");
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
                monitor.read_with(visual, |monitor, _| {
                    let disk = monitor.disk.as_ref().unwrap();
                    assert_eq!(
                        disk.map.selected,
                        Some(TileKind::Node {
                            crumbs: target.clone()
                        })
                    );
                    assert!(disk.confirmation.is_none());
                    assert_eq!(disk.folder.as_ref().unwrap().path, scratch.0);
                    assert!(Arc::ptr_eq(
                        disk.folder.as_ref().unwrap().hierarchy.as_ref().unwrap(),
                        &root
                    ));
                });
                assert!(matches!(
                    commands.try_recv(),
                    Err(mpsc::TryRecvError::Empty)
                ));
                monitor.update(visual, |monitor, cx| {
                    let other = if *target == rows[0].1 {
                        &rows.last().unwrap().1
                    } else {
                        &rows[0].1
                    };
                    monitor
                        .disk
                        .as_mut()
                        .unwrap()
                        .inspect_finding(other.clone());
                    cx.notify();
                });
                visual.update(|window, cx| window.draw(cx).clear(cx));
                let area = visual.debug_bounds("disk-findings").unwrap();
                let row = visual.debug_bounds(selectors[index]).unwrap();
                let click = point(
                    row.center().x,
                    row.center()
                        .y
                        .clamp(area.top() + px(1.), area.bottom() - px(1.)),
                );
                visual.simulate_click(click, Modifiers::default());
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
                monitor.read_with(visual, |monitor, _| {
                    let disk = monitor.disk.as_ref().unwrap();
                    assert_eq!(
                        disk.map.selected,
                        Some(TileKind::Node {
                            crumbs: target.clone()
                        })
                    );
                    assert!(disk.confirmation.is_none());
                });
                assert!(matches!(
                    commands.try_recv(),
                    Err(mpsc::TryRecvError::Empty)
                ));
                assert_eq!(fs::read(scratch.0.join("a")).unwrap(), sentinel);
                assert_eq!(fs::read(scratch.0.join("b")).unwrap(), sentinel);
                assert!(!scratch.0.join(".Trash").exists());
            }
        }
    }

    #[gpui::test]
    async fn findings_filter_input_wins_after_filter_button_click(cx: &mut TestAppContext) {
        cx.update(init);
        let mut disk = insights_snapshot_disk();
        let initial_selection = TileKind::Node { crumbs: vec![] };
        disk.map_select(initial_selection.clone());
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));

        visual.simulate_keystrokes("w");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        let filter = visual.debug_bounds("map-filter").unwrap();
        visual.simulate_click(filter.center(), Modifiers::default());
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.simulate_keystrokes("j");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });

        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert_eq!(disk.map.filter, "j");
            assert_eq!(disk.map.committed_filter, "j");
            assert!(disk.map.applied);
            assert!(!disk.map.filtering);
            assert_eq!(disk.map.selected, Some(initial_selection.clone()));
        });

        visual.simulate_keystrokes("w");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.simulate_keystrokes("/");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.simulate_keystrokes("k");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert_eq!(disk.map.filter, "jk");
            assert_eq!(disk.map.committed_filter, "jk");
            assert_eq!(disk.map.selected, Some(initial_selection.clone()));
        });

        visual.simulate_keystrokes("/");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        monitor.read_with(visual, |monitor, _| {
            let disk = monitor.disk.as_ref().unwrap();
            assert!(disk.map.filter.is_empty());
            assert!(!disk.map.filtering);
            assert_eq!(disk.map.selected, Some(initial_selection));
        });
    }

    #[gpui::test]
    async fn mode_buttons_leave_findings_navigation(cx: &mut TestAppContext) {
        cx.update(init);
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            window.focus(&monitor.focus, cx);
            monitor.disk = Some(insights_snapshot_disk());
            monitor
        });
        visual.simulate_resize(size(px(1200.), px(720.)));
        visual.update(|window, cx| window.draw(cx).clear(cx));

        for (selector, mode) in [
            ("map-mode-0", Mode::Size),
            ("map-mode-1", Mode::Files),
            ("map-mode-2", Mode::Age),
        ] {
            let (selected, selected_index, target_path, sender, commands) = {
                let mut disk = insights_snapshot_disk();
                let folder = disk.folder.as_ref().unwrap();
                let root = folder.hierarchy.as_ref().unwrap().clone();
                let folder_path = folder.path.clone();
                let experiments = root
                    .children
                    .iter()
                    .position(|node| &*node.name == "experiments")
                    .unwrap();
                let fresh_editor = root.children[experiments]
                    .children
                    .iter()
                    .position(|node| &*node.name == "fresh-editor")
                    .unwrap();
                let crumbs = vec![experiments, fresh_editor];
                let selected = TileKind::Node {
                    crumbs: crumbs.clone(),
                };
                let target_path = node_path(&root, &folder_path, &crumbs).unwrap();
                let entries = disk.map.entries(&root);
                let selected_index = entries
                    .iter()
                    .position(|entry| entry.kind == selected)
                    .unwrap();
                let (sender, commands) = mpsc::sync_channel(4);
                disk.sender = sender.clone();
                monitor.update(visual, |monitor, _| monitor.disk = Some(disk));
                (selected, selected_index, target_path, sender, commands)
            };
            let row_selector = Box::leak(format!("map-entry-{selected_index}").into_boxed_str());
            visual.update(|window, cx| window.draw(cx).clear(cx));

            let row = visual.debug_bounds(row_selector).unwrap();
            visual.simulate_click(row.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.read_with(visual, |monitor, _| {
                assert_eq!(
                    monitor.disk.as_ref().unwrap().map.selected,
                    Some(selected.clone())
                )
            });
            visual.simulate_keystrokes("w");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.read_with(visual, |monitor, _| {
                let disk = monitor.disk.as_ref().unwrap();
                assert_eq!(disk.map.mode, mode);
            });
            visual.simulate_keystrokes("enter");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            let enter_routed_to_folder = matches!(
                commands.try_recv(),
                Ok(Command::Browse(path, ..)) if path == target_path
            );

            let mut disk = insights_snapshot_disk();
            disk.sender = sender;
            monitor.update(visual, |monitor, _| monitor.disk = Some(disk));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let row = visual.debug_bounds(row_selector).unwrap();
            visual.simulate_click(row.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            visual.simulate_keystrokes("w");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            visual.simulate_keystrokes("down");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            let finding_cursor = monitor.read_with(visual, |monitor, _| {
                monitor.disk.as_ref().unwrap().map.finding_cursor
            });
            assert!(
                enter_routed_to_folder,
                "{selector} Enter browses the selected folder"
            );
            assert_eq!(
                finding_cursor, None,
                "{selector} Down leaves findings navigation"
            );
        }
    }

    #[gpui::test]
    async fn pointer_controls_leave_findings_navigation(cx: &mut TestAppContext) {
        use gtop_disk::tree::{aggregate, NodeKind};
        cx.update(init);
        let mut disk = insights_snapshot_disk();
        let mut left = Node::directory("left");
        left.children
            .push(Node::entry("Cargo.toml", NodeKind::File, 1));
        let mut target = Node::directory("target");
        target
            .children
            .push(Node::entry("build", NodeKind::File, 256 << 20));
        left.children.push(target);
        let mut right = Node::directory("right");
        right.children.push(Node::entry("small", NodeKind::File, 1));
        let folder = disk.folder.as_mut().unwrap();
        let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
        root.children = vec![left, right];
        aggregate(root, Metric::Bytes);
        gtop_disk::classify::classify(root);
        let original = folder.clone();
        disk.remember_map_root(&original);
        disk.map_visit(original.path.clone());
        disk.map_select(TileKind::Node { crumbs: vec![0] });
        let (sender, commands) = mpsc::sync_channel(32);
        disk.sender = sender;
        let (monitor, visual) = cx.add_window_view(|window, cx| {
            let mut monitor = crate::draw_benchmark::fixture(window, cx);
            monitor.disk = Some(disk);
            window.focus(&monitor.focus, cx);
            monitor
        });
        visual.simulate_resize(size(px(1480.), px(930.)));
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
        });
        let Command::Browse(path, _, generation, navigation, _) = commands.try_recv().unwrap()
        else {
            panic!("browse left");
        };
        assert_eq!(path, original.path.join("left"));
        let mut folder = original.clone();
        folder.path = path;
        folder.hierarchy = Some(Arc::new(
            original.hierarchy.as_ref().unwrap().children[0].clone(),
        ));
        monitor.update(visual, |monitor, _| {
            let disk = monitor.disk.as_mut().unwrap();
            disk.mailbox.lock().unwrap().folder = Some((generation, navigation, folder));
            assert!(disk.consume_mailbox());
        });
        for key in ["enter", "escape"] {
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.simulate_keystrokes("w");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.read_with(visual, |monitor, _| {
                assert_eq!(monitor.disk.as_ref().unwrap().map.finding_cursor, Some(0))
            });
            let arrow = visual.debug_bounds("map-siblings-1").unwrap();
            visual.simulate_click(arrow.center(), Modifiers::default());
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            assert!(visual.debug_bounds("map-sibling-menu").is_some());
            if key == "enter" {
                visual.simulate_keystrokes("down");
                visual.update(|window, cx| {
                    assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
                });
                monitor.read_with(visual, |monitor, _| {
                    assert_eq!(
                        monitor.disk.as_ref().unwrap().map.sibling_index,
                        1,
                        "Down moves the visible sibling menu"
                    )
                });
            }
            visual.simulate_keystrokes(key);
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            if key == "enter" {
                assert!(
                    matches!(commands.try_recv(), Ok(Command::Browse(path, ..)) if path == original.path.join("right"))
                );
            }
            visual.update(|window, cx| window.draw(cx).clear(cx));
            assert!(
                visual.debug_bounds("map-sibling-menu").is_none(),
                "first key closes the menu"
            );
        }
        let child_folder = monitor.read_with(visual, |monitor, _| {
            monitor.disk.as_ref().unwrap().folder.clone().unwrap()
        });
        for selector in [
            "controls-source",
            "controls-view",
            "controls-help",
            "map-depth-less",
            "map-depth-more",
            "map-reset",
            "map-mode-0",
            "map-mode-1",
            "map-mode-2",
            "map-back",
            "map-forward",
            "map-filter",
            "disk-inspector-resize",
            "disk-cancel",
            "map-choose-folder",
            "map-hidden",
            "map-apparent",
            "disk-rescan",
        ] {
            let mut disk = insights_snapshot_disk();
            disk.remember_map_root(&original);
            disk.folder = Some(child_folder.clone());
            if selector == "disk-cancel" {
                disk.session.as_mut().unwrap().activity = ScanActivity::Running;
            }
            let (sender, _pending) = mpsc::sync_channel(32);
            disk.sender = sender;
            monitor.update(visual, |monitor, _| monitor.disk = Some(disk));
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.simulate_keystrokes("w");
            visual.update(|window, cx| {
                assert_eq!(window.focused(cx), Some(monitor.read(cx).focus.clone()))
            });
            monitor.read_with(visual, |monitor, _| {
                assert_eq!(
                    monitor.disk.as_ref().unwrap().map.finding_cursor,
                    Some(0),
                    "{selector} starts in findings"
                )
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            open_control(visual, &monitor, selector);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|window, cx| {
                let focused = window.focused(cx);
                assert!(focused.is_some(), "{selector} keeps keyboard focus");
                assert_eq!(
                    monitor.read(cx).disk.as_ref().unwrap().map.finding_cursor,
                    None,
                    "{selector} leaves findings"
                );
            });
        }
    }

    fn kinds_snapshot_disk() -> Disk {
        use gtop_disk::tree::{aggregate, NodeKind};
        fn dir(name: &str, bytes: u64) -> Node {
            let mut node = Node::directory(name);
            node.children
                .push(Node::entry("content", NodeKind::File, bytes));
            node
        }
        let mut disk = snapshot_disk();
        let folder = disk.folder.as_mut().unwrap();
        let root = Arc::make_mut(folder.hierarchy.as_mut().unwrap());
        let project = root
            .children
            .iter_mut()
            .find(|node| &*node.name == "projects")
            .unwrap();
        project.children[0]
            .children
            .push(Node::entry("Cargo.toml", NodeKind::File, 500));
        project.children[0].children.extend([
            dir("node_modules", 900 << 10),
            dir(".venv", 700 << 10),
            dir("Pods", 600 << 10),
        ]);
        let mut cloud = Node::directory("CloudStorage");
        cloud.directory_bytes = 650 << 10;
        cloud.in_cloud = true;
        cloud.complete = false;
        root.children.extend([
            dir("worktrees", 2 << 20),
            dir(".cargo", 2 << 20),
            cloud,
            dir(".git", 1 << 20),
            dir("Movies", 2 << 20),
            dir("Documents", 1 << 20),
            dir("Caches", 2 << 20),
            dir("target", 800 << 10),
        ]);
        aggregate(root, Metric::Bytes);
        gtop_disk::classify::classify(root);
        folder.allocated = root.bytes;
        folder.items = root.files + u64::from(root.dirs) - 1;
        disk.scan_bytes = Some(root.bytes);
        disk
    }
    fn age_snapshot_disk() -> Disk {
        let mut disk = snapshot_disk();
        disk.map.clock = Some(AGE_NOW);
        let root = Arc::make_mut(disk.folder.as_mut().unwrap().hierarchy.as_mut().unwrap());
        fn set_age(node: &mut Node, modified: i64) {
            node.modified = modified;
            for child in &mut node.children {
                set_age(child, modified);
            }
        }
        for (node, ago) in root
            .children
            .iter_mut()
            .zip([3600, 3 * 86400, 20 * 86400, AGE_NOW])
        {
            set_age(node, AGE_NOW - ago);
        }
        disk
    }

    fn snapshot_disk() -> Disk {
        use gtop_disk::tree::{aggregate, NodeKind};
        fn file(name: &str, bytes: u64) -> Node {
            Node::entry(name, NodeKind::File, bytes)
        }
        fn dir(name: &str, children: Vec<Node>) -> Node {
            let mut node = Node::directory(name);
            node.children = children;
            aggregate(&mut node, Metric::Bytes);
            node
        }
        let mut unknown = dir("unknown", vec![file("observed", 32 << 10)]);
        unknown.complete = false;
        unknown.unreadable = 1;
        let root = Arc::new(dir(
            "Home",
            vec![
                dir(
                    "projects",
                    vec![dir(
                        "gtop",
                        vec![
                            dir(
                                "target",
                                vec![file("binary", 2 << 20), file("symbols", 1 << 20)],
                            ),
                            file("equal-a", 128 << 10),
                            file("equal-b", 128 << 10),
                            file("zero", 0),
                        ],
                    )],
                ),
                dir(
                    &"a-very-long-directory-name-".repeat(7),
                    vec![file("document", 512 << 10)],
                ),
                dir(
                    "tiny",
                    (0..160)
                        .map(|i| file(&format!("file-{i:03}"), 4096))
                        .collect(),
                ),
                unknown,
            ],
        ));
        let path = PathBuf::from("/Users/demo");
        let folder = Folder {
            hierarchy: Some(root.clone()),
            root: path.clone(),
            path: path.clone(),
            state: ScanState::Complete,
            allocated: root.bytes,
            items: root.files + u64::from(root.dirs) - 1,
            errors: 1,
            rows: vec![],
            page: 0,
            pages: 1,
            cached: false,
            smaller_items: 0,
            smaller_bytes: 0,
            observed: std::time::SystemTime::now(),
        };
        let (sender, _) = mpsc::sync_channel(1);
        Disk::wrap(DiskSession {
            scroll_request: None,
            inspector_resize: Default::default(),
            volume: Some(gtop_disk::inspector::VolumeReadout::query_with(
                &path,
                |_| {
                    Ok((
                        "Data · /dev/disk3s5".into(),
                        gtop_disk::space::SpaceInfo {
                            total: 1 << 40,
                            free: 120 << 30,
                            available: 94 << 30,
                        },
                    ))
                },
            )),
            volume_query: Arc::new(gtop_disk::inspector::VolumeReadout::query),
            scan_bytes: Some(root.bytes),
            options: Default::default(),
            map: Default::default(),
            open: true,
            session: Some(ScanSession {
                root: path.clone(),
                generation: 1,
                force: false,
                options: Default::default(),
                outcome: Some(ScanState::Complete),
                view: crate::disk::ScanView {
                    path: folder.path.clone(),
                    page: 0,
                },
                activity: crate::disk::ScanActivity::Finished,
            }),
            navigation: 0,
            home: path,
            sender,
            mailbox: Arc::new(Mutex::new(Mailbox::default())),
            events: None,
            cancel: Arc::new(AtomicBool::new(false)),
            foreground: Arc::new(AtomicBool::new(false)),
            folder: Some(folder),
            selected: 0,
            confirmation: None,
            proposal_id: 0,
            sending: false,
            row_children: Default::default(),
            status: "Complete · observed sizes".into(),
            status_kind: StatusKind::Message,
        })
    }
}

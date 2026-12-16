//! The disk screen frame: workspace, content, shelf, map column and navigation.

use super::*;

/// The explorer's overlay: title row, scan shelf, map and inspector.
pub(super) fn workspace(model: AppModel, explorer: Explorer) -> impl IntoElement {
    let tokens = model.tokens;
    let window = signal(1480.0_f32);
    let body = {
        let (model, explorer) = (model.clone(), explorer.clone());
        dynamic(move || content(&model, &explorer, tokens, window))
    };
    let leave = explorer.clone();
    overlay()
        .test_id("disk")
        .absolute()
        .inset_0()
        .flex_col()
        .p(px(10.0))
        .font_family(JETBRAINS_MONO)
        .text_size(px(12.0))
        .bg(move || rgb(tokens.get().base.ground))
        .text_color(move || rgb(tokens.get().base.silk))
        .on_layout(move |bounds: &Bounds<Points>| window.set(bounds.size.width.0))
        .on_press_down(move || leave.leave_findings())
        .child(body)
}

pub(super) fn button(
    id: &str,
    label: impl Into<SharedString>,
    tokens: Signal<Tokens>,
    press: impl Fn() + 'static,
) -> View {
    vfd::rack_button(label, tokens).test_id(id).on_press(press)
}

pub(super) fn small(content: impl Into<String>, t: &Tokens) -> Text {
    text(content.into())
        .text_size(px(10.0))
        .text_color(rgb(t.silk_dim))
}

/// The whole workspace for the tokens `t`: made again when the palette changes.
pub(super) fn content(
    model: &AppModel,
    ex: &Explorer,
    tokens: Signal<Tokens>,
    window: Signal<f32>,
) -> View {
    let top = {
        let ex = ex.clone();
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(vfd::label("DISK TREEMAP", tokens))
            .child(view().flex_1())
            .child(button(
                "controls-top",
                "Back to Top · D",
                tokens,
                move || {
                    ex.command(Command::Key("d"));
                },
            ))
    };
    let shelf = shelf(ex, tokens);
    let map = map_column(ex, tokens);
    let inspector = inspector(model, ex, tokens, window);
    let source = {
        let ex = ex.clone();
        let key = disclosure_key(&ex, |menu| menu == Disclosure::Source);
        dynamic(move || {
            let (menu, _, _) = key.get();
            menu.map(|menu| disclosure(&ex, menu, tokens).top(px(84.0)).right(px(8.0)))
                .into_iter()
                .collect::<Vec<_>>()
        })
    };
    view()
        .relative()
        .flex_1()
        .flex_col()
        .gap(px(8.0))
        .min_h(px(0.0))
        .child(top)
        .child(shelf)
        .child(
            view()
                .flex_row()
                .flex_1()
                .min_h(px(0.0))
                .gap(px(8.0))
                .child(map)
                .child(inspector),
        )
        .child(source)
}

/// The scan shelf: the root, its menu, the scan status and its two buttons. Only
/// the texts change with the scan; the buttons are made again only when the scan
/// starts or stops, so a press in progress is never under a button that is
/// replaced.
pub(super) fn shelf(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let root = {
        let ex = ex.clone();
        move || {
            ex.read(|disk| {
                disk.session
                    .as_ref()
                    .map_or(&disk.home, |session| &session.root)
                    .display()
                    .to_string()
            })
            .unwrap_or_default()
        }
    };
    let status = {
        let ex = ex.clone();
        move || ex.read(DiskSession::scan_shelf_status).unwrap_or_default()
    };
    let scanning = {
        let ex = ex.clone();
        computed(move || {
            ex.read(|disk| {
                disk.session
                    .as_ref()
                    .is_some_and(|session| session.activity == ScanActivity::Running)
            })
            .unwrap_or(false)
        })
    };
    let previous = {
        let ex = ex.clone();
        computed(move || ex.read(|disk| disk.map.previous_result).unwrap_or(false))
    };
    let source = view()
        .flex_row()
        .flex_1()
        .min_w(px(0.0))
        .items_center()
        .gap(px(8.0))
        .child(vfd::label("SCAN", tokens))
        .child(
            text(root)
                .test_id("disk-root")
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .truncate(),
        )
        .child(button("controls-source", "Change… · S", tokens, {
            let ex = ex.clone();
            move || ex.command(Command::Menu(Disclosure::Source))
        }))
        .child(when(
            move || previous.get(),
            move || {
                text("Previous result")
                    .test_id("controls-previous-result")
                    .text_size(px(10.0))
                    .text_color(rgb(t.base.hot))
            },
        ));
    let (cancel, rescan) = (ex.clone(), ex.clone());
    let lifecycle = view()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(px(8.0))
        .child(
            text(status)
                .test_id("controls-scan-status")
                .text_size(px(10.0))
                .text_color(rgb(t.silk_dim))
                .whitespace_nowrap(),
        )
        .child(when(
            move || scanning.get(),
            move || {
                let cancel = cancel.clone();
                button("disk-cancel", "Cancel · C", tokens, move || {
                    cancel.command(Command::Key("c"));
                })
            },
        ))
        .child(button(
            "disk-rescan",
            "Scan again · R",
            tokens,
            move || {
                rescan.command(Command::Key("r"));
            },
        ));
    view()
        .test_id("controls-scan-shelf")
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .p(px(8.0))
        .bg(rgb(t.base.plate))
        .border_1()
        .border_color(rgb(t.rule_hi))
        .child(source)
        .child(lifecycle)
}

/// The map column: navigation, mode toolbar, the treemap, legend, footer and
/// the view and help disclosures.
pub(super) fn map_column(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let canvas = treemap_canvas(ex, &t);
    let footer = {
        let ex = ex.clone();
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(view().flex_1())
            .child(button("controls-help", "Keys · ?", tokens, move || {
                ex.command(Command::Menu(Disclosure::Help));
            }))
    };
    let menu = {
        let ex = ex.clone();
        let key = disclosure_key(&ex, |menu| menu != Disclosure::Source);
        dynamic(move || {
            let (menu, _, _) = key.get();
            menu.map(|menu| disclosure(&ex, menu, tokens))
                .into_iter()
                .collect::<Vec<_>>()
        })
    };
    view()
        .relative()
        .flex_col()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .gap(px(8.0))
        .child(navigation(ex, tokens))
        .child(toolbar(ex, tokens))
        .child(canvas)
        .child(legend(ex, &t))
        .child(footer)
        .child(menu)
}

/// What a disclosure panel shows: its menu, the chosen row and the row labels.
/// A panel is made again only when one of them changes.
pub(super) type DisclosureKey = (Option<Disclosure>, usize, Vec<String>);

pub(super) fn disclosure_key(
    ex: &Explorer,
    wanted: impl Fn(Disclosure) -> bool + 'static,
) -> Memo<DisclosureKey> {
    let ex = ex.clone();
    computed(move || {
        ex.read(|disk| {
            let menu = disk.map.controls.disclosure.filter(|menu| wanted(*menu));
            let labels = menu.map_or_else(Vec::new, |menu| {
                menu_rows(menu, disk)
                    .into_iter()
                    .map(|(label, _)| label)
                    .collect()
            });
            (menu, disk.map.controls.menu_index, labels)
        })
        .unwrap_or_default()
    })
}

/// The breadcrumbs of the scanned folder and whether a sibling menu is open.
#[derive(Clone, Default, PartialEq)]
pub(super) struct NavKey {
    pub(super) crumbs: Vec<(String, PathBuf)>,
    pub(super) siblings: bool,
}

/// Back, forward, up, the breadcrumbs with their sibling menus.
pub(super) fn navigation(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let key = {
        let ex = ex.clone();
        computed(move || {
            ex.read(|disk| {
                let crumbs = disk.folder.as_ref().map_or_else(Vec::new, |folder| {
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
                });
                NavKey {
                    crumbs,
                    siblings: disk.map.siblings.is_some(),
                }
            })
            .unwrap_or_default()
        })
    };
    let ex = ex.clone();
    view()
        .test_id("controls-navigation")
        .flex_col()
        .gap(px(4.0))
        .p(px(6.0))
        .bg(rgb(t.base.plate))
        .border_1()
        .border_color(rgb(t.rule))
        .child(dynamic(move || {
            let NavKey { crumbs, siblings } = key.get();
            let mut row = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                .child(button("map-back", "Back", tokens, {
                    let ex = ex.clone();
                    move || ex.command(Command::Key("b"))
                }))
                .child(button("map-forward", "Forward", tokens, {
                    let ex = ex.clone();
                    move || ex.command(Command::Key("f"))
                }))
                .child(button("controls-up", "Up", tokens, {
                    let ex = ex.clone();
                    move || ex.command(Command::Key("backspace"))
                }));
            for (index, (label, path)) in crumbs.into_iter().enumerate() {
                let enter = path.clone();
                row = row
                    .child(
                        button(&format!("map-crumb-{index}"), label, tokens, {
                            let ex = ex.clone();
                            move || {
                                ex.act(|disk| disk.enter(enter.clone()));
                            }
                        })
                        .max_w(px(180.0)),
                    )
                    .child(button(&format!("map-siblings-{index}"), "▾", tokens, {
                        let ex = ex.clone();
                        move || {
                            ex.act(|disk| disk.toggle_siblings(&path));
                        }
                    }));
            }
            view()
                .flex_col()
                .gap(px(4.0))
                .child(row)
                .children(siblings.then(|| sibling_menu(&ex, &t)))
        }))
}

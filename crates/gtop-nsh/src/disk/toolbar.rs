//! The sibling menu, toolbar, disclosure menus and legend.

use nsh_core::element::input;

use super::*;

/// The sibling folders of a breadcrumb, 28 points a row.
pub(super) fn sibling_menu(ex: &Explorer, t: &Tokens) -> View {
    let t = *t;
    let paths = {
        let ex = ex.clone();
        move || -> Vec<PathBuf> {
            ex.read(|disk| {
                disk.map
                    .siblings
                    .as_ref()
                    .map(|path| disk.map_siblings(path))
                    .unwrap_or_default()
            })
            .unwrap_or_default()
        }
    };
    let rows = element_ref();
    ex.0.lists.siblings.set(Some(rows));
    let count = {
        let paths = paths.clone();
        move || paths().len()
    };
    let list = list(count, {
        let ex = ex.clone();
        move |at| {
            let name = {
                let paths = paths.clone();
                move || {
                    paths()
                        .get(at.index())
                        .and_then(|path| path.file_name())
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }
            };
            let selected = {
                let ex = ex.clone();
                move || ex.read(|disk| disk.map.sibling_index).unwrap_or(0) == at.index()
            };
            let press = {
                let (ex, paths) = (ex.clone(), paths.clone());
                move || {
                    if let Some(path) = paths().get(at.index()).cloned() {
                        ex.act(|disk| disk.enter(path));
                    }
                }
            };
            view()
                .test_id("map-sibling-entry")
                .h(px(SIBLING_HEIGHT))
                .w_full()
                .flex_row()
                .items_center()
                .px(px(6.0))
                .bg(move || {
                    rgb(if selected() {
                        t.selection
                    } else {
                        t.base.plate
                    })
                })
                .cursor(Cursor::Pointer)
                .on_press(press)
                .child(text(name).whitespace_nowrap().truncate())
        }
    })
    .estimated_item_size(px(SIBLING_HEIGHT))
    .element_ref(&rows);
    view()
        .test_id("map-sibling-menu")
        .h(px(160.0))
        .flex_none()
        .overflow_hidden()
        .child(list)
}

/// The mode and the hint line under it.
#[derive(Clone, Default, PartialEq)]
pub(super) struct ToolbarKey {
    pub(super) mode: Mode,
    pub(super) hint: &'static str,
}

/// The "map by" modes, the filter field and the view menu, and the hint line. The
/// modes and the hint are made again only when the mode or the size rule changes;
/// the filter field is made once, so it keeps the keyboard while it is typed in.
pub(super) fn toolbar(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let key = {
        let ex = ex.clone();
        computed(move || {
            ex.read(|disk| {
                let hint = match disk.map.mode {
                    Mode::Files => "Area = file count · empty entries stay in the list",
                    Mode::Age => {
                        "Area = space · colour = newest write · directory strips show kind"
                    }
                    Mode::Size if disk.options.apparent_size => {
                        "Area = apparent size · unknown space has no area"
                    }
                    Mode::Size => "Area = allocated space · unknown space has no area",
                };
                ToolbarKey {
                    mode: disk.map.mode,
                    hint,
                }
            })
            .unwrap_or_default()
        })
    };
    let modes = {
        let ex = ex.clone();
        dynamic_view(move || {
            let mode = key.get().mode;
            let mut modes = view().flex_row().border_1().border_color(rgb(t.rule_hi));
            for (index, (label, candidate)) in [
                ("Space", Mode::Size),
                ("File count", Mode::Files),
                ("Age", Mode::Age),
            ]
            .into_iter()
            .enumerate()
            {
                let ex = ex.clone();
                let chosen = mode == candidate;
                let mut mode_button =
                    button(&format!("map-mode-{index}"), label, tokens, move || {
                        ex.command(Command::Mode(candidate));
                    })
                    .border(px(0.0))
                    .bg(rgb(if chosen { t.selection } else { t.base.plate }));
                if chosen {
                    mode_button = mode_button.text_color(rgb(t.base.led));
                }
                modes = modes.child(mode_button);
            }
            modes
        })
    };
    let hint = dynamic_view(move || view().child(small(key.get().hint, &t).test_id("map-hint")));
    let ex = ex.clone();
    view()
        .flex_col()
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(vfd::label("MAP BY", tokens))
                .child(modes)
                .child(view().flex_1())
                .child(filter_field(&ex, tokens))
                .child(button("controls-view", "View · V", tokens, {
                    let ex = ex.clone();
                    move || ex.command(Command::Menu(Disclosure::View))
                })),
        )
        .child(hint)
}

/// The filter: a text field, as FIND is. It owns the typed text while it has the
/// keyboard, with the caret, the selection and the key repeat of a native field;
/// the slash key and a press on it give it the keyboard. Enter applies the filter
/// and Escape clears it.
fn filter_field(ex: &Explorer, tokens: Signal<Tokens>) -> View {
    let field = element_ref();
    ex.0.lists.filter.set(Some(field));
    let (value, change, focus, blur, press) =
        (ex.clone(), ex.clone(), ex.clone(), ex.clone(), ex.clone());
    view()
        .test_id("map-filter")
        .flex_row()
        .items_center()
        .flex_none()
        .w(px(220.0))
        .h(px(32.0))
        .px(px(10.0))
        .border_1()
        .border_color(move || rgb(tokens.get().rule_hi))
        .bg(move || rgb(tokens.get().well))
        .child(
            input()
                .test_id("map-filter-input")
                .flex_1()
                .font_family(JETBRAINS_MONO)
                .text_size(px(12.0))
                .text_color(move || rgb(tokens.get().base.silk))
                .placeholder("Filter · /")
                .value(move || {
                    value
                        .read(|disk| disk.map.filter.clone())
                        .unwrap_or_default()
                })
                .element_ref(&field)
                .on_focus(move || focus.start_filtering())
                .on_blur(move || blur.stop_filtering())
                .on_key_press(move |key: &str| match key {
                    "Escape" => {
                        press.key("escape");
                    }
                    "Enter" => {
                        press.key("enter");
                    }
                    _ => {}
                })
                .on_change(move |text: &str| change.set_filter(text)),
        )
}

/// A region of one view, made again when what it reads changes.
pub(super) fn dynamic_view(build: impl Fn() -> View + 'static) -> View {
    view().flex_col().child(dynamic(build))
}

/// The View and Help disclosures (and the scan-location menu): one panel of
/// menu rows, absolutely placed over the map.
pub(super) fn disclosure(ex: &Explorer, menu: Disclosure, tokens: Signal<Tokens>) -> View {
    let t = tokens.get();
    let (rows, index) = ex
        .read(|disk| (menu_rows(menu, disk), disk.map.controls.menu_index))
        .unwrap_or_default();
    let title = match menu {
        Disclosure::Source => "SCAN LOCATION",
        Disclosure::View => "VIEW OPTIONS",
        Disclosure::Help => "KEYBOARD",
    };
    let mut panel = view()
        .test_id("controls-disclosure")
        .absolute()
        .top(px(70.0))
        .right(px(0.0))
        .w(px(300.0))
        .flex_col()
        .gap(px(6.0))
        .p(px(12.0))
        .bg(rgb(t.base.plate))
        .border_1()
        .border_color(rgb(t.rule_hi))
        .child(vfd::label(title, tokens));
    for (position, (label, command)) in rows.into_iter().enumerate() {
        let id = match command {
            Command::Home => "disk-home",
            Command::Volume => "disk-system",
            Command::Choose => "map-choose-folder",
            Command::Hidden => "map-hidden",
            Command::Apparent => "map-apparent",
            Command::Key("[") => "map-depth-less",
            Command::Key("]") => "map-depth-more",
            Command::Key("+") => "map-zoom-in",
            Command::Key("-") => "map-zoom-out",
            Command::Key("0") => "map-reset",
            _ => "map-command",
        };
        let ex = ex.clone();
        panel = panel.child(
            button(id, label, tokens, move || ex.command(command)).bg(rgb(if position == index {
                t.selection
            } else {
                t.base.plate
            })),
        );
    }
    if menu == Disclosure::Help {
        for line in [
            "Arrows / HJKL   Select a tile",
            "W               Findings",
            "↑ ↓ / Enter     Choose / inspect finding",
            "Enter           Open folder",
            "Backspace       Up one folder",
            "Tab             Files list",
            "B / F           Back / Forward",
            "M               Next mode",
            "/               Filter",
            "[ / ]           Fewer / more levels",
            "+ / − / 0       Zoom / reset",
            "X               Review cleanup",
            "C / R           Cancel / scan again",
            "S / V           Scan / View menu",
            "D               Back to Top",
            "Esc             Back out, then Top",
        ] {
            panel = panel.child(small(line, &t).whitespace_nowrap());
        }
    }
    panel.child(small(
        if menu == Disclosure::Help {
            "Esc closes keyboard help"
        } else {
            "↑ ↓ choose · Enter apply · Esc close"
        },
        &t,
    ))
}

/// The kinds legend, the filter match line and the hovered path: made once, the
/// two texts follow the explorer.
pub(super) fn legend(ex: &Explorer, t: &Tokens) -> View {
    let t = *t;
    let matched = {
        let ex = ex.clone();
        move || {
            ex.read(|disk| {
                disk.folder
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
            })
            .flatten()
            .unwrap_or_default()
        }
    };
    let mut kinds = view()
        .test_id("map-kind-legend")
        .flex_row()
        .flex_wrap()
        .gap(px(6.0));
    for kind in Category::ALL {
        let style = kind_style(&t, kind, 0);
        kinds = kinds.child(
            view()
                .flex_row()
                .items_center()
                .gap(px(3.0))
                .child(view().w(px(8.0)).h(px(8.0)).bg(rgb(style.strip)))
                .child(small(kind.label(), &t)),
        );
    }
    kinds = kinds.child(small(
        "//// Rebuildable or reclaimable · inspect before cleanup",
        &t,
    ));
    let hover = {
        let ex = ex.clone();
        move || {
            ex.0.hover.get();
            ex.read(hovered_path).flatten().unwrap_or_default()
        }
    };
    view()
        .flex_col()
        .child(kinds)
        .child(
            text(matched)
                .test_id("map-matched")
                .text_size(px(10.0))
                .text_color(rgb(t.silk_dim)),
        )
        .child(
            text(hover)
                .test_id("map-hover-path")
                .text_size(px(10.0))
                .text_color(rgb(t.silk_dim)),
        )
}

/// The path of the hovered tile.
pub(super) fn hovered_path(disk: &DiskSession) -> Option<String> {
    let TileKind::Node { crumbs } = disk.map.hovered.as_ref()? else {
        return None;
    };
    let folder = disk.folder.as_ref()?;
    node_path(folder.hierarchy.as_ref()?, &folder.path, crumbs)
        .map(|path| path.display().to_string())
}

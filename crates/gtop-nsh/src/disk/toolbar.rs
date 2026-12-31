//! The sibling menu, the filter field and the hovered path.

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
    // As high as its rows, up to what the menu had; more of them scroll. With no
    // sibling it keeps one empty row, so the open menu is still seen.
    let height = {
        let count = count.clone();
        move || px((count().max(1) as f32 * SIBLING_HEIGHT).min(160.0))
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
        .flex_col()
        .h(height)
        .flex_none()
        .overflow_hidden()
        .child(list.flex_1().min_h(px(0.0)))
}

/// The filter: a text field, as FIND is. It owns the typed text while it has the
/// keyboard, with the caret, the selection and the key repeat of a native field;
/// the slash key and a press on it give it the keyboard. Enter applies the filter
/// and Escape clears it.
pub(super) fn filter_field(ex: &Explorer, tokens: Signal<Tokens>) -> View {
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

/// The path of the hovered tile.
pub(super) fn hovered_path(disk: &DiskSession) -> Option<String> {
    let TileKind::Node { crumbs } = disk.map.hovered.as_ref()? else {
        return None;
    };
    let folder = disk.folder.as_ref()?;
    node_path(folder.hierarchy.as_ref()?, &folder.path, crumbs)
        .map(|path| path.display().to_string())
}

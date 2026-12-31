//! The Rust views that `ui/Disk*.tsx` places: the treemap, the lists, the filter
//! field, the resize edge and the screws. They read the explorer themselves. Each one
//! that draws with the palette is made again for a new one.

use super::*;
use crate::tsx;

/// A region made again for a new palette, and with what `build` reads while it makes.
fn painted<E: IntoElements + 'static>(
    build: impl Fn(&Explorer, &Tokens) -> E + 'static,
) -> impl IntoElement {
    let (explorer, tokens) = (explorer(), tsx::keys().model.tokens);
    dynamic(move || build(&explorer, &tokens.get()))
}

/// The treemap.
#[component]
pub fn DiskMap() -> impl IntoElement {
    painted(treemap_canvas)
}

/// The path of the hovered tile.
#[component]
pub fn DiskHover() -> impl IntoElement {
    let (ex, tokens) = (explorer(), tsx::keys().model.tokens);
    text(move || {
        ex.0.hover.get();
        ex.read(hovered_path).flatten().unwrap_or_default()
    })
    .test_id("map-hover-path")
    .text_size(px(10.0))
    .text_color(move || rgb(tokens.get().silk_dim))
}

/// The filter field. It is made once, so it keeps its text, its caret and the
/// keyboard.
#[component]
pub fn DiskFilter() -> impl IntoElement {
    filter_field(&explorer(), tsx::keys().model.tokens)
}

/// The sibling folders of a breadcrumb.
#[component]
pub fn DiskSiblings() -> impl IntoElement {
    painted(sibling_menu)
}

/// The list of what is worth a look.
#[component]
pub fn DiskFindings() -> impl IntoElement {
    painted(findings)
}

/// The folders and files of the shown folder.
#[component]
pub fn DiskEntries() -> impl IntoElement {
    painted(entries)
}

/// The folder's own rows, paged: what shows while the scan has no hierarchy.
#[component]
pub fn DiskFolderRows() -> impl IntoElement {
    let (ex, tokens) = (explorer(), tsx::keys().model.tokens);
    dynamic(move || {
        tokens.get();
        folder_rows(&ex, tokens)
    })
}

/// The left edge of the inspector: it drags the width, a double press resets it.
#[component]
pub fn InspectorEdge() -> impl IntoElement {
    let explorer = explorer();
    let window = explorer.0.window;
    resize_edge(&tsx::keys().model, &explorer, window)
}

/// The Trash question.
#[component]
pub fn DiskQuestion() -> impl IntoElement {
    let (ex, tokens) = (explorer(), tsx::keys().model.tokens);
    dynamic(move || trash_strip(&ex, tokens))
}

/// The corner screws of the inspector.
#[component]
pub fn DiskScrews() -> impl IntoElement {
    painted(|_, t| vfd::screws(t, "disk"))
}

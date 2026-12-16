//! The disk treemap canvas: the layout cache, the hit test and the pure painter.
//!
//! The model (`gtop_model::disk_map`) owns the tiles and the viewport. This file
//! turns them into canvas commands. [`paint`] takes everything it reads as plain
//! values and a text measurer, so a test reads its `Painter::finish` ops without
//! a window. The measurer is [`platform_measure`] (NSH's `measure_text`) in the
//! app and a monospace stub in the unit tests (plan E9: the headless text engine
//! only approximates the bundled faces).
//!
//! The drawing follows the GPUI painter in `crates/gtop/src/disk/treemap.rs`:
//! one filled rect per tile with a 1 point inner border, hatch lines over
//! reclaimable tiles, a 3 point kind strip on a directory's header band, the
//! name clipped to the band and the size right-aligned, and a 2 point selection
//! edge over everything.

use std::{rc::Rc, sync::Arc};

use gtop_disk::{
    exploration::{Mode, age_label},
    filter::Matches,
    tree::Node,
    treemap::{self, LayoutOptions, Rect, Tile, TileKind},
};
use gtop_model::{
    disk_map::{MapLayout, MapModel, coverage, coverage_tag},
    disk_session::DiskSession,
    model::bytes,
    palette::{Tokens, kind_style, mix, readable_text},
};
use nsh_core::{
    Bounds, Color, Point, Points, Size,
    canvas::{CanvasTextAlign, CanvasTextBaseline},
    prelude::*,
};

use crate::theme::JETBRAINS_MONO;

/// Narrowest band a label is drawn in, in points.
const LABEL_MIN_WIDTH: f32 = 44.0;
/// Least band height for the label of a tile with a header band.
const HEADER_LABEL_MIN_HEIGHT: f32 = 12.0;
/// Least tile height for the label of a tile without one.
const LABEL_MIN_HEIGHT: f32 = 16.0;
/// The height of the line a label sits in.
const LABEL_LINE: f32 = 17.0;
/// Font size of a depth 0 name.
const NAME_SIZE: f32 = 12.0;
/// Font size of every other label.
const LABEL_SIZE: f32 = 11.0;

/// What the painter counted, for the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// Tiles filled: one fill rect each.
    pub tiles: usize,
    /// Tiles with hatch lines over them.
    pub hatched: usize,
    /// Tiles whose name was drawn.
    pub labelled: usize,
}

/// Everything the painter reads. `tiles` are already moved by the viewport.
pub struct Frame<'a> {
    pub root: &'a Node,
    pub tiles: &'a [Tile],
    pub selected: Option<&'a TileKind>,
    pub hovered: Option<&'a TileKind>,
    /// The selected tile's rectangle, to draw its edge over the descendants.
    pub selected_rect: Option<Rect>,
    pub mode: Mode,
    pub matches: Option<&'a Matches>,
    /// Seconds since the epoch, for the age mode.
    pub now: i64,
    pub tokens: &'a Tokens,
}

/// An opaque canvas color from an `0xRRGGBB` value.
fn solid(color: u32) -> Color {
    Color((color << 8) | 0xff)
}

fn bounds(rect: Rect) -> Bounds<Points> {
    Bounds::new(
        Point::new(Points(rect.x), Points(rect.y)),
        Size::new(Points(rect.w), Points(rect.h)),
    )
}

fn font(size: f32) -> String {
    format!("{size}px \"{JETBRAINS_MONO}\"")
}

/// The fill of a tile: the selection color, the dimmed well, an age color in
/// the age mode, else the kind's own.
fn fill_of(
    frame: &Frame,
    tile: &Tile,
    dimmed: bool,
    age: Option<&'static str>,
    kind_fill: u32,
) -> u32 {
    let t = frame.tokens;
    if frame.selected == Some(&tile.kind) {
        t.selection
    } else if dimmed {
        t.well
    } else if frame.mode == Mode::Age {
        match age {
            Some("Today") => t.selection,
            Some("This week") => mix(t.base.led, t.well, 0.16),
            Some("This month") => mix(t.base.led, t.well, 0.1),
            Some("This year") => mix(t.base.hot, t.well, 0.1),
            Some("Over a year") => mix(t.base.hot, t.well, 0.16),
            _ => t.base.plate,
        }
    } else {
        kind_fill
    }
}

/// The name and the size text of a tile.
fn texts(frame: &Frame, tile: &Tile, node: Option<&Node>) -> (String, String) {
    match &tile.kind {
        TileKind::Node { .. } => node.map_or((String::new(), String::new()), |node| {
            let value = match frame.mode {
                Mode::Age => format!(
                    "{} · {}",
                    bytes(node.bytes),
                    age_label(node.modified, frame.now)
                ),
                Mode::Files => format!("{} files", node.files),
                Mode::Size => bytes(node.bytes),
            };
            let size = match coverage_tag(node) {
                Some(tag) => format!("{tag} · {value}"),
                None => value,
            };
            (node.name.to_string(), size)
        }),
        TileKind::Others { count, .. } => (format!("Other · {count} items"), String::new()),
    }
}

/// Draws the tiles. `measure(text, size)` is the width of one line of `text`
/// in the label font at `size` points.
pub fn paint(frame: &Frame, measure: &dyn Fn(&str, f32) -> f32) -> (Painter, Drawn) {
    let t = frame.tokens;
    let mut drawn = Drawn::default();
    let mut painter = Painter::new().line_width(1.0);
    for tile in frame.tiles {
        let crumbs = tile.crumbs();
        let dimmed = frame
            .matches
            .is_some_and(|found| found.keep(crumbs).is_none());
        let node = frame.root.resolve(crumbs);
        let age = node.map(|node| age_label(node.modified, frame.now));
        let style = kind_style(
            t,
            node.map_or(Default::default(), |node| node.category),
            tile.depth as usize,
        );
        let fill = fill_of(frame, tile, dimmed, age, style.fill);
        let edge = if frame.selected == Some(&tile.kind) {
            t.base.led
        } else if frame.hovered == Some(&tile.kind) {
            t.rule_hi
        } else {
            t.rule
        };
        painter = painter
            .fill_style(solid(fill))
            .fill_rect(
                Points(tile.rect.x),
                Points(tile.rect.y),
                Points(tile.rect.w),
                Points(tile.rect.h),
            )
            .stroke_style(solid(edge))
            .stroke_rect(bounds(tile.rect.inset(0.5)));
        drawn.tiles += 1;

        if !dimmed && node.is_some_and(|node| node.reclaim.is_some() && !node.in_cloud) {
            let inner = tile.rect.inset(1.0);
            let hatch = if fill == style.fill {
                style.hatch
            } else {
                mix(readable_text(fill, t.base.silk), fill, 0.10)
            };
            painter = painter
                .save()
                .begin_path()
                .rect(bounds(inner))
                .clip()
                .stroke_style(solid(hatch))
                .begin_path();
            for [(x1, y1), (x2, y2)] in treemap::hatch_segments(inner) {
                painter = painter
                    .move_to(Points(x1), Points(y1))
                    .line_to(Points(x2), Points(y2));
            }
            painter = painter.stroke().restore();
            drawn.hatched += 1;
        }
        if let Some(header) = tile.header {
            painter = painter.fill_style(solid(style.strip)).fill_rect(
                Points(header.x + 1.0),
                Points(header.y + 1.0),
                Points(3.0),
                Points((header.h - 2.0).max(0.0)),
            );
        }

        let text = if fill == style.fill {
            style.text
        } else {
            readable_text(fill, t.base.silk)
        };
        let (name, mut size_text) = texts(frame, tile, node);
        let band = tile.header.unwrap_or(tile.rect);
        let minimum_height = if tile.header.is_some() {
            HEADER_LABEL_MIN_HEIGHT
        } else {
            LABEL_MIN_HEIGHT
        };
        if band.w < LABEL_MIN_WIDTH || band.h < minimum_height {
            continue;
        }
        let split = tile.header.is_some() || node.is_some_and(|node| !coverage(node).is_empty());
        let mut size_width = 0.0;
        if split {
            size_width = measure(&size_text, LABEL_SIZE);
            if size_width > band.w - 8.0
                && let Some(tag) = node.and_then(coverage_tag)
            {
                size_text = tag.to_string();
                size_width = measure(&size_text, LABEL_SIZE);
            }
        }
        let label = if split {
            name
        } else {
            format!("{name} {size_text}")
        };
        let name_size = if tile.depth == 0 {
            NAME_SIZE
        } else {
            LABEL_SIZE
        };
        let name_width = if split {
            (band.w - size_width - 12.0).max(0.0)
        } else {
            band.w
        };
        let middle = band.y + 1.0 + LABEL_LINE / 2.0;
        painter = painter
            .font(&font(name_size))
            .fill_style(solid(text))
            .text_baseline(CanvasTextBaseline::Middle)
            .text_align(CanvasTextAlign::Left)
            .save()
            .begin_path()
            .rect(bounds(Rect::new(band.x, band.y, name_width, band.h)))
            .clip()
            .fill_text(&label, Points(band.x + 6.0), Points(middle))
            .restore();
        drawn.labelled += 1;
        if split {
            painter = painter
                .font(&font(LABEL_SIZE))
                .text_align(CanvasTextAlign::Right)
                .save()
                .begin_path()
                .rect(bounds(band))
                .clip()
                .fill_text(&size_text, Points(band.right() - 4.0), Points(middle))
                .restore();
        }
    }
    if let Some(rect) = frame.selected_rect {
        painter = painter
            .stroke_style(solid(t.base.led))
            .line_width(2.0)
            .stroke_rect(bounds(rect.inset(1.0)));
    }
    (painter, drawn)
}

/// Seconds since the epoch.
pub fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// Lays the tiles out again when anything the layout depends on changed: the
/// scanned root, the canvas size, the mode, the depth or the applied filter. The
/// same keys as the GPUI painter's measure step. Returns the tiles moved by the
/// viewport.
pub fn layout_tiles(map: &MapModel, hierarchy: Option<&Arc<Node>>, size: (f32, f32)) -> Vec<Tile> {
    let mode = map.mode;
    let depth = map.draw_depth();
    let key = format!("{}:{}", map.applied, map.committed_filter);
    let mut frame = map.frame.borrow_mut();
    if !same_layout(&frame, hierarchy, size, mode, depth, &key) {
        let matches: Option<Rc<Matches>> = hierarchy.and_then(|root| map.layout_matches(root));
        frame.tiles = hierarchy.map_or_else(Vec::new, |root| {
            treemap::layout_filtered(
                root,
                &[],
                Rect::new(0.0, 0.0, size.0, size.1),
                mode.metric(),
                &LayoutOptions {
                    max_depth: depth,
                    ..Default::default()
                },
                if map.applied {
                    matches.as_deref()
                } else {
                    None
                },
            )
        });
        frame.size = size;
        frame.root = hierarchy.cloned();
        frame.mode = mode;
        frame.depth = depth;
        frame.filter = key;
    }
    let viewport = map.viewport;
    frame
        .tiles
        .iter()
        .map(|tile| Tile {
            kind: tile.kind.clone(),
            rect: viewport.rect(tile.rect),
            depth: tile.depth,
            header: tile.header.map(|band| viewport.rect(band)),
        })
        .collect()
}

fn same_layout(
    frame: &MapLayout,
    hierarchy: Option<&Arc<Node>>,
    size: (f32, f32),
    mode: Mode,
    depth: u32,
    key: &str,
) -> bool {
    let same_root = match (&frame.root, hierarchy) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    same_root
        && frame.size == size
        && frame.mode == mode
        && frame.depth == depth
        && frame.filter == key
}

/// The canvas commands of the session's treemap in a canvas of `size`. An empty
/// painter while no hierarchy has arrived.
pub fn paint_session(
    session: &DiskSession,
    size: (f32, f32),
    tokens: &Tokens,
    measure: &dyn Fn(&str, f32) -> f32,
) -> (Painter, Drawn) {
    let hierarchy = session
        .folder
        .as_ref()
        .and_then(|folder| folder.hierarchy.clone());
    let tiles = layout_tiles(&session.map, hierarchy.as_ref(), size);
    let Some(root) = hierarchy else {
        return (Painter::new(), Drawn::default());
    };
    let map = &session.map;
    let matches = map.matches(&root);
    let selected_rect = map.selected.as_ref().and_then(|selected| {
        map.frame
            .borrow()
            .tiles
            .iter()
            .find(|tile| &tile.kind == selected)
            .map(|tile| map.viewport.rect(tile.rect))
    });
    paint(
        &Frame {
            root: &root,
            tiles: &tiles,
            selected: map.selected.as_ref(),
            hovered: map.hovered.as_ref(),
            selected_rect,
            mode: map.mode,
            matches: matches.as_deref(),
            now: now_seconds(),
            tokens,
        },
        measure,
    )
}

/// The tile under a point of the canvas, in the canvas's own coordinates.
pub fn tile_at(map: &MapModel, x: f32, y: f32) -> Option<TileKind> {
    let (x, y) = map.viewport.inverse(x, y);
    let frame = map.frame.borrow();
    treemap::hit(&frame.tiles, x, y).map(|tile| tile.kind.clone())
}

/// A text measurer over the platform's text engine: the width of one line of
/// `text` in the label font at `size` points. Only inside a running app.
pub fn platform_measure(text: &str, size: f32) -> f32 {
    measure_text(&font(size), text).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_font_is_the_bundled_mono_face_in_css_shorthand() {
        assert_eq!(font(11.0), "11px \"JetBrains Mono\"");
        assert!(nsh_core::canvas::CanvasFont::parse(&font(12.0)).is_some());
    }

    #[test]
    fn a_tile_is_hit_where_the_viewport_puts_it() {
        let map = MapModel::default();
        map.frame.borrow_mut().tiles = vec![Tile {
            kind: TileKind::Node { crumbs: vec![0] },
            rect: Rect::new(10.0, 10.0, 100.0, 50.0),
            depth: 0,
            header: None,
        }];
        assert!(tile_at(&map, 20.0, 20.0).is_some());
        assert!(tile_at(&map, 200.0, 20.0).is_none());
    }
}

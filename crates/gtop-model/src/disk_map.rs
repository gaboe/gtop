//! The disk map model: the treemap's selection, navigation, filter, caches and
//! key map. It holds no view handle. The GPUI view draws it and applies its
//! scroll requests.

use crate::{
    disk_controls as controls,
    disk_scan::{self, Folder, ScanState},
    disk_session::*,
    inspector_model,
    model::bytes,
};
use gtop_disk::exploration::{draw_depth, escape, Escape, History, Mode, Viewport};
use gtop_disk::{
    tree::{Metric, Node},
    treemap::{LayoutOptions, Tile, TileKind},
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

mod session;

/// What the last paint laid out. The model reads the tiles and the size for
/// keyboard moves and zoom. The GPUI view writes them on each paint.
#[derive(Default)]
pub struct MapLayout {
    pub size: (f32, f32),
    pub root: Option<Arc<Node>>,
    pub tiles: Vec<Tile>,
    pub mode: Mode,
    pub depth: u32,
    pub filter: String,
}

#[derive(Default)]
pub struct MapModel {
    pub controls: controls::Controls,
    pub mode: Mode,
    pub depth: u32,
    pub filter: String,
    pub committed_filter: String,
    pub filtering: bool,
    pub applied: bool,
    pub viewport: Viewport,
    pub history: History,
    pub siblings: Option<PathBuf>,
    pub sibling_index: usize,
    pub sibling_scroll: Option<ScrollIntent>,
    pub scan_root: Option<(PathBuf, Arc<Node>)>,
    pub selected: Option<TileKind>,
    pub hovered: Option<TileKind>,
    pub frame: Rc<RefCell<MapLayout>>,
    pub entry_scroll: Option<ScrollIntent>,
    pub listing: RefCell<Option<Listing>>,
    pub matches: RefCell<Option<FilterCache>>,
    pub committed_matches: RefCell<Option<FilterCache>>,
    pub insights: RefCell<Option<InsightCache>>,
    pub finding_cursor: Option<usize>,
    pub finding_scroll: Option<ScrollIntent>,
    pub previous_result: bool,
    pub pending_selection: Option<disk_scan::Row>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub clock: Option<i64>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub filter_searches: std::cell::Cell<usize>,
}

pub struct InsightCache {
    root: Arc<Node>,
    now: i64,
    findings: Rc<Vec<gtop_disk::insights::Candidate>>,
}

pub struct FilterCache {
    root: Arc<Node>,
    query: String,
    pub mode: Mode,
    pub matches: Option<Rc<gtop_disk::filter::Matches>>,
}

pub struct Listing {
    root: Arc<Node>,
    pub mode: Mode,
    pub depth: u32,
    pub filter: String,
    entries: Rc<Vec<Entry>>,
    pub applied: bool,
}

impl MapModel {
    pub fn leave_findings_navigation(&mut self) {
        self.finding_cursor = None;
    }

    pub fn findings(
        &self,
        root: &Arc<Node>,
        observed: std::time::SystemTime,
    ) -> Rc<Vec<gtop_disk::insights::Candidate>> {
        let now = observed
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        #[cfg(any(test, feature = "test-hooks"))]
        let now = self.clock.unwrap_or(now);
        let mut cache = self.insights.borrow_mut();
        if let Some(cached) = cache.as_ref() {
            if Arc::ptr_eq(&cached.root, root) && cached.now == now {
                return cached.findings.clone();
            }
        }
        let findings = Rc::new(gtop_disk::insights::worth_a_look(root, now, 24));
        *cache = Some(InsightCache {
            root: root.clone(),
            now,
            findings: findings.clone(),
        });
        findings
    }
    pub fn draw_depth(&self) -> u32 {
        if self.depth == 0 {
            4
        } else {
            self.depth
        }
    }
    pub fn reset_navigation(&mut self) {
        self.finding_cursor = None;
        self.selected = None;
        self.pending_selection = None;
        self.hovered = None;
        self.viewport = Viewport::default();
        self.siblings = None;
        *self.frame.borrow_mut() = MapLayout::default();
        *self.listing.borrow_mut() = None;
    }
    pub fn matches(&self, root: &Arc<Node>) -> Option<Rc<gtop_disk::filter::Matches>> {
        self.cached_matches(root, &self.filter, &self.matches)
    }
    pub fn layout_matches(&self, root: &Arc<Node>) -> Option<Rc<gtop_disk::filter::Matches>> {
        if !self.applied {
            return None;
        }
        if self.committed_filter == self.filter {
            return self.matches(root);
        }
        self.cached_matches(root, &self.committed_filter, &self.committed_matches)
    }
    pub fn cached_matches(
        &self,
        root: &Arc<Node>,
        query: &str,
        cache: &RefCell<Option<FilterCache>>,
    ) -> Option<Rc<gtop_disk::filter::Matches>> {
        let mut cache = cache.borrow_mut();
        if let Some(cached) = cache.as_ref() {
            if Arc::ptr_eq(&cached.root, root) && cached.query == query && cached.mode == self.mode
            {
                return cached.matches.clone();
            }
        }
        #[cfg(any(test, feature = "test-hooks"))]
        self.filter_searches.set(self.filter_searches.get() + 1);
        let matches = gtop_disk::filter::filter(root, &[], query).map(Rc::new);
        *cache = Some(FilterCache {
            root: root.clone(),
            query: query.to_owned(),
            mode: self.mode,
            matches: matches.clone(),
        });
        matches
    }
    pub fn entries(&self, root: &Arc<Node>) -> Rc<Vec<Entry>> {
        let mut listing = self.listing.borrow_mut();
        if let Some(cached) = &*listing {
            if Arc::ptr_eq(&cached.root, root)
                && cached.mode == self.mode
                && cached.depth == self.draw_depth()
                && cached.filter == self.committed_filter
                && cached.applied == self.applied
            {
                return cached.entries.clone();
            }
        }
        let matches = self.layout_matches(root);
        let rows = entries_filtered(
            root,
            self.mode.metric(),
            self.draw_depth(),
            if self.applied {
                matches.as_deref()
            } else {
                None
            },
        );
        let entries = Rc::new(rows);
        *listing = Some(Listing {
            root: root.clone(),
            mode: self.mode,
            depth: self.draw_depth(),
            filter: self.committed_filter.clone(),
            entries: entries.clone(),
            applied: self.applied,
        });
        entries
    }
}

pub struct Entry {
    pub kind: TileKind,
    pub label: String,
    pub visible_label: Option<String>,
    pub depth: usize,
}

pub fn finding_locations(
    findings: &[gtop_disk::insights::Candidate],
) -> Vec<(usize, Vec<usize>, bool)> {
    let mut rows = Vec::new();
    for (index, finding) in findings.iter().enumerate() {
        let locations = finding.locations();
        rows.push((index, locations[0].clone(), false));
        if !finding.children.is_empty() {
            rows.extend(locations.into_iter().map(|crumbs| (index, crumbs, true)));
        }
    }
    rows
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn entries(root: &Node) -> Vec<Entry> {
    entries_with(root, Metric::Bytes, 4)
}
#[cfg(any(test, feature = "test-hooks"))]
pub fn entries_with(root: &Node, metric: Metric, depth: u32) -> Vec<Entry> {
    entries_filtered(root, metric, depth, None)
}

pub fn entries_filtered(
    root: &Node,
    metric: Metric,
    depth: u32,
    matches: Option<&gtop_disk::filter::Matches>,
) -> Vec<Entry> {
    pub fn visit(
        node: &Node,
        crumbs: &mut Vec<usize>,
        out: &mut Vec<Entry>,
        metric: Metric,
        depth: u32,
        matches: Option<&gtop_disk::filter::Matches>,
    ) {
        let mut children: Vec<_> = node
            .children
            .iter()
            .enumerate()
            .filter(|(index, child)| {
                let mut path = crumbs.clone();
                path.push(*index);
                matches.map_or(child.value(metric) > 0, |found| found.keep(&path).is_some())
            })
            .collect();
        children.sort_by_key(|(index, child)| {
            let mut path = crumbs.clone();
            path.push(*index);
            std::cmp::Reverse(matches.map_or(child.value(metric), |found| {
                found.keep(&path).map_or(0, |keep| {
                    gtop_disk::filter::Matches::value(keep, child, metric)
                })
            }))
        });
        let positive_count = children
            .iter()
            .filter(|(index, child)| {
                let mut path = crumbs.clone();
                path.push(*index);
                matches.map_or(child.value(metric), |found| {
                    found.keep(&path).map_or(0, |keep| {
                        gtop_disk::filter::Matches::value(keep, child, metric)
                    })
                }) > 0
            })
            .count();
        let kept = positive_count.min(LayoutOptions::default().max_children);
        let mut positive_rank = 0;
        for (index, child) in &children {
            let mut path = crumbs.clone();
            path.push(*index);
            let weight = matches.map_or(child.value(metric), |found| {
                found.keep(&path).map_or(0, |keep| {
                    gtop_disk::filter::Matches::value(keep, child, metric)
                })
            });
            if weight > 0 && positive_rank == kept && positive_count > kept {
                out.push(Entry {
                    kind: TileKind::Others {
                        crumbs: crumbs.clone(),
                        count: positive_count - kept,
                    },
                    label: format!(
                        "Other · {} items · {}",
                        positive_count - kept,
                        bytes(
                            children
                                .iter()
                                .map(|(index, node)| {
                                    let mut path = crumbs.clone();
                                    path.push(*index);
                                    let keep = matches.and_then(|found| found.keep(&path));
                                    let weight = matches.map_or(node.value(metric), |_| {
                                        keep.map_or(0, |keep| {
                                            gtop_disk::filter::Matches::value(keep, node, metric)
                                        })
                                    });
                                    let bytes = matches.map_or(node.bytes, |_| {
                                        keep.map_or(0, |keep| {
                                            gtop_disk::filter::Matches::value(
                                                keep,
                                                node,
                                                Metric::Bytes,
                                            )
                                        })
                                    });
                                    (weight, bytes)
                                })
                                .filter(|(weight, _)| *weight > 0)
                                .skip(kept)
                                .map(|(_, bytes)| bytes)
                                .sum()
                        )
                    ),
                    visible_label: None,
                    depth: crumbs.len(),
                });
            }

            crumbs.push(*index);
            out.push(Entry {
                kind: TileKind::Node {
                    crumbs: crumbs.clone(),
                },
                label: format!(
                    "{} · {}{} · {}",
                    child.name,
                    bytes(child.bytes),
                    coverage(child),
                    gtop_disk::classify::description(child)
                ),
                visible_label: Some(format!(
                    "{} · {} · {}{}",
                    child.category.label(),
                    child.name,
                    bytes(child.bytes),
                    coverage(child)
                )),
                depth: crumbs.len() - 1,
            });
            if (weight == 0 || positive_rank < kept) && crumbs.len() < depth as usize {
                visit(child, crumbs, out, metric, depth, matches);
            }
            crumbs.pop();
            if weight > 0 {
                positive_rank += 1;
            }
        }
        for (index, child) in node.children.iter().enumerate().filter(|(index, child)| {
            let mut path = crumbs.clone();
            path.push(*index);
            matches.is_none() && child.value(metric) == 0
        }) {
            let mut path = crumbs.clone();
            path.push(index);
            out.push(Entry {
                kind: TileKind::Node { crumbs: path },
                label: format!(
                    "{} · {}{} · {}",
                    child.name,
                    bytes(child.bytes),
                    coverage(child),
                    gtop_disk::classify::description(child)
                ),
                visible_label: Some(format!(
                    "{} · {} · {}{}",
                    child.category.label(),
                    child.name,
                    bytes(child.bytes),
                    coverage(child)
                )),
                depth: crumbs.len(),
            });
        }
    }
    let mut out = Vec::new();
    visit(root, &mut Vec::new(), &mut out, metric, depth, matches);
    out
}

pub fn coverage_tag(node: &Node) -> Option<&'static str> {
    if node.in_cloud {
        Some("CLOUD")
    } else if node.skipped_volume {
        Some("VOL")
    } else if !node.complete || node.read_error || node.unreadable > 0 {
        Some("PART")
    } else if node.shared {
        Some("SHARED")
    } else {
        None
    }
}

pub fn coverage(node: &Node) -> &'static str {
    if node.in_cloud {
        " · in cloud"
    } else if node.skipped_volume {
        " · other volume"
    } else if !node.complete || node.read_error || node.unreadable > 0 {
        " · incomplete"
    } else if node.shared {
        " · counted elsewhere"
    } else {
        ""
    }
}

pub fn node_path(root: &Node, base: &Path, crumbs: &[usize]) -> Option<PathBuf> {
    let mut path = base.to_path_buf();
    let mut node = root;
    for &index in crumbs {
        node = node.children.get(index)?;
        path.push(node.filesystem_name());
    }
    Some(path)
}

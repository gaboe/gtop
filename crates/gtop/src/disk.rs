#![cfg_attr(
    dylint_lib = "gmac_lints",
    allow(large_file, reason = "split pending; tracked by the 800-line cap")
)]
use crate::{disk_scan::ScanState, model::bytes, rack::RackButton, Monitor};
use gpui::{prelude::*, *};
use gpui_component::{
    button::{Button, ButtonVariants},
    Disableable, Sizable,
};
use std::{cell::RefCell, sync::Arc, time::Instant};

pub(crate) mod treemap;

#[cfg(test)]
use {
    gtop_disk::exploration::Viewport,
    gtop_disk::tree::{Metric, Node},
    gtop_model::disk_scan::{self, Confirmation, Folder},
    std::{
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc, Mutex,
        },
    },
};

use gtop_model::{disk_map::*, disk_session::*};
use std::{
    ops::{Deref, DerefMut},
    rc::Rc,
};

/// The disk explorer view. The session lives in gtop-model; this wrapper adds
/// the GPUI scroll handles and the map paint record.
pub(super) struct Disk {
    model: DiskSession,
    scroll: ScrollHandle,
    siblings_scroll: UniformListScrollHandle,
    entries_scroll: UniformListScrollHandle,
    findings_scroll: UniformListScrollHandle,
    paint: Rc<RefCell<treemap::MapFrame>>,
}

impl Disk {
    pub(super) fn new(visible: bool) -> Self {
        Self::wrap(DiskSession::new(visible))
    }

    #[cfg(test)]
    fn with_home(home: PathBuf) -> Self {
        Self::wrap(DiskSession::with_home(home))
    }

    fn wrap(session: DiskSession) -> Self {
        Self {
            model: session,
            scroll: ScrollHandle::new(),
            siblings_scroll: UniformListScrollHandle::new(),
            entries_scroll: UniformListScrollHandle::new(),
            findings_scroll: UniformListScrollHandle::new(),
            paint: Rc::default(),
        }
    }

    /// Applies the scroll requests that the model made since the last render.
    pub(crate) fn apply_scrolls(&mut self) {
        if let Some(intent) = self.scroll_request.take() {
            match intent {
                ScrollIntent::Top => self.scroll.set_offset(point(px(0.), px(0.))),
                ScrollIntent::Nearest(child) => self.scroll.scroll_to_item(child),
            }
        }
        if let Some(intent) = self.map.sibling_scroll.take() {
            let (index, strategy) = uniform_scroll(intent);
            self.siblings_scroll.scroll_to_item(index, strategy);
        }
        if let Some(intent) = self.map.entry_scroll.take() {
            let (index, strategy) = uniform_scroll(intent);
            self.entries_scroll.scroll_to_item(index, strategy);
        }
        if let Some(intent) = self.map.finding_scroll.take() {
            let (index, strategy) = uniform_scroll(intent);
            self.findings_scroll.scroll_to_item(index, strategy);
        }
    }
}

fn uniform_scroll(intent: ScrollIntent) -> (usize, ScrollStrategy) {
    match intent {
        ScrollIntent::Top => (0, ScrollStrategy::Top),
        ScrollIntent::Nearest(index) => (index, ScrollStrategy::Nearest),
    }
}

impl Deref for Disk {
    type Target = DiskSession;

    fn deref(&self) -> &DiskSession {
        &self.model
    }
}

impl DerefMut for Disk {
    fn deref_mut(&mut self) -> &mut DiskSession {
        &mut self.model
    }
}

impl Monitor {
    pub(super) fn open_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.details = None;
        self.panel_resize.finish();
        self.moment = None;
        self.settings_open = false;
        if let Some(disk) = &mut self.disk {
            disk.reopen(Instant::now(), window.is_visible());
        } else {
            self.disk = Some(Disk::new(window.is_visible()));
            let mut events = self.disk.as_mut().unwrap().events.take().unwrap();
            cx.spawn(async move |entity, cx| {
                use futures::StreamExt;
                while events.next().await.is_some() {
                    if entity
                        .update(cx, |this, cx| {
                            if let Some(disk) = &mut this.disk {
                                disk.consume_mailbox();
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }
    pub(super) fn disk_panel(
        &self,
        panel_width: gtop_model::details_width::DetailWidth,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let disk = self.disk.as_ref().filter(|d| d.open)?;
        let t = self.draft.unwrap_or(self.settings.base()).tokens();
        let mut body = div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.));
        if disk
            .folder
            .as_ref()
            .is_some_and(|folder| folder.hierarchy.is_some())
        {
            body = self.treemap_inspector(cx);
        } else if let Some(folder) = &disk.folder {
            let state = match &folder.state {
                ScanState::Scanning => "Scanning · partial sizes".into(),
                ScanState::Complete => {
                    if folder.cached {
                        "Complete · session cache".into()
                    } else {
                        "Complete".into()
                    }
                }
                ScanState::Cancelled => "Cancelled · partial sizes".into(),
                ScanState::Failed(e) => format!("Scan failed: {e}"),
            };
            let mut header = vec![
                crate::rack::label(state, &t).into_any_element(),
                div()
                    .child(format!(
                        "{} · {} items",
                        bytes(folder.allocated),
                        folder.items
                    ))
                    .into_any_element(),
                div()
                    .text_size(px(10.))
                    .child("Attributed blocks · hard links counted once · one volume")
                    .into_any_element(),
                current_path(folder.path.display().to_string()).into_any_element(),
            ];
            let mut crumbs = div().flex().flex_wrap().gap(px(4.));
            let mut ancestors: Vec<_> = folder
                .path
                .ancestors()
                .take_while(|p| p.starts_with(&folder.root))
                .collect();
            ancestors.reverse();
            for (i, path) in ancestors.into_iter().enumerate() {
                let path = path.to_path_buf();
                let name = if path == folder.root {
                    "Root".into()
                } else {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                };
                crumbs = crumbs.child(
                    Button::new(("disk-crumb", i))
                        .label(name)
                        .rack(&t)
                        .small()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.disk.as_mut().unwrap().enter(path.clone());
                            cx.notify();
                        })),
                );
            }
            header.push(crumbs.into_any_element());
            header.push(
                div()
                    .text_size(px(10.))
                    .child(format!(
                        "Observed {}s ago. Moving to Trash does not free space immediately.",
                        folder.observed.elapsed().unwrap_or_default().as_secs()
                    ))
                    .into_any_element(),
            );
            if folder.errors > 0 {
                header.push(div().text_color(rgb(t.base.hot)).text_size(px(11.)).child(format!("{} unreadable entries. Sizes are incomplete. Full Disk Access may allow more folders.", folder.errors)).into_any_element());
            }
            if folder.smaller_items > 0 {
                header.push(
                    div()
                        .child(format!(
                            "{} smaller items · {}. Open a folder to scan its contents.",
                            folder.smaller_items,
                            bytes(folder.smaller_bytes)
                        ))
                        .into_any_element(),
                );
            }
            let row_start = header.len();
            body = body.children(header);
            disk.row_children.borrow_mut().clear();
            for (index, row) in folder.rows.iter().enumerate() {
                disk.row_children
                    .borrow_mut()
                    .push((row.path.clone(), row_start + index));
                let path = row.path.clone();
                let directory = row.directory && !row.skipped_volume && !row.in_cloud;
                let share = row.allocated as f64 / folder.allocated.max(1) as f64;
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
                body = body.child(
                    div()
                        .id(("disk-row", index))
                        .debug_selector(move || format!("disk-row-{index}"))
                        .cursor_pointer()
                        .p(px(6.))
                        .border_b_1()
                        .border_color(rgb(t.rule))
                        .when(index == disk.selected, |d| {
                            d.bg(rgb(if t.light { t.selection } else { t.rule_hi }))
                        })
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .gap(px(8.))
                                .child(div().min_w_0().truncate().child(format!(
                                    "{}{suffix}",
                                    row.path.file_name().unwrap_or_default().to_string_lossy()
                                )))
                                .child(if row.unreadable > 0 {
                                    format!("{} + unknown", bytes(row.allocated))
                                } else {
                                    bytes(row.allocated)
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(t.silk_dim))
                                .child(format!("{:.1}% · {} items", share * 100., row.descendants)),
                        )
                        .child(
                            div().h(px(3.)).w_full().bg(rgb(t.seg_off)).child(
                                div()
                                    .h_full()
                                    .w(relative(share.clamp(0., 1.) as f32))
                                    .bg(rgb(t.base.led)),
                            ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let disk = this.disk.as_mut().unwrap();
                            disk.select(index);
                            if directory {
                                disk.enter(path.clone());
                            }
                            cx.notify();
                        })),
                );
            }
            body = body.child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        Button::new("disk-previous")
                            .disabled(folder.page == 0)
                            .label("Prev")
                            .rack(&t)
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let d = this.disk.as_mut().unwrap();
                                d.change_page(false);
                                cx.notify();
                            })),
                    )
                    .child(format!("{} / {}", folder.page + 1, folder.pages))
                    .child(
                        Button::new("disk-next")
                            .disabled(folder.page + 1 >= folder.pages)
                            .label("Next")
                            .rack(&t)
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let d = this.disk.as_mut().unwrap();
                                d.change_page(true);
                                cx.notify();
                            })),
                    ),
            );
        } else {
            body = body.child(self.disk.as_ref().unwrap().status.clone());
        }
        let mut panel = div()
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.disk.as_mut().unwrap().map.leave_findings_navigation();
                cx.notify();
            }))
            .relative()
            .child(crate::rack::screws(&t, "disk"))
            .flex()
            .flex_col()
            .w(px(panel_width.pixels()))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .bg(rgb(t.base.plate))
            .border_1()
            .border_color(rgb(t.rule_hi))
            .child(
                body.id("disk-body")
                    .debug_selector(|| "disk-body".into())
                    .flex_1()
                    .min_h_0()
                    .when(
                        disk.folder
                            .as_ref()
                            .is_none_or(|folder| folder.hierarchy.is_none()),
                        |body| body.overflow_y_scroll(),
                    )
                    .track_scroll(&disk.scroll),
            );

        if let Some(confirmation) = &disk.confirmation {
            let rendered_proposal = disk.proposal_id;
            panel=panel.child(div().id("disk-confirmation").role(Role::AlertDialog).p(px(12.)).border_1().border_color(rgb(t.base.hot))
                .child(format!("Move {} to Trash? Scanned size {}. Allocated size is a past observation. Incomplete folders may contain more. Trash retains disk space. Finder Put Back is unavailable for items gtop moves to Trash. To restore this item, move it from Trash to its original folder.",confirmation.path.display(),bytes(confirmation.allocated)))
                .child(Button::new("disk-confirm").label("Move to Trash · Y").rack(&t).danger().small().on_click(cx.listener(move |this,_,_,cx| { this.disk.as_mut().unwrap().confirm(rendered_proposal); cx.notify(); })))
                .child(Button::new("disk-keep").label("Keep · N").rack(&t).small().on_click(cx.listener(|this,_,_,cx| { this.disk.as_mut().unwrap().confirmation=None; cx.notify(); }))));
        }
        panel = panel.child(
            div()
                .id("disk-status")
                .debug_selector(|| "disk-status".into())
                .role(Role::Status)
                .px(px(12.))
                .py(px(10.))
                .text_size(px(10.))
                .child(disk.status.clone()),
        );
        Some(panel)
    }
}

fn current_path(path: String) -> Stateful<Div> {
    div()
        .id("disk-current-path")
        .debug_selector(|| "disk-current-path".into())
        .flex_shrink_0()
        .text_size(px(10.))
        .min_w_0()
        .whitespace_nowrap()
        .truncate()
        .child(path)
}

#[cfg(test)]
impl Monitor {
    pub(super) fn prepare_disk_scroll_test(&mut self, home: PathBuf) {
        let mut disk = Disk::with_home(home);
        let start = std::time::Instant::now();
        loop {
            if disk.consume_mailbox() {
                let folder = disk.folder.as_ref().unwrap();
                if folder.state == ScanState::Complete {
                    assert_eq!(folder.rows.len(), 128);
                    assert_eq!(folder.smaller_items, 32);
                    break;
                }
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        disk.select_map_entry_for_test(95);
        self.disk = Some(disk);
    }
    pub(super) fn disk_selected_for_test(&self) -> usize {
        self.disk.as_ref().unwrap().selected_map_entry_for_test()
    }
    pub(super) fn prepare_disk_draw_benchmark(&mut self) {
        let disk = Disk::new(false);
        std::thread::sleep(std::time::Duration::from_millis(250));
        let folder = disk
            .mailbox
            .lock()
            .unwrap()
            .folder
            .take()
            .expect("scan must publish progress")
            .2;
        assert_eq!(
            folder.state,
            ScanState::Scanning,
            "benchmark requires a pending real scan"
        );
        assert!(folder.items > 0);
        let mut disk = disk;
        disk.folder = Some(folder);
        self.disk = Some(disk);
    }
    pub(super) fn assert_disk_scan_pending(&self) {
        let disk = self.disk.as_ref().unwrap();
        if let Some((_, _, folder)) = &disk.mailbox.lock().unwrap().folder {
            assert_eq!(
                folder.state,
                ScanState::Scanning,
                "scan finished during benchmark"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    struct CurrentPathLayout;

    impl Render for CurrentPathLayout {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(354.))
                .h(px(120.))
                .flex()
                .flex_col()
                .child(current_path(
                    "/a/long/current/folder/path/that/stays/visible".into(),
                ))
                .children((0..128).map(|index| {
                    div()
                        .h(px(22.))
                        .flex_shrink_0()
                        .child(format!("file-{index}"))
                }))
        }
    }

    #[gpui::test]
    async fn current_folder_path_keeps_one_visible_line(cx: &mut TestAppContext) {
        let (_, visual) = cx.add_window_view(|_, _| CurrentPathLayout);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let path = visual.debug_bounds("disk-current-path").unwrap();
        assert!(path.size.height >= px(12.), "path bounds: {path:?}");
    }
}

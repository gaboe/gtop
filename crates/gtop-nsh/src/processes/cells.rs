//! The cells of one process row.

use super::*;

/// What of a row its styles and its lamp read: it changes far less often than the
/// row's texts, so a new value alone makes no style again.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct RowLook {
    tier: RowTier,
    culprit: bool,
    /// Whether the lamp blinks.
    hot: bool,
}

impl RowLook {
    pub(super) fn of(data: Option<&RowData>) -> Self {
        Self {
            tier: data.map_or(RowTier::Remaining, |d| d.tier),
            culprit: data.is_some_and(|d| d.culprit),
            hot: data.is_some_and(|d| d.cpu > BLINK_CPU),
        }
    }
}

/// One cell of a row: its column, and what it reads.
#[derive(Clone, Copy)]
pub(super) struct RowCell {
    pub(super) tokens: Signal<Tokens>,
    pub(super) layout: Memo<Layout>,
    pub(super) blink: Signal<bool>,
    pub(super) data: Memo<Option<Rc<RowData>>>,
    pub(super) look: Memo<RowLook>,
    pub(super) selected: Memo<bool>,
    pub(super) column: ProcessColumn,
}

impl RowCell {
    pub(super) fn priority(self) -> bool {
        self.look.get().tier == RowTier::Priority
    }

    pub(super) fn culprit(self) -> bool {
        self.look.get().culprit
    }

    /// The ink of a column: the led color on a selected or culprit row, dim below
    /// the first ten.
    pub(super) fn color(self, t: &Tokens, column: ProcessColumn) -> u32 {
        let priority = self.priority();
        if self.selected.get() || (priority && self.culprit()) {
            t.base.led
        } else if !priority {
            t.silk_dim
        } else if column == ProcessColumn::Ports {
            t.base.ok
        } else {
            t.ink_row
        }
    }

    pub(super) fn glows(self) -> bool {
        (self.selected.get() || (self.priority() && self.culprit()))
            && !(self.culprit() && self.column == ProcessColumn::Command)
    }

    pub(super) fn view(self) -> View {
        let column = self.column;
        let cell = view()
            .flex_none()
            .flex_row()
            .items_center()
            .h_full()
            .px(px(CELL_PADDING))
            .overflow_hidden()
            .style_with(move |s| s.w(px(self.layout.with(|l| l.width(column)))));
        match column {
            ProcessColumn::Lamp => cell.child(self.lamp()),
            ProcessColumn::Cpu => cell
                .justify_end()
                .gap(px(CPU_BAR_GAP))
                .child(self.meter())
                .child(self.text()),
            ProcessColumn::Age => cell.justify_end().child(self.text()),
            ProcessColumn::Command => cell.child(self.command()),
            _ => cell.child(self.text()),
        }
    }

    pub(super) fn lamp(self) -> View {
        view()
            .test_id("process-lamp")
            .w(px(7.0))
            .h(px(12.0))
            .flex_none()
            .bg(move || {
                let t = self.tokens.get();
                let look = self.look.get();
                rgb(if look.hot {
                    if self.blink.get() {
                        t.base.hot
                    } else {
                        t.hot_off
                    }
                } else if look.culprit {
                    t.base.led
                } else {
                    t.seg_off
                })
            })
    }

    /// The CPU bar: its drawing follows what it shows of the row's value, and
    /// the row's tier.
    pub(super) fn meter(self) -> CanvasView {
        let (tokens, data, look) = (self.tokens, self.data, self.look);
        let size = move || meter(look.get().tier);
        let shown = computed(move || data.with(|d| d.as_ref().map_or(0.0, |d| d.cpu)));
        canvas(move || {
            let (n, width, height) = size();
            let cpu = shown.get();
            vfd::cpu_segments_painter(cpu, n, width, height, &tokens.get())
        })
        .flex_none()
        .style_with(move |s| {
            let (_, width, height) = size();
            s.w(px(width)).h(px(height))
        })
    }

    /// The width of the text in its cell: the column less the cell's padding, and
    /// less the CPU bar and its gap beside it.
    pub(super) fn text_width(self) -> f32 {
        let column = self.column;
        let bar = if column == ProcessColumn::Cpu {
            meter(self.look.get().tier).1 + CPU_BAR_GAP
        } else {
            0.0
        };
        (self.layout.with(|l| l.width(column)) - 2.0 * CELL_PADDING - bar).max(0.0)
    }

    /// The cell's text. Its box is fixed (the column's width, the row's height),
    /// so a new value never changes the layout: NSH does not measure it to tell.
    /// The text is right-aligned in the columns that end at the right.
    pub(super) fn text(self) -> Text {
        let column = self.column;
        let content = text(move || {
            self.data.with(|d| {
                d.as_ref()
                    .map(|d| d.text(column).to_owned())
                    .unwrap_or_default()
            })
        })
        .font_family(JETBRAINS_MONO)
        .whitespace_nowrap()
        .truncate();
        let content = if matches!(column, ProcessColumn::Cpu | ProcessColumn::Age) {
            content.text_right()
        } else {
            content
        };
        self.style(content, true, move |t| self.color(t, column))
    }

    /// The COMMAND cell: what the process runs in the name column's ink, then where
    /// its program lives in the dim ink. The pointer goes through it to the row,
    /// because NSH shows a tooltip over a cut text that hears the pointer.
    pub(super) fn command(self) -> View {
        // The lead keeps its width until the cell is narrower than it: then the
        // folder gives way first, and the lead is cut with an ellipsis itself.
        let lead = text(move || {
            self.data.with(|d| {
                d.as_ref()
                    .and_then(|d| d.command.as_ref())
                    .map(|command| command.lead())
                    .unwrap_or_default()
            })
        })
        .font_family(JETBRAINS_MONO)
        .whitespace_nowrap()
        .truncate()
        .flex_shrink_1()
        .min_w(px(0.0));
        let lead = self.style(lead, false, move |t| self.color(t, ProcessColumn::Name));
        let tail = text(move || {
            self.data.with(|d| {
                d.as_ref()
                    .and_then(|d| d.command.as_ref())
                    .map(|command| command.tail())
                    .unwrap_or_default()
            })
        })
        .font_family(JETBRAINS_MONO)
        .whitespace_nowrap()
        .truncate()
        .flex_1()
        .min_w(px(0.0));
        let tail = self.style(tail, false, |t| t.silk_dim);
        view()
            .flex_1()
            .min_w(px(0.0))
            .flex_row()
            .items_center()
            .h_full()
            .pointer_events(PointerEvents::None)
            .child(lead)
            .child(tail)
    }

    /// The text style: the font size and the row's height, the ink, and a glow on a
    /// selected or culprit row. A `sized` text takes the column's text width.
    fn style(self, content: Text, sized: bool, ink: impl Fn(&Tokens) -> u32 + 'static) -> Text {
        let column = self.column;
        content.style_with(move |s| {
            let t = self.tokens.get();
            let priority = self.priority();
            // A line as high as the row's content, so the text stays centred.
            let height = if priority {
                PRIORITY_HEIGHT
            } else {
                ROW_HEIGHT
            } - ROW_BORDER;
            let s = if sized { s.w(px(self.text_width())) } else { s };
            let s = s
                .h(px(height))
                .line_height(px(height))
                .text_size(px(if priority { 14.0 } else { 12.0 }))
                .text_color(rgb(ink(&t)));
            let s = if priority && column == ProcessColumn::Name {
                s.font_weight(FontWeight::SEMIBOLD)
            } else {
                s
            };
            match glow::text_glow(Face::Mono, false, &t).filter(|_| self.glows()) {
                Some(glow) => s.text_shadow([glow.text_shadow()]),
                None => s.text_shadow([]),
            }
        })
    }
}

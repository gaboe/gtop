//! The Rust views that `History.tsx` places: what draws rows, columns or lit
//! figures. They read the app's state themselves, so no sample crosses to TSX.

use super::*;
use crate::tsx;

/// The process search, in the nav row.
#[component]
pub fn SearchBar() -> impl IntoElement {
    crate::processes::search_bar(&tsx::keys().table)
}

/// The process table LIVE shows.
#[component]
pub fn ProcessList() -> impl IntoElement {
    tsx::keys().table.list()
}

/// The history table of a span, made again for a new palette.
#[component]
pub fn HistoryTable() -> impl IntoElement {
    let keys = tsx::keys();
    let (model, state) = (keys.model, keys.history);
    dynamic(move || super::history_table(&model, state, &model.tokens.get()).into_element())
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct HistoryTapeProps {
    /// The hour under LIVE, not the span. Each place keeps its own.
    pub live: bool,
}

/// The tape of the LAST HOUR strip or of the span.
#[component]
pub fn HistoryTape(props: HistoryTapeProps) -> impl IntoElement {
    let keys = tsx::keys();
    let (model, state) = (keys.model, keys.history);
    let (source, height, test_id) = if props.live {
        (state.live, LIVE_TAPE_HEIGHT, "live-tape")
    } else {
        (state.loaded, SPAN_TAPE_HEIGHT, "history-tape")
    };
    dynamic(move || {
        tape(&model, state, source, height, test_id, &model.tokens.get()).into_element()
    })
}

/// The rows of the moment's ranking.
#[component]
pub fn MomentRanking() -> impl IntoElement {
    let keys = tsx::keys();
    let (model, state) = (keys.model, keys.history);
    dynamic(move || ranking_list(&model, state).into_element())
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct LitProps {
    /// The figure.
    pub text: Prop<String>,
    /// Its size in points.
    pub size: Prop<f64>,
    /// The unit glyph after the figure.
    pub unit: Prop<Option<String>>,
}

/// A figure of the display, with its ghost digits and its glow.
#[component]
pub fn Lit(props: LitProps) -> impl IntoElement {
    let tokens = tsx::keys().model.tokens;
    let (text, size, unit) = (props.text, props.size, props.unit);
    dynamic(move || {
        let t = tokens.get();
        let (content, size) = (text.get(), size.get() as f32);
        match unit.get().and_then(|unit| unit.chars().next()) {
            Some(unit) => vfd::lit_unit(content, unit, size, false, &t),
            None => vfd::lit(content, size, false, &t),
        }
    })
}

/// The dot mesh behind a readout well; a light palette has none.
#[component]
pub fn WellDots() -> impl IntoElement {
    let tokens = tsx::keys().model.tokens;
    dynamic(move || {
        let t = tokens.get();
        (!t.light)
            .then(|| vfd::well_dots(&t))
            .into_iter()
            .collect::<Vec<_>>()
    })
}

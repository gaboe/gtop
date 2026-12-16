use serde::{Deserialize, Deserializer, Serialize};

pub const DETAIL_WIDTH_MIN: f32 = 280.;
pub const DETAIL_WIDTH_MAX: f32 = 560.;
pub const DETAIL_WIDTH_DEFAULT: f32 = 380.;
const DETAIL_WINDOW_RESERVED_WIDTH: f32 = 820.;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct DetailWidth(f32);

impl DetailWidth {
    pub fn new(width: f32) -> Self {
        Self(if width.is_finite() {
            width.clamp(DETAIL_WIDTH_MIN, DETAIL_WIDTH_MAX)
        } else {
            DETAIL_WIDTH_DEFAULT
        })
    }

    pub fn pixels(self) -> f32 {
        self.0
    }

    pub fn for_window(self, window_width: f32) -> Self {
        let maximum =
            (window_width - DETAIL_WINDOW_RESERVED_WIDTH).clamp(DETAIL_WIDTH_MIN, DETAIL_WIDTH_MAX);
        Self(self.0.min(maximum))
    }
}

impl Default for DetailWidth {
    fn default() -> Self {
        Self(DETAIL_WIDTH_DEFAULT)
    }
}

impl<'de> Deserialize<'de> for DetailWidth {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        f32::deserialize(deserializer).map(Self::new)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DetailResize {
    start_x: f32,
    start_width: DetailWidth,
}

impl DetailResize {
    pub fn new(start_x: f32, start_width: DetailWidth) -> Self {
        Self {
            start_x,
            start_width,
        }
    }

    pub fn width_at(self, x: f32) -> DetailWidth {
        DetailWidth::new(self.start_width.pixels() + self.start_x - x)
    }
}

#[derive(Default)]
pub struct PanelResize {
    drag: Option<DetailResize>,
}

impl PanelResize {
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn begin(&mut self, reset: bool, start_x: f32, width: DetailWidth) -> Option<DetailWidth> {
        if reset {
            self.drag = None;
            Some(DetailWidth::default())
        } else {
            self.drag = Some(DetailResize::new(start_x, width));
            None
        }
    }

    pub fn width_at(&self, x: f32) -> Option<DetailWidth> {
        self.drag.map(|drag| drag.width_at(x))
    }

    pub fn finish(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

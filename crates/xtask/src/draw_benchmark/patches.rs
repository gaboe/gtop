//! Text that the draw benchmark adds to a copy of the pinned GPUI source.
//! Each anchor must match exactly once in its file, or the benchmark stops.

pub const ELEMENT_APPEND: &str = r##"
    thread_local! {
        pub(crate) static DRAW_BENCH_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        pub(crate) static DRAW_BENCH_ELEMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        pub(crate) static DRAW_BENCH_TIMING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        pub(crate) static DRAW_BENCH_TIMES: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn draw_benchmark_cpu_ns() -> u64 {
        unsafe extern "C" { fn clock_gettime_nsec_np(clock_id: u32) -> u64; }
        unsafe { clock_gettime_nsec_np(16) }
    }
    pub(crate) struct DrawBenchmarkTimer(Option<u64>);
    impl DrawBenchmarkTimer {
        pub(crate) fn new() -> Self {
            Self(DRAW_BENCH_TIMING.with(|enabled| enabled.get()).then(draw_benchmark_cpu_ns))
        }
    }
    impl Drop for DrawBenchmarkTimer {
        fn drop(&mut self) {
            if let Some(start) = self.0 {
                let elapsed = draw_benchmark_cpu_ns() - start;
                DRAW_BENCH_TIMES.with(|times| times.borrow_mut().push(elapsed));
            }
        }
    }
    
"##;

pub const ELEMENT_ANCHOR: &str =
    "        let element = with_element_arena(|arena| arena.alloc(|| Drawable::new(element)))";

pub const ELEMENT_REPLACEMENT: &str = "        if DRAW_BENCH_ENABLED.with(|enabled| enabled.get()) { DRAW_BENCH_ELEMENTS.with(|count| count.set(count.get() + 1)); }\n        let element = with_element_arena(|arena| arena.alloc(|| Drawable::new(element)))";

pub const WINDOW_ANCHOR: &str = "    pub fn draw(&mut self, cx: &mut App) -> ArenaClearNeeded {";

pub const WINDOW_REPLACEMENT: &str = "    pub fn draw(&mut self, cx: &mut App) -> ArenaClearNeeded {\n        let _draw_benchmark_timer = crate::element::DrawBenchmarkTimer::new();\n        crate::element::DRAW_BENCH_ELEMENTS.with(|count| count.set(0));";

pub const WINDOW_APPEND: &str = r##"
    impl Window {
        #[allow(missing_docs)]
        pub fn draw_benchmark_equality_probes(&mut self) {
            use crate::AtlasBackend;
            let original_background = self.rendered_frame.scene.paths[0].draw_benchmark_paint_mut().color;
            self.rendered_frame.scene.paths[0].draw_benchmark_paint_mut().color = crate::linear_gradient(90.,
                crate::linear_color_stop(crate::rgb(0xff0000), 0.),
                crate::linear_color_stop(crate::rgb(0x0000ff), 1.));
            let before = self.draw_benchmark_scene().5;
            let old_space = self.rendered_frame.scene.paths[0].draw_benchmark_paint_mut().color.color_space;
            self.rendered_frame.scene.paths[0].draw_benchmark_paint_mut().color.color_space = match old_space {
                crate::ColorSpace::Srgb => crate::ColorSpace::Oklab,
                crate::ColorSpace::Oklab => crate::ColorSpace::Srgb,
            };
            assert_ne!(before, self.draw_benchmark_scene().5, "color-space mutation escaped digest");
            self.rendered_frame.scene.paths[0].draw_benchmark_paint_mut().color.color_space = old_space;
            let tile = self.rendered_frame.scene.monochrome_sprites[0].tile;
            let key = (tile.texture_id.index, tile.tile_id.0);
            let saved = crate::platform::DRAW_BENCH_TILES.with(|tiles| tiles.borrow().clone());
            let mut backend = crate::HeadlessAtlasBackend::default();
            let a = backend.insert(tile.texture_id.kind, false, crate::size(crate::DevicePixels(2), crate::DevicePixels(2)), &[0; 16]).unwrap();
            let first = crate::platform::DRAW_BENCH_TILES.with(|tiles| tiles.borrow()[&(a.texture_id.index, a.tile_id.0)]);
            let mut backend = crate::HeadlessAtlasBackend::default();
            let b = backend.insert(tile.texture_id.kind, false, crate::size(crate::DevicePixels(2), crate::DevicePixels(2)), &[255; 16]).unwrap();
            let second = crate::platform::DRAW_BENCH_TILES.with(|tiles| tiles.borrow()[&(b.texture_id.index, b.tile_id.0)]);
            assert_eq!(a, b);
            assert_ne!(first, second);
            crate::platform::DRAW_BENCH_TILES.with(|tiles| *tiles.borrow_mut() = saved.clone());
            crate::platform::DRAW_BENCH_TILES.with(|tiles| tiles.borrow_mut().insert(key, first));
            let first_scene = self.draw_benchmark_scene().5;
            crate::platform::DRAW_BENCH_TILES.with(|tiles| tiles.borrow_mut().insert(key, second));
            assert_ne!(first_scene, self.draw_benchmark_scene().5, "atlas mutation escaped digest");
            crate::platform::DRAW_BENCH_TILES.with(|tiles| *tiles.borrow_mut() = saved);
            assert_eq!(before, self.draw_benchmark_scene().5);
            self.rendered_frame.scene.paths[0].draw_benchmark_paint_mut().color = original_background;
        }
        #[allow(missing_docs)]
        pub fn draw_benchmark_scene(&self) -> (usize, usize, usize, usize, usize, u64) {
            use std::hash::{Hash, Hasher};
            let scene = &self.rendered_frame.scene;
            assert!(scene.surfaces.is_empty(), "surface equality is unsupported");
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            format!("{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}", scene.paths, scene.quads,
                scene.shadows, scene.underlines, scene.monochrome_sprites, scene.subpixel_sprites,
                scene.polychrome_sprites, scene.surfaces).hash(&mut hash);
            for background in scene.paths.iter().map(|p| &p.draw_benchmark_paint().color).chain(scene.quads.iter().map(|q| &q.background)) {
                format!("{:?}", (background.tag, background.color_space, background.solid,
                    background.gradient_angle_or_pattern_height, background.colors)).hash(&mut hash);
            }
            for tile in scene.monochrome_sprites.iter().map(|s| &s.tile)
                .chain(scene.subpixel_sprites.iter().map(|s| &s.tile))
                .chain(scene.polychrome_sprites.iter().map(|s| &s.tile)) {
                crate::platform::DRAW_BENCH_TILES.with(|tiles| {
                    tiles.borrow().get(&(tile.texture_id.index, tile.tile_id.0))
                        .expect("missing atlas raster digest").hash(&mut hash);
                });
            }
            let glyphs = scene.monochrome_sprites.len() + scene.subpixel_sprites.len();
            (scene.paths.len(), scene.paths.iter().map(|path| path.draw_benchmark_vertex_count()).sum(),
                scene.paths.len() + scene.quads.len() + scene.shadows.len() + scene.underlines.len()
                + glyphs + scene.polychrome_sprites.len() + scene.surfaces.len(),
                crate::element::DRAW_BENCH_ELEMENTS.with(|count| count.get()), glyphs, hash.finish())
        }
    }
    
"##;

pub const TEST_CONTEXT_APPEND: &str = r##"
impl TestAppContext {
    #[allow(missing_docs)]
    pub fn draw_benchmark_scale(&self, window: AnyWindowHandle, scale: f32) {
        self.test_window(window).simulate_scale_factor_change(scale);
    }
}
"##;

pub const APP_APPEND: &str = r##"
impl App {
    #[allow(missing_docs)]
    pub fn draw_benchmark_assets(&mut self, assets: impl AssetSource) {
        let source = std::sync::Arc::new(assets);
        self.asset_source = source.clone();
        self.svg_renderer = SvgRenderer::new(source);
    }
}
"##;

pub const PLATFORM_ANCHOR_TILE: &str = r##"        self.texture_bytes.insert(texture_id, bytes);
        Ok(AtlasTile {"##;

pub const PLATFORM_REPLACEMENT_TILE: &str = r##"        {
            use std::hash::{Hash, Hasher};
            let mut digest = std::collections::hash_map::DefaultHasher::new();
            _bytes.hash(&mut digest);
            DRAW_BENCH_TILES.with(|tiles| tiles.borrow_mut().insert((texture_id.index, tile_id), digest.finish()));
        }
        self.texture_bytes.insert(texture_id, bytes);
        Ok(AtlasTile {"##;

pub const PLATFORM_APPEND: &str = r##"
thread_local! {
    pub(crate) static DRAW_BENCH_TILES: std::cell::RefCell<std::collections::HashMap<(u32, u32), u64>> = std::cell::RefCell::new(std::collections::HashMap::new());
}
"##;

pub const LIB_APPEND: &str = r##"
#[allow(missing_docs)]
pub fn draw_benchmark_observe(enabled: bool) {
    element::DRAW_BENCH_ENABLED.with(|flag| flag.set(enabled));
}
#[allow(missing_docs)]
pub fn draw_benchmark_record_draws(enabled: bool) {
    element::DRAW_BENCH_TIMING.with(|flag| flag.set(enabled));
    element::DRAW_BENCH_TIMES.with(|times| times.borrow_mut().clear());
}
#[allow(missing_docs)]
pub fn draw_benchmark_take_draws() -> Vec<u64> {
    element::DRAW_BENCH_TIMES.with(|times| std::mem::take(&mut *times.borrow_mut()))
}
"##;

/// Accessors that the draw benchmark's probes and digest need in this GPUI.
pub const SCENE_APPEND: &str = r##"
impl PaintedPath {
    #[allow(missing_docs)]
    pub(crate) fn draw_benchmark_paint(&self) -> &PathPaint {
        &self.paint
    }
    #[allow(missing_docs)]
    pub(crate) fn draw_benchmark_paint_mut(&mut self) -> &mut PathPaint {
        &mut self.paint
    }
    /// Curves stand in for the vertex count of older GPUI, which this version does not keep.
    #[allow(missing_docs)]
    pub(crate) fn draw_benchmark_vertex_count(&self) -> usize {
        self.tiles.draw_benchmark_curve_count()
    }
}
"##;

pub const PATH_WINDING_APPEND: &str = r##"
impl PathTiles {
    #[allow(missing_docs)]
    pub(crate) fn draw_benchmark_curve_count(&self) -> usize {
        self.curves.len()
    }
}
"##;

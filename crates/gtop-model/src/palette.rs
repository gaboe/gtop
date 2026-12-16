#![cfg_attr(
    dylint_lib = "gmac_lints",
    allow(large_file, reason = "split pending; tracked by the 800-line cap")
)]
pub const MANTLE: u32 = 0x141618;

use gtop_core::ProcessInfo;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Base {
    pub ground: u32,
    pub plate: u32,
    pub silk: u32,
    pub led: u32,
    pub hot: u32,
    pub ok: u32,
}

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub enum ColorField {
    Ground,
    Plate,
    Silk,
    Led,
    Hot,
    Ok,
}
impl ColorField {
    pub const ALL: [Self; 6] = [
        Self::Ground,
        Self::Plate,
        Self::Silk,
        Self::Led,
        Self::Hot,
        Self::Ok,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Ground => "Ground",
            Self::Plate => "Panel",
            Self::Silk => "Labels",
            Self::Led => "Accent",
            Self::Hot => "Hot",
            Self::Ok => "OK and ports",
        }
    }
    pub fn get(self, base: Base) -> u32 {
        match self {
            Self::Ground => base.ground,
            Self::Plate => base.plate,
            Self::Silk => base.silk,
            Self::Led => base.led,
            Self::Hot => base.hot,
            Self::Ok => base.ok,
        }
    }
    pub fn set(self, base: &mut Base, value: u32) {
        match self {
            Self::Ground => base.ground = value,
            Self::Plate => base.plate = value,
            Self::Silk => base.silk = value,
            Self::Led => base.led = value,
            Self::Hot => base.hot = value,
            Self::Ok => base.ok = value,
        }
    }
}

pub fn contrast(a: u32, b: u32) -> f64 {
    fn luminance(color: u32) -> f64 {
        0.2126 * linear((color >> 16) as f64 / 255.)
            + 0.7152 * linear(((color >> 8) & 255) as f64 / 255.)
            + 0.0722 * linear((color & 255) as f64 / 255.)
    }
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Base {
    pub fn text_contrast(self, field: ColorField) -> f64 {
        let t = self.tokens();
        let colors = [
            self.silk, t.silk_dim, t.ink_row, t.cmd, self.led, self.hot, self.ok,
        ];
        let selected = field.get(self);
        let foregrounds: &[u32] = match field {
            ColorField::Led | ColorField::Hot | ColorField::Ok => std::slice::from_ref(&selected),
            _ => &colors,
        };
        let mut minimum = f64::INFINITY;
        for &foreground in foregrounds {
            for background in [
                self.ground,
                self.plate,
                t.confirmation_surface,
                t.plate2,
                t.well,
                t.table,
                t.table_head,
                t.selection,
                t.readout,
            ] {
                minimum = minimum.min(contrast(foreground, background));
            }
        }
        if matches!(field, ColorField::Led | ColorField::Hot) {
            minimum = minimum.min(contrast(t.on_led, field.get(self)));
        }
        minimum
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Palette {
    pub name: String,
    pub base: Base,
}
pub fn presets() -> Vec<Palette> {
    vec![
        Palette {
            name: "Amber".into(),
            base: Base {
                ground: 0x0b0c0d,
                plate: 0x141618,
                silk: 0xe8e6df,
                led: 0xffb000,
                hot: 0xff3b1f,
                ok: 0x38ff8b,
            },
        },
        Palette {
            name: "Ice".into(),
            base: Base {
                ground: 0x07090c,
                plate: 0x0f141a,
                silk: 0xdfe8f0,
                led: 0x43d6ff,
                hot: 0xff3b6b,
                ok: 0xb4ff39,
            },
        },
        Palette {
            name: "Phosphor".into(),
            base: Base {
                ground: 0x050805,
                plate: 0x0c120d,
                silk: 0xd6f5d9,
                led: 0x39ff6a,
                hot: 0xff4a2e,
                ok: 0xd8ff5a,
            },
        },
        Palette {
            name: "Neon".into(),
            base: Base {
                ground: 0x0a0710,
                plate: 0x130e1c,
                silk: 0xf1e6ff,
                led: 0xff2bd6,
                hot: 0xffe600,
                ok: 0x00f0ff,
            },
        },
        Palette {
            name: "Aluminium".into(),
            base: Base {
                ground: 0xe8e9e5,
                plate: 0xf5f5f0,
                silk: 0x252a2b,
                led: 0x2b2f33,
                hot: 0xad3a0a,
                ok: 0x236344,
            },
        },
    ]
}
#[derive(Clone, Copy)]
pub struct Tokens {
    pub base: Base,
    pub plate2: u32,
    pub rule: u32,
    pub rule_hi: u32,
    pub silk_dim: u32,
    pub ink_row: u32,
    pub seg_off: u32,
    pub hot_off: u32,
    pub led_off: u32,
    pub well: u32,
    pub row_rule: u32,
    pub cmd: u32,
    pub on_led: u32,
    pub light: bool,
    pub table: u32,
    pub table_head: u32,
    pub selection: u32,
    pub readout: u32,
    pub well_rule: u32,
    pub confirmation_surface: u32,
}
fn linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
fn gamma(v: f64) -> f64 {
    let v = v.clamp(0., 1.);
    if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1. / 2.4) - 0.055
    }
}
fn lab(c: u32) -> [f64; 3] {
    let r = linear((c >> 16) as f64 / 255.);
    let g = linear(((c >> 8) & 255) as f64 / 255.);
    let b = linear((c & 255) as f64 / 255.);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ]
}
fn from_lab([l, a, b]: [f64; 3]) -> u32 {
    let ll = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (l - 0.0894841775 * a - 1.291485548 * b).powi(3);
    let rgb = [
        4.0767416621 * ll - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * ll + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * ll - 0.7034186147 * m + 1.707614701 * s,
    ];
    rgb.into_iter()
        .fold(0, |n, v| (n << 8) | (gamma(v) * 255.).round() as u32)
}
pub fn mix(a: u32, b: u32, p: f64) -> u32 {
    let a = lab(a);
    let b = lab(b);
    from_lab(std::array::from_fn(|i| a[i] * p + b[i] * (1. - p)))
}

#[derive(Clone, Copy, Debug)]
pub struct KindStyle {
    pub fill: u32,
    pub text: u32,
    pub strip: u32,
    pub hatch: u32,
}

pub fn readable_text(fill: u32, preferred: u32) -> u32 {
    if contrast(fill, preferred) >= 4.5 {
        preferred
    } else if contrast(fill, 0) > contrast(fill, 0xffffff) {
        0
    } else {
        0xffffff
    }
}

pub fn kind_style(t: &Tokens, category: gtop_disk::classify::Category, depth: usize) -> KindStyle {
    use gtop_disk::classify::Category;
    let hue: f64 = match category {
        Category::Code => 255.,
        Category::AgentScratch => 55.,
        Category::Toolchain => 145.,
        Category::Synced => 205.,
        Category::Git => 10.,
        Category::Media => 305.,
        Category::Documents | Category::Other => 0.,
        Category::Cache => 90.,
    };
    let accent = lab(t.base.led);
    let chroma = if matches!(category, Category::Documents | Category::Other) {
        0.
    } else {
        accent[1].hypot(accent[2]).clamp(0.12, 0.2)
    };
    let pigment = from_lab([
        accent[0].clamp(0.5, 0.8),
        chroma * hue.to_radians().cos(),
        chroma * hue.to_radians().sin(),
    ]);
    let surface = mix(t.well, t.base.plate, 0.85);
    let fill = mix(pigment, surface, 0.18 + depth.min(6) as f64 * 0.012);
    KindStyle {
        fill,
        text: readable_text(fill, t.base.silk),
        strip: mix(pigment, t.well, 0.5),
        hatch: mix(readable_text(fill, t.base.silk), fill, 0.10),
    }
}

#[cfg(test)]
mod kind_tests {
    use super::*;
    #[test]
    fn kinds_contrast_matches_independent_srgb_reference_ratios() {
        for (a, b, expected) in [
            (0x000000, 0xffffff, 21.0),
            (0x789abc, 0x789abc, 1.0),
            (0x777777, 0xffffff, 4.478089453577214),
            (0x336699, 0xcccccc, 3.7347781032329115),
        ] {
            assert!((contrast(a, b) - expected).abs() < 0.000001);
            assert!((contrast(b, a) - expected).abs() < 0.000001);
        }
    }

    #[test]
    fn kinds_have_readable_text_and_keep_action_colours_separate_on_all_presets() {
        for palette in presets() {
            let t = palette.base.tokens();
            let mut ratios = vec![];
            for category in gtop_disk::classify::Category::ALL {
                let mut minimum = f64::INFINITY;
                for depth in 0..=10 {
                    let style = kind_style(&t, category, depth);
                    let ratio = contrast(style.fill, style.text);
                    assert!(
                        ratio >= 4.5,
                        "{} {} depth {depth}: {ratio}",
                        palette.name,
                        category.label()
                    );
                    assert!(contrast(style.hatch, style.text) >= 4.5);
                    assert_ne!(style.fill, t.selection);
                    assert_ne!(style.fill, t.base.led);
                    assert_ne!(style.fill, t.base.hot);
                    assert!(contrast(style.fill, t.base.led) >= 3.);
                    assert!(contrast(style.fill, t.base.hot) >= 3.);
                    minimum = minimum.min(ratio);
                }
                ratios.push(format!("{} {minimum:.2}", category.label()));
            }
            assert_ne!(t.base.led, t.base.hot);
            assert_ne!(t.selection, mix(t.base.hot, t.well, 0.18));
            println!("KIND_CONTRAST {} | {}", palette.name, ratios.join(" | "));
        }
    }

    #[test]
    fn kinds_follow_user_palette_edits_without_classifying_again() {
        let original = presets()[0].base;
        for field in ColorField::ALL {
            let mut changed = original;
            field.set(&mut changed, 0x4a65a3);
            let before = kind_style(&original.tokens(), gtop_disk::classify::Category::Code, 0);
            let after = kind_style(&changed.tokens(), gtop_disk::classify::Category::Code, 0);
            if matches!(
                field,
                ColorField::Ground | ColorField::Led | ColorField::Plate
            ) {
                assert_ne!(before.fill, after.fill, "{}", field.name());
            }
            assert!(contrast(after.fill, after.text) >= 4.5);
        }
    }
}
impl Base {
    pub fn tokens(self) -> Tokens {
        let b = self;
        let light = (0.2126 * (b.ground >> 16) as f64
            + 0.7152 * ((b.ground >> 8) & 255) as f64
            + 0.0722 * (b.ground & 255) as f64)
            / 255.
            > 0.4;
        Tokens {
            base: b,
            light,
            plate2: mix(b.plate, b.silk, if light { 0.94 } else { 0.93 }),
            rule: mix(b.plate, b.silk, if light { 0.82 } else { 0.86 }),
            rule_hi: mix(b.plate, b.silk, if light { 0.46 } else { 0.74 }),
            silk_dim: mix(b.silk, b.plate, if light { 0.76 } else { 0.58 }),
            ink_row: mix(b.silk, b.plate, 0.78),
            seg_off: mix(b.plate, b.silk, if light { 0.91 } else { 0.9 }),
            hot_off: mix(b.hot, b.plate, 0.2),
            led_off: mix(b.led, b.plate, 0.16),
            well: mix(
                b.ground,
                if light { 0xffffff } else { 0 },
                if light { 0.8 } else { 0.6 },
            ),
            row_rule: mix(b.ground, b.silk, if light { 0.88 } else { 0.94 }),
            cmd: mix(b.silk, b.ground, if light { 0.76 } else { 0.48 }),
            on_led: if light { 0xffffff } else { 0 },
            table: if light {
                mix(b.ground, 0xffffff, 0.35)
            } else {
                mix(b.ground, 0, 0.8)
            },
            table_head: if light {
                b.ground
            } else {
                mix(b.plate, 0, 0.6)
            },
            selection: if light {
                mix(b.plate, b.led, 0.92)
            } else {
                mix(mix(b.plate, b.silk, 0.93), b.led, 0.7)
            },
            readout: if light {
                mix(b.ground, 0xffffff, 0.35)
            } else {
                mix(b.ground, 0, 0.8)
            },
            well_rule: if light { mix(b.plate, b.silk, 0.82) } else { 0 },
            confirmation_surface: if light { b.plate } else { MANTLE },
        }
    }
}
pub fn random_base(r: [f64; 5]) -> Base {
    let h = r[0] * 360.;
    let light = r[1] < 0.2;
    let tint = 0.008 + r[2] * 0.03;
    let hot = (h + 130. + r[3] * 100.) % 360.;
    let ok = (h + 60. + r[4] * 60.) % 360.;
    let c = |l, c, h: f64| from_lab([l, c * h.to_radians().cos(), c * h.to_radians().sin()]);
    if light {
        Base {
            ground: c(0.7, tint, h),
            plate: c(0.85, tint, h),
            silk: c(0.17, tint, h),
            led: c(0.64, 0.19, h),
            hot: c(0.5, 0.2, hot),
            ok: c(0.52, 0.14, ok),
        }
    } else {
        Base {
            ground: c(0.12, tint, h),
            plate: c(0.17, tint + 0.004, h),
            silk: c(0.93, 0.02, h),
            led: c(0.8, 0.17, h),
            hot: c(0.67, 0.22, hot),
            ok: c(0.86, 0.17, ok),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CpuScale {
    #[default]
    Mac,
    Core,
}

/// Which memory figure the process table, the details and the rack show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryMetric {
    /// The physical footprint, the figure Activity Monitor shows.
    #[default]
    Footprint,
    /// The resident set size.
    Resident,
}

impl MemoryMetric {
    /// The bytes this metric shows for `process`: its footprint when this is
    /// `Footprint` and the kernel gave one, else its resident size.
    pub fn shown(self, process: &ProcessInfo) -> u64 {
        match (self, process.memory_footprint) {
            (Self::Footprint, Some(footprint)) => footprint,
            _ => process.memory_usage,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    pub active: usize,
    pub saved: Vec<Palette>,
    #[serde(default, deserialize_with = "read_cpu_scale")]
    pub cpu_scale: CpuScale,
    #[serde(default, deserialize_with = "read_memory_metric")]
    pub memory: MemoryMetric,
    #[serde(default, deserialize_with = "read_detail_width")]
    pub detail_width: crate::details_width::DetailWidth,
    #[serde(default)]
    pub disk_inspector_width: crate::inspector_model::InspectorWidth,
    #[serde(default, deserialize_with = "read_widths")]
    pub process_widths: crate::column_widths::Widths,
    #[serde(default, deserialize_with = "read_widths")]
    pub history_widths: crate::column_widths::Widths,
}
fn read_cpu_scale<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<CpuScale, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn read_memory_metric<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<MemoryMetric, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn read_detail_width<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<crate::details_width::DetailWidth, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn read_widths<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<crate::column_widths::Widths, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

pub async fn next_settings(
    receiver: &mut futures::channel::mpsc::UnboundedReceiver<Settings>,
) -> Option<Settings> {
    use futures::StreamExt;
    let mut latest = receiver.next().await?;
    while let Ok(settings) = receiver.try_recv() {
        latest = settings;
    }
    Some(latest)
}

pub async fn finish_writer<W>(
    sender: futures::channel::mpsc::UnboundedSender<Settings>,
    latest: Settings,
    writer: W,
) where
    W: std::future::Future<Output = ()>,
{
    let _ = sender.unbounded_send(latest);
    drop(sender);
    writer.await;
}

impl Settings {
    pub fn edit_base(&mut self, base: Base) -> bool {
        if self.base() == base {
            return false;
        }
        let presets = presets();
        if let Some(saved) = self
            .active
            .checked_sub(presets.len())
            .and_then(|i| self.saved.get_mut(i))
        {
            saved.base = base;
        } else {
            let original = presets.get(self.active).unwrap_or(&presets[0]);
            self.saved.push(Palette {
                name: format!("{} custom", original.name),
                base,
            });
            self.active = presets.len() + self.saved.len() - 1;
        }
        true
    }
    pub fn load() -> Self {
        Self::load_from(&super::history::support_path("palette.json"))
    }
    pub fn load_from(path: &std::path::Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default()
    }
    pub fn palettes(&self) -> Vec<Palette> {
        let mut p = presets();
        p.extend(self.saved.clone());
        p
    }
    pub fn base(&self) -> Base {
        self.palettes()
            .get(self.active)
            .unwrap_or(&presets()[0])
            .base
    }
    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&super::history::support_path("palette.json"))
    }
    pub fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap())?;
        static NEXT_WRITE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let sequence = NEXT_WRITE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), sequence));
        let result = (|| {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            use std::io::Write;
            file.write_all(&serde_json::to_vec(self)?)?;
            file.sync_all()?;
            std::fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aluminium_contrast_covers_text_controls_and_meters() {
        let t = presets()[4].base.tokens();
        let backgrounds = [
            ("ground", t.base.ground),
            ("plate", t.base.plate),
            ("kill confirmation", t.confirmation_surface),
            ("secondary", t.plate2),
            ("well", t.well),
            ("table", t.table),
            ("header", t.table_head),
            ("selection", t.selection),
            ("readout", t.readout),
        ];
        for (name, color) in [
            ("silk", t.base.silk),
            ("dim", t.silk_dim),
            ("row", t.ink_row),
            ("command", t.cmd),
            ("accent", t.base.led),
            ("critical", t.base.hot),
            ("positive", t.base.ok),
        ] {
            for (surface, background) in backgrounds {
                let ratio = contrast(color, background);
                println!("text {name}/{surface}: {ratio:.2}:1");
                assert!(ratio >= 4.5, "{name}/{surface}: {ratio:.2}:1 < 4.5");
            }
        }
        for (name, foreground, background) in [
            ("primary button", t.on_led, t.base.led),
            ("danger button", t.on_led, t.base.hot),
        ] {
            println!("button {name}: {:.2}:1", contrast(foreground, background));
            assert!(contrast(foreground, background) >= 4.5, "{name}");
        }
        for (name, surface) in backgrounds {
            println!("control {name}: {:.2}:1", contrast(t.rule_hi, surface));
            assert!(
                contrast(t.rule_hi, surface) >= 3.,
                "control outline/{name}: {}",
                contrast(t.rule_hi, surface)
            );
        }
        for ink in [t.base.led, t.base.hot, t.base.ok] {
            for background in [
                t.readout,
                t.seg_off,
                mix(t.base.led, t.base.ground, 0.12),
                t.hot_off,
            ] {
                println!(
                    "meter {ink:06x}/{background:06x}: {:.2}:1",
                    contrast(ink, background)
                );
                assert!(
                    contrast(ink, background) >= 3.,
                    "meter {ink:06x}/{background:06x}: {}",
                    contrast(ink, background)
                );
            }
        }
    }

    #[test]
    fn editing_a_preset_creates_one_saved_copy_and_round_trips() {
        for field in ColorField::ALL {
            let mut settings = Settings {
                active: 4,
                ..Default::default()
            };
            let original = settings.base();
            let mut edited = original;
            field.set(&mut edited, 0x123456);
            assert!(settings.edit_base(edited));
            assert_eq!(settings.saved.len(), 1);
            assert_eq!(settings.active, presets().len());
            assert_eq!(settings.base(), edited);
            assert_eq!(presets()[4].base, original);
            assert!(!settings.edit_base(edited));
            field.set(&mut edited, 0x345678);
            assert!(settings.edit_base(edited));
            assert_eq!(settings.saved.len(), 1);
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("palette.json");
            settings.save_to(&path).unwrap();
            let stored: Settings = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(stored.active, settings.active);
            assert_eq!(stored.base(), edited);
            assert_eq!(stored.saved[0].name, "Aluminium custom");
        }
    }

    #[test]
    fn custom_palette_contrast_reports_readable_and_unreadable_text() {
        let mut base = presets()[4].base;
        for field in ColorField::ALL {
            assert!(base.text_contrast(field) >= 4.5);
        }
        base.led = base.plate;
        assert_eq!(base.text_contrast(ColorField::Led), 1.);
        base.silk = base.ground;
        assert!(base.text_contrast(ColorField::Silk) < 4.5);
    }

    #[test]
    fn kill_confirmation_text_contrasts_with_its_surface_in_every_preset() {
        for preset in presets() {
            let tokens = preset.base.tokens();
            assert!(
                contrast(preset.base.silk, tokens.confirmation_surface) >= 4.5,
                "{} kill confirmation: {:.2}:1",
                preset.name,
                contrast(preset.base.silk, tokens.confirmation_surface)
            );
        }
        for preset in presets()
            .into_iter()
            .filter(|preset| preset.name != "Aluminium")
        {
            assert_eq!(preset.base.tokens().confirmation_surface, MANTLE);
        }
    }

    #[test]
    fn invalid_width_data_keeps_palette_selection() {
        let settings: Settings = serde_json::from_str(r#"{"active":3,"saved":[],"process_widths":{"columns":{"name":"bad"},"fill_name":true},"history_widths":null}"#).unwrap();
        assert_eq!(settings.active, 3);
        assert_eq!(settings.process_widths, Default::default());
        assert_eq!(settings.history_widths, Default::default());
    }

    #[test]
    fn column_settings_load_old_files_and_round_trip() {
        use crate::column_widths::Column;
        let old_settings =
            r#"{"active":0,"saved":[],"process_widths":{"columns":{"name":333.0,"memory":104.0}}}"#;
        let mut settings: Settings = serde_json::from_str(old_settings).unwrap();
        assert_eq!(settings.history_widths, Default::default());
        let live = crate::model::ProcessColumn::ALL.map(Column::from);
        let widths = settings.process_widths.compute(&live, 1400.);
        assert_eq!(
            widths[live
                .iter()
                .position(|column| *column == Column::Age)
                .unwrap()],
            Column::Age.default_width()
        );
        assert_eq!(
            widths[live
                .iter()
                .position(|column| *column == Column::Memory)
                .unwrap()],
            104.
        );
        assert_eq!(
            widths[live
                .iter()
                .position(|column| *column == Column::Name)
                .unwrap()],
            333.
        );
        settings.process_widths.set(Column::Age, 125.);
        settings.history_widths.set(Column::CoreTime, 177.);
        settings.detail_width = crate::details_width::DetailWidth::new(455.);
        let directory =
            std::env::temp_dir().join(format!("gtop-column-settings-{}", std::process::id()));
        let path = directory.join("palette.json");
        settings.save_to(&path).unwrap();
        let stored: Settings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored.process_widths, settings.process_widths);
        assert_eq!(
            stored.process_widths.compute(&live, 1400.)[live
                .iter()
                .position(|column| *column == Column::Age)
                .unwrap()],
            125.
        );
        assert_eq!(stored.history_widths, settings.history_widths);
        assert_eq!(stored.detail_width, settings.detail_width);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn disk_inspector_width_defaults_without_losing_old_settings() {
        use crate::inspector_model::InspectorWidth;
        let old = r#"{"active":2,"saved":[],"cpu_scale":"Core","detail_width":455}"#;
        let mut settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.active, 2);
        assert_eq!(settings.cpu_scale, CpuScale::Core);
        assert_eq!(settings.detail_width.pixels(), 455.);
        assert_eq!(settings.disk_inspector_width, InspectorWidth::default());
        settings.disk_inspector_width = InspectorWidth::new(497.);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        settings.save_to(&path).unwrap();
        let stored = Settings::load_from(&path);
        assert_eq!(stored.disk_inspector_width.pixels(), 497.);
        assert_eq!(stored.detail_width.pixels(), 455.);
        for (value, expected) in [
            ("null", 380.),
            ("\"bad\"", 380.),
            ("1", 280.),
            ("900", 560.),
        ] {
            let stored: Settings = serde_json::from_str(&format!(
                r#"{{"active":0,"saved":[],"disk_inspector_width":{value}}}"#
            ))
            .unwrap();
            assert_eq!(stored.disk_inspector_width.pixels(), expected);
        }
    }

    #[test]
    fn detail_width_defaults_clamps_and_survives_invalid_settings() {
        use crate::details_width::{
            DetailWidth, DETAIL_WIDTH_DEFAULT, DETAIL_WIDTH_MAX, DETAIL_WIDTH_MIN,
        };

        let old: Settings = serde_json::from_str(r#"{"active":0,"saved":[]}"#).unwrap();
        assert_eq!(old.detail_width, DetailWidth::default());
        assert_eq!(old.detail_width.pixels(), DETAIL_WIDTH_DEFAULT);

        let narrow: Settings =
            serde_json::from_str(r#"{"active":0,"saved":[],"detail_width":10}"#).unwrap();
        let wide: Settings =
            serde_json::from_str(r#"{"active":0,"saved":[],"detail_width":900}"#).unwrap();
        let invalid: Settings =
            serde_json::from_str(r#"{"active":0,"saved":[],"detail_width":"bad"}"#).unwrap();
        assert_eq!(narrow.detail_width.pixels(), DETAIL_WIDTH_MIN);
        assert_eq!(wide.detail_width.pixels(), DETAIL_WIDTH_MAX);
        assert_eq!(invalid.detail_width, DetailWidth::default());
    }

    #[test]
    fn cpu_scale_defaults_for_old_settings_and_round_trips_on_disk() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("palette.json");
        std::fs::write(&path, r#"{"active":0,"saved":[]}"#).unwrap();
        assert_eq!(Settings::load_from(&path).cpu_scale, CpuScale::Mac);

        let settings = Settings {
            cpu_scale: CpuScale::Core,
            ..Default::default()
        };
        settings.save_to(&path).unwrap();

        assert_eq!(Settings::load_from(&path).cpu_scale, CpuScale::Core);
    }

    #[test]
    fn unknown_cpu_scale_keeps_other_settings() {
        let settings: Settings =
            serde_json::from_str(r#"{"active":2,"saved":[],"cpu_scale":"Thread"}"#).unwrap();

        assert_eq!(settings.active, 2);
        assert_eq!(settings.cpu_scale, CpuScale::Mac);
    }

    #[test]
    fn queued_settings_keep_latest_state_after_a_pending_write() {
        let (sender, mut receiver) = futures::channel::mpsc::unbounded();
        sender
            .unbounded_send(Settings {
                active: 0,
                ..Default::default()
            })
            .unwrap();
        let first = futures::executor::block_on(next_settings(&mut receiver)).unwrap();
        for active in 1..100 {
            sender
                .unbounded_send(Settings {
                    active,
                    ..Default::default()
                })
                .unwrap();
        }
        let directory =
            std::env::temp_dir().join(format!("gtop-settings-order-{}", std::process::id()));
        let path = directory.join("palette.json");
        first.save_to(&path).unwrap();
        let latest = futures::executor::block_on(next_settings(&mut receiver)).unwrap();
        latest.save_to(&path).unwrap();
        let stored: Settings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored.active, 99);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn finish_writer_publishes_latest_settings_before_returning() {
        let (sender, mut receiver) = futures::channel::mpsc::unbounded();
        sender
            .unbounded_send(Settings {
                active: 1,
                ..Default::default()
            })
            .unwrap();
        let directory =
            std::env::temp_dir().join(format!("gtop-settings-shutdown-{}", std::process::id()));
        let path = directory.join("palette.json");
        let writer_path = path.clone();
        let writer = async move {
            while let Some(settings) = next_settings(&mut receiver).await {
                settings.save_to(&writer_path).unwrap();
            }
        };
        futures::executor::block_on(finish_writer(
            sender,
            Settings {
                active: 2,
                ..Default::default()
            },
            writer,
        ));
        let stored: Settings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored.active, 2);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn tokens_preserve_bases_and_choose_light_rules() {
        for p in presets() {
            let t = p.base.tokens();
            assert_eq!(t.base, p.base);
            assert_eq!(t.light, p.name == "Aluminium");
            assert_eq!(t.on_led, if t.light { 0xffffff } else { 0 });
            assert_eq!(mix(p.base.led, p.base.led, 0.5), p.base.led);
        }
    }
    #[test]
    fn random_uses_dark_and_light_ranges() {
        for i in 0..360 {
            for light in [0., 0.9] {
                let b = random_base([i as f64 / 360., light, 0.5, 0.5, 0.5]);
                assert_eq!(b.tokens().light, light < 0.2);
                assert_ne!(b.led, b.hot);
                assert_ne!(b.led, b.ok);
                assert!(lab(b.silk)[0] > 0.9 || lab(b.silk)[0] < 0.2);
            }
        }
    }

    #[test]
    fn memory_metric_defaults_to_footprint_and_old_files_read_as_footprint() {
        let old: Settings = serde_json::from_str(r#"{"active":2,"saved":[]}"#).unwrap();
        assert_eq!(old.memory, MemoryMetric::Footprint);
        let resident: Settings =
            serde_json::from_str(r#"{"active":2,"saved":[],"memory":"resident"}"#).unwrap();
        assert_eq!(resident.memory, MemoryMetric::Resident);
    }

    #[test]
    fn unknown_memory_metric_keeps_other_settings() {
        let settings: Settings =
            serde_json::from_str(r#"{"active":2,"saved":[],"memory":"swap","cpu_scale":"Core"}"#)
                .unwrap();
        assert_eq!(settings.memory, MemoryMetric::Footprint);
        assert_eq!(settings.active, 2);
        assert_eq!(settings.cpu_scale, CpuScale::Core);
    }

    #[test]
    fn memory_metric_is_saved_as_a_lowercase_word() {
        let settings = Settings {
            memory: MemoryMetric::Resident,
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains(r#""memory":"resident""#), "{json}");
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.memory, MemoryMetric::Resident);
    }

    #[test]
    fn memory_metric_picks_footprint_or_resident_size() {
        let mut process = ProcessInfo {
            memory_usage: 100,
            memory_footprint: Some(40),
            ..Default::default()
        };
        assert_eq!(MemoryMetric::Footprint.shown(&process), 40);
        assert_eq!(MemoryMetric::Resident.shown(&process), 100);
        process.memory_footprint = None;
        assert_eq!(MemoryMetric::Footprint.shown(&process), 100);
    }
}

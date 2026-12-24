//! Colors, fonts and pixel art, taken from the look of the game itself.

use crate::lang::{language, Language};
use eframe::egui::{self, Color32, FontFamily, FontId, Pos2, Rect, Stroke, TextStyle, Vec2};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const GRASS: Color32 = Color32::from_rgb(0x79, 0xC2, 0x57);
pub const GRASS_DARK: Color32 = Color32::from_rgb(0x5D, 0xA6, 0x40);
pub const PASTURE: Color32 = Color32::from_rgb(0xA8, 0xDB, 0x82);
pub const SOIL: Color32 = Color32::from_rgb(0x6A, 0x40, 0x26);
pub const SOIL_DARK: Color32 = Color32::from_rgb(0x57, 0x32, 0x1B);
pub const WOOD: Color32 = Color32::from_rgb(0x7E, 0x4E, 0x2A);
pub const BARK: Color32 = Color32::from_rgb(0x3A, 0x24, 0x15);
pub const LEAF: Color32 = Color32::from_rgb(0x2A, 0x72, 0x2E);
pub const SPROUT: Color32 = Color32::from_rgb(0x8F, 0xD9, 0x5B);
pub const GOLD: Color32 = Color32::from_rgb(0xFF, 0xC9, 0x3C);
pub const WATER: Color32 = Color32::from_rgb(0x1F, 0x64, 0x9A);
pub const ALARM: Color32 = Color32::from_rgb(0xA8, 0x2A, 0x20);
pub const SURFACE: Color32 = Color32::from_rgb(0xF4, 0xF8, 0xEE);
pub const SHADE: Color32 = Color32::from_rgb(0xE2, 0xEB, 0xD6);
pub const INK: Color32 = Color32::from_rgb(0x24, 0x2E, 0x1D);
pub const MUTED: Color32 = Color32::from_rgb(0x57, 0x63, 0x4C);

/// The only sizes of text in the window.
pub const TITLE: f32 = 17.0;
pub const BODY: f32 = 14.5;
pub const SMALL: f32 = 13.0;

/// Side of one art pixel.
const PIXEL: f32 = 4.0;

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn apply(ctx: &egui::Context) {
    load_fonts(ctx);
    ctx.set_theme(egui::Theme::Light);
    ctx.all_styles_mut(|style| {
        style.text_styles.insert(TextStyle::Body, regular(BODY));
        style.text_styles.insert(TextStyle::Button, regular(BODY));
        style.text_styles.insert(TextStyle::Heading, bold(TITLE));
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        // Scroll bars get their own room, so they never lie on a button.
        style.spacing.scroll = egui::style::ScrollStyle {
            floating_allocated_width: 12.0,
            floating_width: 4.0,
            foreground_color: true,
            dormant_handle_opacity: 0.35,
            active_handle_opacity: 0.5,
            interact_handle_opacity: 0.7,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.0,
            interact_background_opacity: 0.3,
            ..egui::style::ScrollStyle::thin()
        };
        let visuals = &mut style.visuals;
        visuals.override_text_color = Some(INK);
        visuals.panel_fill = SURFACE;
        visuals.window_fill = SURFACE;
        visuals.extreme_bg_color = Color32::WHITE;
        visuals.window_corner_radius = egui::CornerRadius::ZERO;
        visuals.menu_corner_radius = egui::CornerRadius::ZERO;
        visuals.selection.bg_fill = GRASS;
        visuals.selection.stroke = Stroke::new(2.0_f32, INK);
        let widgets = &mut visuals.widgets;
        for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            state.corner_radius = egui::CornerRadius::ZERO;
            state.weak_bg_fill = Color32::WHITE;
            state.bg_fill = Color32::WHITE;
            state.bg_stroke = Stroke::new(1.0_f32, MUTED);
        }
        widgets.hovered.weak_bg_fill = GRASS;
    });
}

/// A font of Windows. It stays in memory, so that another language does not load it a second time.
fn font_file(name: &'static str) -> Option<&'static [u8]> {
    static LOADED: Mutex<BTreeMap<&str, &[u8]>> = Mutex::new(BTreeMap::new());
    let mut loaded = LOADED.lock().unwrap();
    if !loaded.contains_key(name) {
        let folder = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        loaded.insert(name, Vec::leak(std::fs::read(format!("{folder}\\Fonts\\{name}")).ok()?));
    }
    loaded.get(name).copied()
}

/// Uses Windows fonts, because the game's names need Chinese characters. The first one suits the language of the window.
pub fn load_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    // Segoe UI fills in modifier letters and Segoe UI Symbol fills in decorations used in names. Only Malgun Gothic has
    // Korean letters.
    let (regular, bold) = match language() {
        Language::Korean => {
            (["malgun.ttf", "msyh.ttc", "segoeui.ttf", "seguisym.ttf"], ["malgunbd.ttf", "msyhbd.ttc", "seguisb.ttf", "seguisym.ttf"])
        }
        _ => (["msyh.ttc", "segoeui.ttf", "seguisym.ttf", "malgun.ttf"], ["msyhbd.ttc", "seguisb.ttf", "seguisym.ttf", "malgun.ttf"]),
    };
    for (family, files) in [(FontFamily::Proportional, regular), (FontFamily::Name("bold".into()), bold)] {
        let mut names = Vec::new();
        for file in files {
            let Some(bytes) = font_file(file) else { continue };
            fonts.font_data.insert(file.into(), Arc::new(egui::FontData::from_static(bytes)));
            names.push(file.to_owned());
        }
        names.extend(fallback.iter().cloned());
        fonts.families.insert(family, names);
    }
    ctx.set_fonts(fonts);
}

fn fruit_color(crop: &str) -> Color32 {
    match crop {
        "tomato" | "strawberry" | "chili" | "cherry" | "radish" => Color32::from_rgb(0xF0, 0x5A, 0x48),
        "carrot" | "pumpkin" | "sweet_potato" => Color32::from_rgb(0xFF, 0x98, 0x3D),
        "eggplant" | "blueberry" | "grape" | "lavender" => Color32::from_rgb(0xB0, 0x8C, 0xF0),
        _ => GOLD,
    }
}

/// Draws one plant standing on `base`. `growth` goes from 0 (just sown) to 1 (ripe).
pub fn plant(painter: &egui::Painter, base: Pos2, growth: f32, crop: &str) {
    let block = |x: f32, y: f32, w: f32, h: f32, color: Color32| {
        let min = base + Vec2::new(x * PIXEL, -(y + h) * PIXEL);
        painter.rect_filled(Rect::from_min_size(min, Vec2::new(w, h) * PIXEL), 0.0, color);
    };
    // 0 is a seedling with two leaves, 5 is a full plant.
    let stage = (growth.clamp(0.0, 1.0) * 5.0).floor();
    block(0.0, 0.0, 1.0, stage + 1.0, SPROUT);
    block(-1.0, stage + 1.0, 1.0, 1.0, SPROUT);
    block(1.0, stage + 1.0, 1.0, 1.0, SPROUT);
    if stage >= 2.0 {
        block(1.0, 1.0, 1.0, 1.0, SPROUT);
    }
    if stage >= 3.0 {
        block(-1.0, 2.0, 1.0, 1.0, SPROUT);
    }
    if growth >= 1.0 {
        block(-2.0, 2.0, 2.0, 2.0, fruit_color(crop));
        block(1.0, 3.0, 2.0, 2.0, fruit_color(crop));
    }
}

/// Draws pixel art with its feet on `base`. `color` tells the color of each letter; the others stay empty.
fn sprite(painter: &egui::Painter, base: Pos2, art: &[&str; 7], color: impl Fn(u8) -> Option<Color32>) {
    let corner = base - Vec2::new(4.0, 7.0) * PIXEL;
    for (y, line) in art.iter().enumerate() {
        for (x, letter) in line.bytes().enumerate() {
            if let Some(color) = color(letter) {
                let place = corner.round() + Vec2::new(x as f32, y as f32) * PIXEL;
                painter.rect_filled(Rect::from_min_size(place, Vec2::splat(PIXEL)), 0.0, color);
            }
        }
    }
}

/// The shape of the animal in its color. Those without a shape of their own look like a dog.
pub fn animal(painter: &egui::Painter, base: Pos2, id: &str) {
    const BIRD: [&str; 7] = ["..bb....", ".keb....", "..bb...b", "..bbbbbb", "..bbbbb.", "...bbb..", "...k.k.."];
    const BEAST: [&str; 7] = [".b......", "bbb.....", "ebbb...b", "bbbbbbbb", "..bbbbbb", "..bbbbbb", "..bb..bb"];
    const CRAWLER: [&str; 7] = ["........", "........", "......bb", ".bb..beb", "bbbb.bbb", "bb.bbbb.", "b...bb.."];
    const RABBIT: [&str; 7] = [".b.b....", ".b.b....", ".bbb....", ".ebbbb..", ".bbbbbbb", "..bbbbb.", "..bb.bb."];
    const SHEEP: [&str; 7] = ["........", "..bbbbb.", "dbbbbbbb", "debbbbbb", "ddbbbbbb", "..bbbbb.", "..d..d.."];
    const SQUIRREL: [&str; 7] = [".....bbb", ".b...b.b", "bbb..b..", "ebbb.bb.", ".bbbbbb.", "..bbbb..", "..bb.bb."];
    let art = match id {
        "rabbit" => &RABBIT,
        "sheep" => &SHEEP,
        "squirrel" => &SQUIRREL,
        "chicken" | "duck" | "quail" | "pigeon" | "goose" | "turkey" | "ostrich" | "owl" | "peacock" | "swan" | "flamingo"
        | "penguin" | "raptor" => &BIRD,
        "worm" | "silkworm" | "bee" | "firefly" | "krug" | "mussel" => &CRAWLER,
        _ => &BEAST,
    };
    let coat = match id {
        "chicken" | "goose" | "swan" | "cow" | "sheep" | "rabbit" | "goat" | "poro" | "panda" | "willump" | "silkworm" => {
            Color32::from_rgb(0xFF, 0xFB, 0xF0)
        }
        "duck" | "bee" | "firefly" | "golden_poro" | "camel" => GOLD,
        "pig" | "worm" | "flamingo" => Color32::from_rgb(0xE8, 0x8C, 0x86),
        "raptor" | "peacock" | "gromp" | "skaarl" | "sentinel" | "ocean" | "mussel" => Color32::from_rgb(0x1F, 0x7F, 0x8E),
        "pigeon" | "donkey" | "krug" | "ostrich" | "buffalo" | "murkwolf" | "penguin" | "cloud" => Color32::from_rgb(0x6E, 0x7A, 0x8C),
        "bramble" | "infernal" | "herald" => ALARM,
        _ => Color32::from_rgb(0x9A, 0x5B, 0x2E),
    };
    sprite(painter, base, art, |letter| match letter {
        b'b' => Some(coat),
        b'd' => Some(SOIL),
        b'e' => Some(INK),
        b'k' => Some(Color32::from_rgb(0xD9, 0x6C, 0x1E)),
        _ => None,
    });
}

/// An oven with a chimney. It has a fire while it works, and glows when the goods are ready.
pub fn machine(painter: &egui::Painter, base: Pos2, works: bool, ready: bool) {
    const OVEN: [&str; 7] = [".....m..", ".....m..", "mmmmmmmm", "mddddddm", "mdffffdm", "mdffffdm", "mmmmmmmm"];
    let fire = match (works, ready) {
        (_, true) => GOLD,
        (true, _) => Color32::from_rgb(0xF0, 0x7A, 0x2C),
        _ => SOIL_DARK,
    };
    sprite(painter, base, &OVEN, |letter| match letter {
        b'm' => Some(Color32::from_rgb(0xD2, 0xB0, 0x8A)),
        b'd' => Some(SOIL_DARK),
        b'f' => Some(fire),
        _ => None,
    });
}

/// Window icon: a sprout on soil.
pub fn icon() -> egui::IconData {
    const ART: [&str; 8] = [
        "........", "..gg.gg.", "..gggg..", "....g...", "....g...", ".ssssss.", "ssssssss", ".ssssss.",
    ];
    const SCALE: usize = 8;
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            let color = match ART[y / SCALE].as_bytes()[x / SCALE] {
                b'g' => GRASS_DARK,
                b's' => SOIL,
                _ => Color32::TRANSPARENT,
            };
            rgba.extend_from_slice(&color.to_array());
        }
    }
    egui::IconData { rgba, width: 64, height: 64 }
}

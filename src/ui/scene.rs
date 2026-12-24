//! The picture of the whole farm: beds with the real crops, pens with the animals, and the machines of the workshop.

use super::parts::minutes_until;
use crate::bot::{now, Plot, Shared};
use crate::lang::{language, say, Language};
use crate::menu::{grouped, minutes_text, Place};
use crate::theme::{self, bold, regular, *};
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{self, Align2, Color32, Painter, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType};

const MARGIN: f32 = 14.0;
const GAP: f32 = 10.0;
const MOST_COLUMNS: usize = 6;
const PLANT_ROW: f32 = 37.0;
const PLACE_HEIGHT: f32 = 52.0;
const INSET: f32 = 10.0; // Of the texts from the edge of their bed, pen or machine
const LEAST_NAME: f32 = 12.0; // The smallest letters of a long name
const PICTURE_WIDTH: std::ops::RangeInclusive<f32> = 46.0..=52.0; // For the animal or the machine at the left

pub fn farm(ui: &mut Ui, shared: &Shared) {
    let room = ui.available_width() - 2.0 * MARGIN;
    // Of a bed, a pen or a machine. Names are longer in the other languages.
    let least_width = if language() == Language::Chinese { 190.0 } else { 215.0 };
    let columns = (((room + GAP) / (least_width + GAP)) as usize).clamp(1, MOST_COLUMNS);
    let width = (room + GAP) / columns as f32 - GAP;
    let bed_rows = shared.plots.len().div_ceil(columns);
    let plant_rows = if bed_rows > 2 { 1 } else { 2 };
    let bed_height = 40.0 + plant_rows as f32 * PLANT_ROW;
    let places = shared.pens.len() + shared.machines.len();
    let beds_end = bed_rows as f32 * (bed_height + GAP);
    let height = 2.0 * MARGIN + beds_end + places.div_ceil(columns) as f32 * (PLACE_HEIGHT + GAP) - GAP;

    let (lawn, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(lawn);
    grass(&painter, lawn);
    let spot = |i: usize, top: f32, height: f32| {
        let (column, row) = ((i % columns) as f32, (i / columns) as f32);
        let corner = lawn.min + Vec2::splat(MARGIN) + Vec2::new(column * (width + GAP), top + row * (height + GAP));
        Rect::from_min_size(corner, Vec2::new(width, height))
    };
    for (i, plot) in shared.plots.iter().enumerate() {
        let name = plot.crop.as_ref().map(|id| shared.crops.iter().find(|c| &c.id == id).map_or(id, |c| &c.name));
        bed(ui, &painter, spot(i, 0.0, bed_height), i, plot, name.map(String::as_str), plant_rows);
    }
    // The next plot is shown where it does not take a line of its own.
    if let Some((price, level)) = shared.next_plot.filter(|_| shared.plots.len() % columns > 0) {
        let rect = spot(shared.plots.len(), 0.0, bed_height);
        painter.rect_filled(rect, 0.0, GRASS_DARK);
        painter.text(rect.center() - Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, say("下一块地"), bold(BODY), INK);
        let price = format!("{} 金币", grouped(price));
        let text = if level > shared.level { format!("{level} 级可开，{price}") } else { price };
        painter.text(rect.center() + Vec2::new(0.0, 11.0), Align2::CENTER_CENTER, say(&text), regular(SMALL), INK);
    }
    let pens = shared.pens.iter().map(|pen| (pen, true));
    for (i, (place, is_pen)) in pens.chain(shared.machines.iter().map(|machine| (machine, false))).enumerate() {
        pen_or_machine(ui, &painter, spot(i, beds_end, PLACE_HEIGHT), i, place, is_pen);
    }
}

fn grass(painter: &Painter, lawn: Rect) {
    painter.rect_filled(lawn, 0.0, GRASS);
    // Tufts are scattered by a fixed hash, so they stay put between frames.
    let scatter = |seed: usize, range: f32| {
        let mixed = (seed as u32).wrapping_add(1).wrapping_mul(0x9E37_79B1);
        let mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x85EB_CA77);
        ((mixed ^ (mixed >> 13)) % 10_000) as f32 / 10_000.0 * range
    };
    for i in 0..(lawn.area() / 1800.0) as usize {
        let spot = lawn.min + Vec2::new(scatter(i * 2, lawn.width()).round(), scatter(i * 2 + 1, lawn.height()).round());
        painter.rect_filled(Rect::from_min_size(spot, Vec2::new(3.0, 6.0)), 0.0, GRASS_DARK);
        painter.rect_filled(Rect::from_min_size(spot + Vec2::new(3.0, 3.0), Vec2::splat(3.0)), 0.0, GRASS_DARK);
    }
}

/// A name at the left and a time at the right. A long name gets smaller, and what is still too long is cut off.
fn label(painter: &Painter, rect: Rect, name: &str, name_color: Color32, time: &str, time_color: Color32) {
    let time = painter.layout_no_wrap(time.to_owned(), regular(SMALL), time_color);
    let room = (rect.width() - time.size().x - 4.0).max(0.0);
    let width = painter.layout_no_wrap(name.to_owned(), bold(BODY), name_color).size().x;
    let size = if width > room { (BODY * room / width).floor().max(LEAST_NAME) } else { BODY };
    let mut words = LayoutJob::simple_singleline(name.to_owned(), bold(size), name_color);
    words.wrap = TextWrapping::truncate_at_width(room);
    let words = painter.layout_job(words);
    painter.galley(egui::pos2(rect.left(), rect.center().y - words.size().y / 2.0), words, name_color);
    painter.galley(egui::pos2(rect.right() - time.size().x, rect.center().y - time.size().y / 2.0), time, time_color);
}

/// Gives screen readers the text that is only painted.
fn announce(ui: &Ui, rect: Rect, id: impl std::hash::Hash, text: String) {
    let response = ui.interact(rect, ui.id().with(id), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &text));
}

/// How much of the time from `since` until `ready_at` is over, from 0 to 1.
fn progress(since: f64, ready_at: f64) -> f32 {
    ((now() - since) / (ready_at - since).max(1.0)).clamp(0.0, 1.0) as f32
}

fn bed(ui: &Ui, painter: &Painter, rect: Rect, index: usize, plot: &Plot, name: Option<&str>, plant_rows: usize) {
    painter.rect_filled(rect, 0.0, SOIL);
    let row_y = |row: usize| rect.top() + 34.0 + PLANT_ROW * (row + 1) as f32 - 4.0;
    for row in 0..plant_rows {
        painter.rect_filled(Rect::from_x_y_ranges(rect.x_range(), row_y(row)..=row_y(row) + 4.0), 0.0, SOIL_DARK);
    }
    painter.rect_stroke(rect, 0.0, Stroke::new(3.0_f32, BARK), StrokeKind::Inside);

    let minutes = minutes_until(plot.ready_at);
    let (title, time, time_color) = match name {
        None => ("空地", String::new(), Color32::WHITE),
        Some(name) if minutes < 1 => (name, "熟了".into(), GOLD),
        Some(name) => (name, minutes_text(minutes), Color32::WHITE),
    };
    let (title, time) = (say(title), say(&time));
    let line = Rect::from_min_size(rect.min + Vec2::new(INSET, 7.0), Vec2::new(rect.width() - 2.0 * INSET, 24.0));
    label(painter, line, &title, Color32::WHITE, &time, time_color);
    if let Some(crop) = &plot.crop {
        let growth = if minutes < 1 { 1.0 } else { progress(plot.planted_at, plot.ready_at).min(0.99) };
        let plants = ((rect.width() - 40.0) / 34.0).floor().max(1.0);
        let step = (rect.width() - 40.0) / plants;
        for row in 0..plant_rows {
            for i in 0..plants as usize {
                let x = (rect.left() + 18.0 + step * (i as f32 + 0.5)).round();
                theme::plant(painter, egui::pos2(x, row_y(row)), growth, crop);
            }
        }
    }
    announce(ui, rect, ("bed", index), format!("{}: {title} {time}", say(&format!("第 {} 块地", index + 1))));
}

/// A fenced pen with its animal, or a machine with its fire. The bar shows how far it is.
fn pen_or_machine(ui: &Ui, painter: &Painter, rect: Rect, index: usize, place: &Place, is_pen: bool) {
    let (ground, border, ink, done) = if is_pen { (PASTURE, WOOD, INK, LEAF) } else { (WOOD, BARK, Color32::WHITE, SPROUT) };
    painter.rect_filled(rect, 0.0, ground);
    painter.rect_stroke(rect, 0.0, Stroke::new(3.0_f32, border), StrokeKind::Inside);

    let minutes = place.ready_at.map(minutes_until);
    let ready = !place.young && minutes.is_some_and(|m| m < 1);
    let (name, time) = match (place.id.is_empty(), minutes) {
        (true, _) => (if is_pen { "空栏位" } else { "空着" }, String::new()),
        (false, Some(minutes)) if minutes > 0 => (place.name.as_str(), minutes_text(minutes)),
        (false, _) if place.young => (place.name.as_str(), "还小".into()),
        (false, Some(_)) => (place.name.as_str(), if is_pen { "能收了" } else { "做好了" }.into()),
        (false, None) => (place.name.as_str(), "还没喂".into()),
    };
    let (name, time) = (say(name), say(&time));
    let picture = (rect.width() - 146.0).clamp(*PICTURE_WIDTH.start(), *PICTURE_WIDTH.end());
    let feet = rect.left_center() + Vec2::new(picture / 2.0 + 2.0, 14.0);
    if !is_pen {
        theme::machine(painter, feet, !place.id.is_empty(), ready);
    } else if !place.id.is_empty() {
        theme::animal(painter, feet, &place.id);
    }
    let words = Rect::from_min_max(rect.min + Vec2::new(picture, 8.0), egui::pos2(rect.right() - INSET, rect.top() + 30.0));
    label(painter, words, &name, ink, &time, if ready && !is_pen { GOLD } else { ink });
    if let Some(ready_at) = place.ready_at {
        let track = Rect::from_min_size(egui::pos2(words.left(), rect.bottom() - 17.0), Vec2::new(words.width(), 5.0));
        painter.rect_filled(track, 0.0, if is_pen { GRASS_DARK } else { SOIL_DARK });
        let share = if ready { 1.0 } else { progress(place.since, ready_at) };
        let part = Rect::from_min_size(track.min, Vec2::new((track.width() * share).round(), track.height()));
        painter.rect_filled(part, 0.0, if ready { GOLD } else { done });
    }
    announce(ui, rect, ("place", index), format!("{name} {time}"));
}

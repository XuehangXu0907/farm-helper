//! The building blocks of the pages: columns, headings, switches, lists of buttons, neighbors, thefts and activity.

use crate::autos::Auto;
use crate::bot::{now, Config, Crop, Neighbor, Shared, AUTO_CROP, STEAL_PAUSE};
use crate::lang::{go_on, say};
use crate::menu::{minutes_text, Choice, Fold, Kind, Request, Row};
use crate::thefts::{self, Theft};
use crate::theme::{bold, regular, *};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, Align, Button, Color32, ComboBox, DragValue, FontId, Frame, Galley, Label, Layout, Margin, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CONFIRM_DELAY: Duration = Duration::from_millis(400); // A double click must not confirm
pub const SWITCH: Vec2 = Vec2::new(36.0, 18.0);
pub const GUTTER: f32 = 28.0;
const SWITCH_GAP: f32 = 10.0;
const DETAIL_WIDTH: f32 = 170.0; // With less room than this beside the buttons, they move below the text
const NAMES_SHARE: f32 = 0.34; // Longer names do not widen the column of names in a list
const CLOCK_WIDTH: f32 = 44.0;
/// At the right of everything that scrolls, also while there is no bar, so nothing moves when it appears.
pub const SCROLL_ROOM: f32 = 14.0;

/// The button that waits for its second click, and since when.
pub type Confirm = Option<(Request, Instant)>;

pub fn minutes_until(time: f64) -> i64 {
    ((time - now()) / 60.0).ceil() as i64
}

/// Lays out text so that no line starts with a space or a closing mark. egui only takes care of the narrow marks.
fn layout(ui: &Ui, mut job: LayoutJob) -> Arc<Galley> {
    let closing = |chr: char| "，。、：；！？）”".contains(chr);
    loop {
        let galley = ui.fonts(|fonts| fonts.layout_job(job.clone()));
        let chars: Vec<(usize, char)> = job.text.char_indices().collect();
        let mut end = 0;
        let better = galley.rows.iter().find_map(|row| {
            let start = end;
            end += row.char_count_including_newline();
            let next = chars.get(end).filter(|_| !row.ends_with_newline)?;
            if next.1 == ' ' {
                let word = chars[end..].iter().find(|(_, chr)| *chr != ' ').map_or(job.text.len(), |(at, _)| *at);
                return Some(next.0..word);
            }
            // The last character of the line moves to the next one together with the mark.
            let last = chars.get(start + 1..end)?.iter().rev().find(|(_, chr)| !closing(*chr)).filter(|_| closing(next.1))?;
            Some(last.0..last.0)
        });
        match better {
            Some(range) => break_line(&mut job, range),
            None => return galley,
        }
    }
}

/// Puts a line break in place of a part of the text.
fn break_line(job: &mut LayoutJob, range: Range<usize>) {
    let moved = |at: usize| if at >= range.end { at + 1 - range.len() } else { at.min(range.start) };
    for section in &mut job.sections {
        section.byte_range = moved(section.byte_range.start)..moved(section.byte_range.end);
    }
    job.text.replace_range(range, "\n");
}

/// Text that takes as many lines as it needs, in the language of the window.
pub fn paragraph(ui: &mut Ui, text: &str, font: FontId, color: Color32) {
    quote(ui, &say(text), font, color);
}

/// The same for the words of somebody else, which stay as they are.
pub fn quote(ui: &mut Ui, text: &str, font: FontId, color: Color32) {
    let galley = layout(ui, LayoutJob::simple(text.to_owned(), font, color, ui.available_width()));
    ui.label(galley);
}

pub fn note(ui: &mut Ui, text: &str) {
    paragraph(ui, text, regular(SMALL), MUTED);
}

/// Starts a part of a page: its title on a wooden plank.
pub fn heading(ui: &mut Ui, title: &str) {
    if ui.cursor().top() > ui.max_rect().top() + 1.0 {
        ui.add_space(22.0);
    }
    ui.label(RichText::new(say(title)).font(bold(TITLE)));
    let (plank, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
    ui.painter().rect_filled(plank, 0.0, WOOD);
    ui.add_space(4.0);
}

/// A list or a page that can be higher than the window. Each `id` keeps its own position.
pub fn scroll<R>(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.spacing_mut().scroll.floating_allocated_width = 0.0;
    let area = ScrollArea::vertical().id_salt(id).auto_shrink([false, false]);
    area.show(ui, |ui| {
        ui.set_max_width(ui.available_width() - SCROLL_ROOM);
        add(ui)
    })
    .inner
}

/// Makes as many columns as there is room for, at least one.
pub fn columns(ui: &mut Ui, most: usize, least_width: f32, add: impl FnOnce(&mut [Ui])) {
    let room = ui.available_width();
    let count = (((room + GUTTER) / (least_width + GUTTER)) as usize).clamp(1, most);
    let width = (room + GUTTER) / count as f32 - GUTTER;
    let (corner, bottom) = (ui.cursor().min, ui.max_rect().bottom());
    let column = |i: usize| {
        let left = corner.x + i as f32 * (width + GUTTER);
        let place = Rect::from_x_y_ranges(left..=left + width, corner.y..=bottom);
        let mut column = ui.new_child(UiBuilder::new().max_rect(place).layout(Layout::top_down(Align::LEFT)));
        column.set_width(width);
        column
    };
    let mut columns: Vec<Ui> = (0..count).map(column).collect();
    add(&mut columns);
    let height = columns.iter().map(|c| c.min_rect().height()).fold(0.0, f32::max);
    ui.advance_cursor_after_rect(Rect::from_min_size(corner, Vec2::new(room, height)));
}

/// A switch with its name and a note, which take as many lines as they need. Returns true when it was flipped.
pub fn switch(ui: &mut Ui, on: &mut bool, name: &str, note: &str) -> bool {
    let (name, note) = (say(name), say(note));
    let width = ui.available_width();
    let mut words = LayoutJob::default();
    words.append(&name, 0.0, TextFormat::simple(bold(BODY), INK));
    if !note.is_empty() {
        words.append("  ", 0.0, TextFormat::simple(regular(BODY), INK));
        words.append(&note, 0.0, TextFormat::simple(regular(SMALL), MUTED));
    }
    words.wrap.max_width = (width - SWITCH.x - SWITCH_GAP).max(40.0);
    let words = layout(ui, words);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, words.size().y + 8.0), Sense::click());
    let clicked = response.clicked();
    if clicked {
        *on = !*on;
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, format!("{name} {note}")));
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect.expand2(Vec2::new(6.0, 0.0)), 0.0, SHADE);
    }
    if response.has_focus() {
        painter.rect_stroke(rect.expand2(Vec2::new(6.0, 0.0)), 0.0, Stroke::new(2.0_f32, WATER), StrokeKind::Inside);
    }
    // The switch stands beside the first line.
    let track = Rect::from_min_size(rect.min + Vec2::new(0.0, 5.0), SWITCH);
    let (fill, knob, knob_x) = if *on { (LEAF, Color32::WHITE, track.right() - 9.0) } else { (Color32::WHITE, MUTED, track.left() + 9.0) };
    painter.rect(track, 0.0, fill, Stroke::new(2.0_f32, if *on { LEAF } else { MUTED }), StrokeKind::Inside);
    painter.rect_filled(Rect::from_center_size(egui::pos2(knob_x, track.center().y), Vec2::splat(10.0)), 0.0, knob);
    painter.galley(rect.min + Vec2::new(SWITCH.x + SWITCH_GAP, 4.0), words, INK);
    clicked
}

/// The switches of one part. Returns true when a setting changed.
pub fn switches(ui: &mut Ui, autos: &[Auto], config: &mut Config, crops: &[Crop], level: i64) -> bool {
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        for auto in autos {
            let (name, note) = auto.words();
            let matters = auto.matters(config);
            changed |= ui.add_enabled_ui(matters, |ui| switch(ui, auto.setting(config), name, note)).inner;
            if *auto == Auto::Plant {
                changed |= ui.add_enabled_ui(config.plant, |ui| crop_choice(ui, config, crops, level)).inner;
            }
            if *auto == Auto::Steal {
                changed |= ui.add_enabled_ui(config.steal, |ui| steal_pause(ui, config)).inner;
            }
        }
    });
    changed
}

fn crop_choice(ui: &mut Ui, config: &mut Config, crops: &[Crop], level: i64) -> bool {
    let mut changed = false;
    let open = || crops.iter().filter(|c| c.level <= level);
    let selected = match crops.iter().find(|c| c.id == config.crop) {
        Some(crop) => crop.name.clone(),
        None if config.crop == AUTO_CROP => open().next().map_or("自动".into(), |best| format!("自动（{}）", best.name)),
        None => "请选择".into(),
    };
    below_switch(ui, |ui| {
        ComboBox::from_id_salt("crop").width(110.0).selected_text(say(&selected)).show_ui(ui, |ui| {
            changed |= ui.selectable_value(&mut config.crop, AUTO_CROP.into(), say("自动，哪种赚得多种哪种")).changed();
            for crop in open() {
                let label = format!("{}   每分钟 {:.2} 金币", crop.name, crop.rate);
                changed |= ui.selectable_value(&mut config.crop, crop.id.clone(), say(&label)).changed();
            }
        });
        ui.add(Label::new(RichText::new(say("没有别的要种时种它")).size(SMALL).color(MUTED)).extend());
    });
    changed
}

/// What belongs to a switch, level with its words. What does not fit into the line goes below.
fn below_switch(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(SWITCH.x + SWITCH_GAP);
        ui.horizontal_wrapped(add);
    });
}

/// The shortest and the longest pause between two thefts, to type or to drag. Returns true when a change is finished.
fn steal_pause(ui: &mut Ui, config: &mut Config) -> bool {
    let mut finished = false;
    below_switch(ui, |ui| {
        ui.add(Label::new(say("每偷一块，等")).extend());
        for i in 0..2 {
            if i == 1 {
                ui.label(go_on("到"));
            }
            let field = DragValue::new(&mut config.steal_pause[i]).range(STEAL_PAUSE).speed(0.2).max_decimals(1);
            let field = field.custom_formatter(|seconds, _| seconds.to_string()).update_while_editing(false);
            let field = ui.add(field).on_hover_text(say("点一下输入，或者左右拖"));
            if field.changed() {
                // The other one moves along, so the longest pause is never shorter than the shortest.
                let [least, most] = config.steal_pause;
                config.steal_pause = if i == 0 { [least, most.max(least)] } else { [least.min(most), most] };
            }
            finished |= field.drag_stopped() || field.changed() && !field.dragged();
        }
        ui.add(Label::new(go_on("秒")).extend());
    });
    finished
}

/// Draws the rows of a part. Offers that are not possible now are folded away below the others.
pub fn part_rows(ui: &mut Ui, part: &str, rows: &[&Row], unfold: bool, busy: &[&Request], confirm: &mut Confirm) -> Option<Request> {
    let (folded, open): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|r| r.is_folded());
    if open.is_empty() {
        note(ui, "现在没有能做的。");
    }
    let names = names_width(ui, rows);
    let mut pressed = action_list(ui, &open, names, |_| true, busy, confirm);
    if !folded.is_empty() {
        ui.add_space(6.0);
        let title = match folded[0].fold {
            Fold::Always => format!("名单，{} 人", folded.len()),
            _ => format!("现在做不了的 {} 项", folded.len()),
        };
        egui::CollapsingHeader::new(RichText::new(say(&title)).color(MUTED)).id_salt(part).default_open(unfold).show_unindented(ui, |ui| {
            pressed = pressed.take().or(action_list(ui, &folded, names, |_| true, busy, confirm));
        });
    }
    pressed
}

/// How wide a text is that stays on one line.
pub fn one_line(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), font, INK).size().x
}

/// The name of a row in the language of the window.
fn name_of(row: &Row) -> String {
    if row.of_player { row.name.clone() } else { say(&row.name) }
}

/// The width of the names in a list, so that the details start at the same place in all rows.
fn names_width(ui: &Ui, rows: &[&Row]) -> f32 {
    let most = ui.available_width() * NAMES_SHARE;
    rows.iter().map(|row| one_line(ui, &name_of(row), bold(BODY))).filter(|width| *width <= most).fold(0.0, f32::max)
}

/// Draws rows with the buttons that `shown` picks. Returns the request of a button that was pressed, after its
/// second click if it needs one.
pub fn action_rows(
    ui: &mut Ui,
    rows: &[&Row],
    shown: impl Fn(&Choice) -> bool,
    busy: &[&Request],
    confirm: &mut Confirm,
) -> Option<Request> {
    let names = names_width(ui, rows);
    action_list(ui, rows, names, shown, busy, confirm)
}

fn action_list(
    ui: &mut Ui,
    rows: &[&Row],
    names: f32,
    shown: impl Fn(&Choice) -> bool,
    busy: &[&Request],
    confirm: &mut Confirm,
) -> Option<Request> {
    let mut pressed = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, row) in rows.iter().enumerate() {
            let fill = if i % 2 == 0 { SHADE } else { SURFACE };
            Frame::new().fill(fill).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                pressed = pressed.take().or(action_row(ui, row, names, &shown, busy, confirm));
            });
        }
    });
    pressed
}

fn action_row(
    ui: &mut Ui,
    row: &Row,
    names: f32,
    shown: impl Fn(&Choice) -> bool,
    busy: &[&Request],
    confirm: &mut Confirm,
) -> Option<Request> {
    let asked_at = |request: &Request| confirm.as_ref().filter(|(asked, _)| asked == request).map(|(_, at)| *at);
    let label = |choice: &Choice| match &choice.request {
        Some(request) if busy.contains(&request) => say("正在做…"),
        Some(request) if asked_at(request).is_some() => say(&format!("确定{}？", choice.label)),
        _ => say(&choice.label),
    };
    let buttons: Vec<_> = row.choices.iter().filter(|c| shown(c)).map(|c| (c, label(c), c.request.as_ref().and_then(asked_at))).collect();

    // The text takes as many lines as it needs, so the room beside the buttons is worked out first.
    let (width, gap) = (ui.available_width(), ui.spacing().item_spacing.x);
    let padding = ui.spacing().button_padding.x * 2.0;
    let taken: f32 = buttons.iter().map(|(_, label, _)| one_line(ui, label, regular(BODY)) + padding + gap + 2.0).sum();
    let title = name_of(row);
    let own_name = one_line(ui, &title, bold(BODY));
    let name = own_name.max(names) + gap;
    let words = say(&row.detail);
    let detail = |room: f32| layout(ui, LayoutJob::simple(words.clone(), regular(BODY), MUTED, room.max(40.0)));
    let (beside, alone) = (detail(width - taken - name), detail(width - name));
    let squeezed = width - taken - name < DETAIL_WIDTH.min(alone.size().x) || beside.rows.len() > alone.rows.len() + 1;
    let below = !buttons.is_empty() && squeezed;
    let detail = if below { alone } else { beside };

    let mut pressed = None;
    let mut draw_buttons = |ui: &mut Ui| {
        for (choice, label, asked_at) in buttons.iter().rev() {
            if choice.kind == Kind::Reason {
                ui.label(RichText::new(label).size(SMALL).color(MUTED));
                continue;
            }
            let free = choice.request.as_ref().filter(|r| !busy.contains(r));
            let button = Button::new(label);
            let button = if asked_at.is_some() { button.fill(GOLD) } else { button };
            let clicked = ui.add_enabled(free.is_some(), button).clicked();
            let Some(request) = free.filter(|_| clicked) else { continue };
            if choice.kind == Kind::Spend && asked_at.is_none() {
                *confirm = Some((request.clone(), Instant::now()));
            } else if asked_at.is_none_or(|at| at.elapsed() >= CONFIRM_DELAY) {
                *confirm = None;
                pressed = Some(request.clone());
            }
        }
    };
    let line = |ui: &mut Ui, height: f32, layout: Layout, add: &mut dyn FnMut(&mut Ui)| {
        ui.allocate_ui_with_layout(Vec2::new(width, height), layout, |ui| {
            ui.set_min_width(width);
            add(ui);
        });
    };
    let height = detail.size().y.max(28.0);
    let mut draw_text = |ui: &mut Ui| {
        ui.label(RichText::new(&title).font(bold(BODY)));
        ui.add_space(name - gap - own_name);
        ui.add(Label::new(detail.clone()));
    };
    if below {
        line(ui, height, Layout::left_to_right(Align::Center), &mut draw_text);
        line(ui, 32.0, Layout::right_to_left(Align::Center).with_main_wrap(true), &mut draw_buttons);
    } else {
        line(ui, height, Layout::right_to_left(Align::Center), &mut |ui| {
            draw_buttons(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), &mut draw_text);
        });
    }
    pressed
}

/// When the next crop of a neighbor can be taken, if that is still to come.
fn free_at(next_free: &HashMap<String, Option<f64>>, neighbor: &Neighbor) -> Option<f64> {
    next_free.get(&neighbor.pid).copied().flatten().filter(|&at| at > now())
}

/// The neighbor to steal from next, and when.
pub fn next_theft(shared: &Shared) -> Option<(&Neighbor, f64)> {
    let config = &shared.config;
    let allowed = |n: &&Neighbor| config.steal && !config.never_steal.contains(&n.pid);
    let next = shared.neighbors.iter().filter(allowed).filter_map(|n| Some((n, free_at(&shared.next_free, n)?)));
    next.min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Farms sorted by how soon there is something to take. `help` has the buttons to water their plots. Returns whether
/// the list of farms to leave alone changed, and the button that was pressed.
pub fn neighbors(ui: &mut Ui, shared: &mut Shared, help: &[Request]) -> (bool, Option<Request>) {
    let Shared { config, neighbors, next_free, requests, .. } = shared;
    let never_steal = &mut config.never_steal;
    let target = |n: &Neighbor, listed: bool| n.stealable > 0 && !listed;
    let mut farms: Vec<(&Neighbor, bool)> = neighbors.iter().map(|n| (n, never_steal.contains(&n.pid))).collect();
    farms.sort_by(|a, b| {
        let time = |n: &Neighbor| free_at(next_free, n).unwrap_or(f64::MAX);
        target(b.0, b.1).cmp(&target(a.0, a.1)).then(time(a.0).total_cmp(&time(b.0)))
    });

    let words = [("狗", SMALL), ("有", BODY), ("无", BODY)].map(|(text, size)| one_line(ui, &say(text), regular(size)));
    let dog = words.into_iter().fold(24.0, f32::max).ceil();
    let widths = [38.0, dog, 118.0, 36.0, if help.is_empty() { 0.0 } else { 78.0 }];
    let gap = ui.spacing().item_spacing.x;
    let taken: f32 = widths.iter().filter(|w| **w > 0.0).map(|w| w + gap).sum();
    let wide = (ui.available_width() - 20.0 - taken).max(80.0);
    let line = |ui: &mut Ui, fill: Color32, cells: [RichText; 4], last: &mut dyn FnMut(&mut Ui, usize)| {
        Frame::new().fill(fill).inner_margin(Margin::symmetric(10, 3)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let height = ui.spacing().interact_size.y; // The box needs it, and everything stands level with the box
                let mut cell = |width: f32, add: &mut dyn FnMut(&mut Ui)| {
                    ui.allocate_ui_with_layout(Vec2::new(width, height), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_width(width);
                        add(ui);
                    });
                };
                for (text, width) in cells.into_iter().zip([wide, widths[0], widths[1], widths[2]]) {
                    cell(width, &mut |ui| {
                        ui.add(Label::new(text.clone()).truncate());
                    });
                }
                for i in [3, 4].into_iter().filter(|i| widths[*i] > 0.0) {
                    cell(widths[i], &mut |ui| last(ui, i));
                }
            });
        });
    };
    let head = |text: &str| RichText::new(say(text)).size(SMALL).color(MUTED);
    let (mut changed, mut pressed) = (false, None);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        line(ui, SURFACE, [head("农场"), head("等级"), head("狗"), head("下次能偷")], &mut |ui, i| {
            if i == 3 {
                ui.label(head("不偷"));
            }
        });
        for (i, (n, listed)) in farms.into_iter().enumerate() {
            let next = if n.stealable > 0 {
                RichText::new(say(&format!("现在 {} 块", n.stealable))).font(bold(BODY))
            } else if let Some(time) = free_at(next_free, n) {
                RichText::new(say(&format!("{}后", minutes_text(minutes_until(time).max(1)))))
            } else {
                RichText::new(say("暂时没有")).color(MUTED)
            };
            let fill = match (target(n, listed), i % 2) {
                (true, _) => GOLD,
                (false, 0) => SHADE,
                _ => SURFACE,
            };
            let dog = RichText::new(say(if n.dog { "有" } else { "无" }));
            line(ui, fill, [RichText::new(&n.label), RichText::new(n.level.to_string()), dog, next], &mut |ui, i| {
                if i == 3 {
                    let mut never = listed;
                    if ui.checkbox(&mut never, "").on_hover_text(say(&format!("不偷 {}", n.label))).changed() {
                        changed = true;
                        if never {
                            never_steal.insert(n.pid.clone());
                        } else {
                            never_steal.remove(&n.pid);
                        }
                    }
                } else if let Some(request) = help.iter().find(|r| r.body["pid"] == n.pid.as_str()) {
                    let busy = requests.contains(request);
                    let button = Button::new(say(if busy { "正在做…" } else { "帮浇水" })).small();
                    if ui.add_enabled(!busy, button).clicked() {
                        pressed = Some(request.clone());
                    }
                }
            });
        }
    });
    (changed, pressed)
}

/// The words of a cell in a list, the width of the cell, and the side where they stand.
pub type Cell = (RichText, f32, Align);

/// A list that can get long, so only the lines on the screen are drawn.
pub fn lines<T>(ui: &mut Ui, lines: &[T], look: impl Fn(&T, f32) -> (Color32, Vec<Cell>)) {
    let (height, width) = (28.0, ui.available_width());
    let (whole, _) = ui.allocate_exact_size(Vec2::new(width, height * lines.len() as f32), Sense::hover());
    let line_at = |y: f32| ((y - whole.top()) / height).max(0.0) as usize;
    let seen = line_at(ui.clip_rect().top())..(line_at(ui.clip_rect().bottom()) + 1).min(lines.len());
    for (i, line) in lines.iter().enumerate().take(seen.end).skip(seen.start) {
        let row = Rect::from_min_size(whole.min + Vec2::new(0.0, i as f32 * height), Vec2::new(width, height));
        let (fill, cells) = look(line, width - 10.0);
        ui.painter().rect_filled(row, 0.0, fill);
        let mut left = row.left() + 10.0;
        for (text, wide, side) in cells {
            let cell = Rect::from_min_size(egui::pos2(left, row.top()), Vec2::new((wide - 12.0).max(0.0), height));
            let layout = if side == Align::Max { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
            ui.scope_builder(UiBuilder::new().max_rect(cell).layout(layout), |ui| ui.add(Label::new(text).truncate()));
            left += wide;
        }
    }
}

/// Every successful theft, the latest first, with a line for each day.
pub fn stolen_goods(ui: &mut Ui, thefts: &[Theft]) {
    if thefts.is_empty() {
        note(ui, "还没有偷成的。偷到菜以后，时间、谁家和偷到了什么都会记在这里。");
        return;
    }
    enum Line<'a> {
        Day(String, String),
        Thefts(&'a [Theft], bool),
    }
    let mut list = Vec::with_capacity(thefts.len());
    for day in thefts.chunk_by(|a, b| a.day == b.day).rev() {
        list.push(Line::Day(thefts::day_name(day[0].day, now() as i64), thefts::total(day)));
        // Several plots of the same neighbor at once are one line.
        let together = |a: &Theft, b: &Theft| (&a.time, &a.from, &a.crop) == (&b.time, &b.from, &b.crop);
        list.extend(day.chunk_by(together).rev().enumerate().map(|(i, thefts)| Line::Thefts(thefts, i % 2 == 0)));
    }

    note(ui, &format!("一共偷成 {}。被咬和没偷到的不算", thefts::total(thefts)));
    ui.add_space(4.0);
    lines(ui, &list, |line, width| match line {
        Line::Day(day, total) => {
            let total = RichText::new(say(total)).size(SMALL).color(MUTED);
            (SURFACE, vec![(RichText::new(say(day)).font(bold(BODY)), 100.0, Align::Min), (total, width - 100.0, Align::Min)])
        }
        Line::Thefts(thefts, shaded) => {
            let (theft, count) = (&thefts[0], thefts.iter().map(|t| t.count).sum::<i64>());
            let plots = if thefts.len() > 1 { format!("{} 块地", thefts.len()) } else { String::new() };
            let cells = vec![
                (RichText::new(&theft.time).color(MUTED), 60.0, Align::Min),
                (RichText::new(say(&format!("{} ×{count}", theft.crop))), 130.0, Align::Min),
                (RichText::new(say(&plots)).color(MUTED), 70.0, Align::Min),
                (RichText::new(&theft.from), width - 260.0, Align::Min),
            ];
            (if *shaded { SHADE } else { SURFACE }, cells)
        }
    });
}

/// The time and the text of an entry in the log, and its day.
fn read_entry(entry: &str) -> (thefts::Day, String, &str) {
    let (at, text) = entry.split_once('|').unwrap_or(("0", entry));
    let (day, time) = thefts::local(at.parse().unwrap_or(0));
    (day, time, text)
}

fn entry_color(text: &str) -> Color32 {
    if text.starts_with("出错") { ALARM } else { INK }
}

/// What the app did, the latest first, with a line where the day changes.
pub fn activity(ui: &mut Ui, shared: &Shared) {
    ui.spacing_mut().item_spacing.y = 5.0;
    let mut shown = thefts::local(now() as i64).0;
    for entry in &shared.log {
        let (day, time, text) = read_entry(entry);
        if day != shown {
            shown = day;
            ui.label(RichText::new(say(&thefts::day_name(day, now() as i64))).font(bold(SMALL)));
        }
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(CLOCK_WIDTH, 18.0), Layout::left_to_right(Align::Min), |ui| {
                ui.set_min_width(CLOCK_WIDTH);
                ui.label(RichText::new(time).size(SMALL).color(MUTED));
            });
            paragraph(ui, text, regular(SMALL), entry_color(text));
        });
    }
}

/// Only the latest entry, for windows without room for the list.
pub fn latest(ui: &mut Ui, shared: &Shared) {
    let Some((_, time, text)) = shared.log.front().map(|entry| read_entry(entry)) else { return };
    ui.horizontal(|ui| {
        ui.label(RichText::new(time).size(SMALL).color(MUTED));
        ui.add(Label::new(RichText::new(say(text)).size(SMALL).color(entry_color(text))).truncate());
    });
}

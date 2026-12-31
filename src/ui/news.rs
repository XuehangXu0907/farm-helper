//! The page about updates of the game: what is different since each of them, and what the author tells about it.

use super::parts::{note, one_line, paragraph, quote};
use crate::bot::now;
use crate::changes::some;
use crate::lang::{language, say, Language};
use crate::news::{Known, Notice, Update};
use crate::thefts::{day_name, local};
use crate::theme::{bold, regular, *};
use eframe::egui::{CollapsingHeader, Frame, Margin, RichText, Ui};
use std::hash::Hash;

const NAMES: usize = 40; // New words in the list. Those that most texts speak of come first
const TEXTS: usize = 12; // New sentences that are not folded away
const FEW: usize = 5; // New words that say what an update is about

/// What the player should know first about everything that is new.
pub fn headlines(known: &Known) -> Vec<String> {
    let notice = known.notices.iter().find(|notice| !notice.read).map(|notice| say(&format!("公告：{}", notice.title)));
    let update = known.updates.iter().find(|update| !update.read).map(gist);
    notice.into_iter().chain(update).collect()
}

/// What matters most about an update.
fn gist(update: &Update) -> String {
    let page = &update.page;
    match (&page.names[..], &update.rules[..]) {
        ([], [rule, ..]) => say(rule),
        // Whole sentences are only there in the language of the game.
        ([], []) => page.texts.first().map(|(text, _)| text.clone()).unwrap_or_default(),
        (names, _) => say(&format!("新出现：{}", some(names, FEW))),
    }
}

/// An update in one line.
pub fn title_of_update(update: &Update) -> String {
    format!("{}   {}", moment(update.at), gist(update))
}

pub fn title_of_notice(notice: &Notice) -> String {
    format!("{}   {}", moment(notice.at), notice.title)
}

fn moment(at: i64) -> String {
    let (day, time) = local(at);
    say(&format!("{} {time}", day_name(day, now() as i64)))
}

/// What is different since the latest update, and since those before it.
pub fn changes(ui: &mut Ui, known: &Known) {
    note(ui, "游戏一更新，应用就拿规则和网页上的文字跟更新前比，列出不一样的。它每 10 分钟看一次，等更新停了 10 分钟再比。只改了画面，或者没写出来的，这里看不到。");
    let updated = moment(known.updated);
    let state = match known.updates.first() {
        _ if known.updated == 0 => "还没看过游戏的网页。".into(),
        None => format!("最近一次更新：{updated}。从那以后还没有能列出来的改动。"),
        Some(last) if last.at < known.updated => format!("最近一次更新：{updated}，没看出改了什么。"),
        _ => String::new(),
    };
    for (text, color) in [(state, INK), (known.trouble.clone(), ALARM)] {
        if !text.is_empty() {
            ui.add_space(4.0);
            paragraph(ui, &if color == ALARM { format!("上次没看成：{text}") } else { text }, regular(BODY), color);
        }
    }
    for (i, update) in known.updates.iter().enumerate() {
        entry(ui, i == 0, update.at, &moment(update.at), &title_of_update(update), |ui| differences(ui, update));
    }
}

/// What the author told all players, the latest first.
pub fn notices(ui: &mut Ui, known: &Known) {
    if known.notices.is_empty() {
        note(ui, "还没读到公告。");
        return;
    }
    if language() != Language::Chinese {
        note(ui, "公告和游戏里的句子是原文，没有翻译。");
    }
    for (i, notice) in known.notices.iter().enumerate() {
        entry(ui, i == 0, notice.at, &notice.title, &title_of_notice(notice), |ui| {
            if i == 0 {
                note(ui, &moment(notice.at));
            }
            for line in &notice.lines {
                if line.is_empty() {
                    ui.add_space(6.0);
                } else {
                    quote(ui, line, regular(BODY), INK);
                }
            }
        });
    }
}

/// The latest entry stands there with its title, and the older ones are folded away behind theirs.
fn entry(ui: &mut Ui, latest: bool, id: i64, title: &str, folded: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(if latest { 10.0 } else { 4.0 });
    if latest {
        quote(ui, title, bold(BODY), INK);
        add(ui);
        ui.add_space(6.0);
    } else {
        fold(ui, id, folded, add);
    }
}

fn fold(ui: &mut Ui, id: impl Hash, title: &str, add: impl FnOnce(&mut Ui)) {
    // Such a title does not go on in a second line, and nothing cuts it off by itself.
    let room = ui.available_width() - ui.spacing().indent - 8.0;
    let fits = |text: &str| one_line(ui, text, regular(BODY)) <= room;
    let mut title = title.to_owned();
    if !fits(&title) {
        while title.pop().is_some() && !fits(&format!("{title}…")) {}
        title.push('…');
    }
    CollapsingHeader::new(RichText::new(title).color(MUTED)).id_salt(id).show_unindented(ui, add);
}

fn differences(ui: &mut Ui, update: &Update) {
    let page = &update.page;
    if !update.rules.is_empty() {
        note(ui, "规则");
        update.rules.iter().for_each(|rule| paragraph(ui, rule, regular(BODY), INK));
    }
    if !page.names.is_empty() {
        note(ui, "新出现的词");
        paragraph(ui, &some(&page.names, NAMES), regular(BODY), INK);
    }
    if !page.texts.is_empty() {
        note(ui, "新的句子");
        let (first, others) = page.texts.split_at(page.texts.len().min(TEXTS));
        sentences(ui, first);
        if !others.is_empty() {
            fold(ui, ("texts", update.at), &say(&format!("另外 {} 句", others.len())), |ui| sentences(ui, others));
        }
    }
    if page.more > 0 {
        note(ui, &format!("还有 {} 处没有列出来。", page.more));
    }
}

/// Sentences of the game, each with the one that it replaced.
fn sentences(ui: &mut Ui, texts: &[(String, String)]) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, (text, before)) in texts.iter().enumerate() {
            Frame::new().fill(if i % 2 == 0 { SHADE } else { SURFACE }).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                quote(ui, text, regular(BODY), INK);
                if !before.is_empty() {
                    let gap = if language() == Language::Chinese { "" } else { " " };
                    quote(ui, &format!("{}{gap}{before}", say("原来：")), regular(SMALL), MUTED);
                }
            });
        }
    });
    ui.add_space(4.0);
}

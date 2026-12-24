//! Which version runs, what is known about a newer one, and what the player can do about it.

use super::parts::{heading, paragraph, switch};
use crate::bot::now;
use crate::lang::say;
use crate::theme::{regular, *};
use crate::thefts::{day_name, local};
use crate::update::{Stage, Updates, RELEASES, VERSION};
use eframe::egui::{self, Ui};

/// Returns an error when a setting could not be saved.
pub fn show(ui: &mut Ui, updates: &Updates) -> Result<(), String> {
    let (stage, mut auto, hurry) = (updates.stage(), updates.is_auto(), updates.in_a_hurry());
    heading(ui, &format!("版本 {VERSION}"));
    paragraph(ui, &words(&stage, auto, hurry), regular(BODY), if matches!(stage, Stage::Failed(_)) { ALARM } else { INK });
    let mut saved = Ok(());
    if switch(ui, &mut auto, "自动更新", "有新版就自己下载，在不打扰你的时候换上。农场会先做完手上的事") {
        saved = updates.set_auto(auto);
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        match &stage {
            Stage::Latest(_) | Stage::Failed(_) if ui.button(say("检查更新")).clicked() => updates.look(),
            Stage::Found(release) if ui.button(say(&format!("更新到 {}", release.version))).clicked() => updates.take(),
            Stage::Ready(_) if !hurry && ui.button(say("现在换上")).clicked() => updates.take(),
            _ => {}
        }
        if ui.button(say("更新说明")).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(RELEASES));
        }
    });
    saved
}

fn words(stage: &Stage, auto: bool, hurry: bool) -> String {
    match stage {
        Stage::Latest(None) => "还没检查过有没有新版。".into(),
        Stage::Latest(Some(at)) => {
            let (day, time) = local(*at);
            format!("{} {time} 看过，这是最新版。", day_name(day, now() as i64))
        }
        Stage::Looking => "正在检查…".into(),
        Stage::Found(release) => format!("有新版 {}。", release.version),
        Stage::Loading(release) => format!("正在下载 {}…", release.version),
        Stage::Ready(release) if hurry => format!("农场做完手上的事，就换上 {}。", release.version),
        Stage::Ready(release) if auto => {
            format!("{} 已经下载好。窗口收进托盘后，或者你 5 分钟没碰电脑时，就换上。", release.version)
        }
        Stage::Ready(release) => format!("{} 已经下载好。", release.version),
        Stage::TakenOver => "正在换上新版。".into(),
        Stage::Failed(why) => why.clone(),
    }
}

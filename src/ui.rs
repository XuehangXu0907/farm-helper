//! The window: a picture of the whole farm, and a page with switches and buttons for each part of it.

mod accounts;
mod news;
mod parts;
mod scene;
#[cfg(test)]
mod tests;
mod version;

use crate::autos::{self, Auto};
use crate::autostart::Autostart;
use crate::bot::{self, lock, now, Config, Shared, State};
use crate::home;
use crate::income;
use crate::lang::{self, say, Language, APP};
use crate::menu::{self, grouped, minutes_text, Fold, Request, Row};
use crate::start::Start;
use crate::thefts;
use crate::theme::{bold, regular, *};
use crate::tray::{self, Tray};
use crate::treasure::prize;
use crate::update::{Moment, Updates};
use crate::window;
use eframe::egui::{
    self, Align, Align2, Button, Color32, Frame, Galley, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo, WidgetType,
};
use accounts::Shown;
use parts::*;
use serde_json::Value;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CONFIRM_TIME: Duration = Duration::from_secs(5); // For the second click on a button that spends something
/// Raptor eggs make omelets from this level on. A little later, other animals are as good.
const RAPTOR_LEVELS: std::ops::Range<i64> = 9..11;

const EDGE: i8 = 18; // Space at the left and right of the header, the pages and the activity
const LIST_WIDTH: f32 = 148.0; // The list of pages, unless a title needs more
const ACTIVITY_WIDTH: f32 = 340.0;
const LEAST_PART: f32 = 440.0; // Two parts stand beside each other where both get this much
const LEAST_SWITCHES: f32 = 320.0; // The same for the page with all switches
/// From this width on, the list of what the app did gets its own column.
const WIDE_WINDOW: f32 = LIST_WIDTH + ACTIVITY_WIDTH + 2.0 * EDGE as f32 + 2.0 * LEAST_PART + GUTTER;

const OVERVIEW: &str = "总览";
const SWITCHES: &str = "全部开关";
const SETTINGS: &str = "设置";
const NEIGHBORS: &str = "邻居";
const THEFTS: &str = "偷菜记录"; // The game does not keep these, so the window lists them itself
const BALANCE: &str = "总账";
const EARNINGS: &str = "赚在哪里";
const SPENDING: &str = "花在哪里";
const AMOUNTS: &str = "每一笔";
const NEWS: &str = "游戏更新";
const CHANGES: &str = "改了什么";
const NOTICES: &str = "公告";

/// A part of the farm, with the switches for what the app can do there on its own.
struct Part(&'static str, &'static [Auto]);

/// The pages between the overview and the settings, each with the parts in its left and right column.
const PAGES: [(&str, [&[Part]; 2]); 13] = {
    use Auto::*;
    [
        (
            "菜地",
            [
                &[Part("菜地", &[Harvest, Plant, Water, Fertilize, BuyFertilizer, PlantForOrders, BuyPlots])],
                &[Part("采集和打扫", &[Gather, Bugs]), Part(menu::CROPS, &[])],
            ],
        ),
        ("牧场", [&[Part("牧场", &[Animals, Treats, BuyAnimals, SwapAnimals, Breed])], &[Part("宠物", &[Pets])]]),
        ("加工坊", [&[Part("加工坊", &[Goods, Crafts])], &[Part("配方", &[])]]),
        ("订单", [&[Part("订单", &[Orders, SkipOrders])], &[Part("货船和公会", &[Club])]]),
        ("买卖", [&[Part("仓库", &[Sell])], &[Part("求购和摆摊", &[Market, SellWanted, Stall]), Part("商店", &[])]]),
        ("钓鱼", [&[Part("钓鱼", &[Fish, LandBigFish, Contest, SeaContest])], &[Part("鱼饵", &[])]]),
        ("矿洞和潜水", [&[Part("矿洞", &[Mine, MineFood])], &[Part("潜水", &[Dive]), Part("挖宝", &[Treasure, Maps])]]),
        (menu::RIFT, [&[Part(menu::RIFT, &[Wild, WildHeroes]), Part("徽记商店", &[])], &[Part("峡谷强化", &[])]]),
        ("城镇", [&[Part(menu::TOWNSFOLK, &[Towns])], &[Part(menu::ZAUN, &[])]]),
        ("邻居", [&[Part(NEIGHBORS, &[Steal, Help])], &[Part(menu::FRIENDS, &[Friends, Poop]), Part(THEFTS, &[])]]),
        ("奖励和升级", [&[Part("奖励", &[Rewards, Tasks, Donate])], &[Part("升级", &[Upgrade, Heroes, Gym])]]),
        ("收支", [&[Part(BALANCE, &[]), Part(EARNINGS, &[]), Part(SPENDING, &[])], &[Part(AMOUNTS, &[])]]),
        (NEWS, [&[Part(CHANGES, &[])], &[Part(NOTICES, &[])]]),
    ]
};

/// What the app leaves to the player on the page of the game, and why.
const ONLY_ON_THE_PAGE: [(&str, &str); 9] = [
    ("刮刮乐、赛跑下注", "拿金币碰运气，应用不代做"),
    ("留言、写信、漂流瓶、告示牌", "会发给别人看，要自己写"),
    ("按编号加好友", "要输对方的编号"),
    ("自己定价摆摊", "加价很难卖掉，应用只摆没别的用处的东西"),
    ("英雄换装、皮肤、布置农场", "要看着画面挑"),
    ("拔菜、种树砍树、加急加工", "用得少，做了不能反悔"),
    ("重置峡谷强化，换峡谷的称号和头饰", "重置会退掉全部强化，称号和头饰只是好看"),
    ("给城镇捐货捐钱、猜拳、喝特调", "捐的收不回来，猜拳是碰运气，特调不够本"),
    ("下地沟", "还没盖好，应用也还不会"),
];

/// What the player wants to do with the list of farms.
enum Wish {
    Show(usize),
    Add,
    Remove,
}

/// What the window shows about a farm while another one is open.
struct Tab {
    name: String,
    link: String,
    level: i64,
    gold: i64,
    failed: bool,
}

pub struct App {
    farms: Vec<FarmView>,
    current: usize,
    size: window::Memory,
    updates: Updates,
    autostart: Autostart,
    /// Kept so the icon goes away with the window.
    tray: Option<Tray>,
    /// Nobody asked to see the window, so it goes into the tray once it is there.
    into_tray: bool,
}

struct FarmView {
    page: &'static str,
    /// Which amounts of gold are listed.
    shown: Shown,
    confirm: Confirm,
    state: State,
    wake: Sender<()>,
    link: String,
    editing_link: bool,
    /// Another tab already has the link that was entered.
    link_taken: bool,
    /// The button to remove this farm waits for its second click.
    removing: Option<Instant>,
    save_error: Option<String>,
}

fn banner(ctx: &egui::Context, id: &str, fill: Color32, add: impl FnOnce(&mut Ui)) {
    let frame = Frame::new().fill(fill).inner_margin(Margin::symmetric(EDGE, 10));
    egui::TopBottomPanel::top(id.to_owned()).frame(frame).show_separator_line(false).show(ctx, |ui| {
        ui.visuals_mut().override_text_color = Some(Color32::WHITE);
        add(ui);
    });
}

/// The one thing to do about a banner, at its right end. Returns true when it was clicked.
fn banner_button(ui: &mut Ui, label: &str) -> bool {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let button = Button::new(RichText::new(say(label)).font(bold(BODY)).color(INK));
        ui.add(button.fill(GOLD).stroke(Stroke::new(2.0_f32, BARK))).clicked()
    })
    .inner
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.go_into_tray(ctx);
        self.make_way();
        close_to_tray(ctx, tray::keeps_running());
        // The hidden window needs no frames, and asking for one would keep eframe busy.
        if !tray::is_hidden() {
            ctx.request_repaint_after(Duration::from_secs(1));
            self.size.follow(ctx);
            self.draw(ctx);
        }
    }
}

/// The close button only minimizes, which hides the window in the tray. Quitting is in the menu of the icon there.
fn close_to_tray(ctx: &egui::Context, keep: bool) {
    if keep && ctx.input(|i| i.viewport().close_requested()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
}

impl App {
    fn draw(&mut self, ctx: &egui::Context) {
        let tabs: Vec<Tab> = self.farms.iter().map(FarmView::tab).collect();
        match self.farms[self.current].show(ctx, &tabs, self.current, &self.updates, &self.autostart) {
            Some(Wish::Show(farm)) => {
                // The other farm opens at the same page, so both are easy to compare.
                (self.farms[farm].page, self.farms[farm].shown) = (self.farms[self.current].page, self.farms[self.current].shown);
                self.current = farm;
            }
            Some(Wish::Add) => self.add(),
            Some(Wish::Remove) => self.remove(),
            None => {}
        }
    }

    pub fn new(farms: Vec<(State, Sender<()>)>, size: window::Memory, updates: Updates, autostart: Autostart, tray: Option<Tray>, into_tray: bool) -> Self {
        let farms = farms.into_iter().map(|(state, wake)| FarmView::new(state, wake)).collect();
        Self { farms, current: 0, size, updates, autostart, tray, into_tray }
    }

    /// Hides the window that nobody asked to see. eframe shows it with its first frame, and would give it the keyboard if it was
    /// hidden by then.
    fn go_into_tray(&mut self, ctx: &egui::Context) {
        if self.into_tray && ctx.cumulative_frame_nr() == 0 {
            ctx.request_repaint();
        } else if std::mem::take(&mut self.into_tray) {
            self.tray.iter().for_each(Tray::hide);
        }
    }

    /// Lets a new version take the place of this one, once no farm is in the middle of something.
    fn make_way(&mut self) {
        self.tell_about_update();
        let hidden = tray::is_hidden();
        // A battle that goes on is played to its end, like a contest.
        let is_away = |shared: &Shared| !shared.contest.is_empty() || shared.battle.is_some();
        let away = || self.farms.iter().any(|farm| is_away(&lock(&farm.state)));
        let due = self.updates.due(|| Moment::now(hidden, away()));
        let start = || Start { tray: hidden, took_over: true, failed: None, place: tray::place() };
        if self.all_rest(due) && due && self.updates.take_over(start()) {
            tray::quit();
        }
    }

    /// Battles take long, so none begins while a new version waits for the right moment.
    fn tell_about_update(&self) {
        let waits = self.updates.waits();
        self.farms.iter().for_each(|farm| lock(&farm.state).update_waits = waits);
    }

    /// Tells every farm whether a new version wants to take over. Returns true once all of them are at rest.
    fn all_rest(&self, leaving: bool) -> bool {
        let rests = |farm: &FarmView| {
            let mut state = lock(&farm.state);
            let known = std::mem::replace(&mut state.leaving, leaving) == leaving;
            let resting = state.resting;
            drop(state);
            if known && (resting || !leaving) {
                return resting;
            }
            // Only a worker that broke cannot be woken, and that one does nothing any more.
            farm.wake.send(()).is_err()
        };
        // All of them have to hear about it, so this does not stop at the first one.
        self.farms.iter().filter(|farm| rests(farm)).count() == self.farms.len()
    }

    /// Opens a tab for one more farm, with the switches of the current one. It is saved with its link.
    fn add(&mut self) {
        if let Some(empty) = self.farms.iter().position(|f| lock(&f.state).config.farm_url.is_empty()) {
            self.current = empty;
            return;
        }
        let used: Vec<usize> = self.farms.iter().map(|f| lock(&f.state).slot).collect();
        let Some(slot) = bot::free_slot(&used) else { return };
        let (mut config, news) = {
            let shared = lock(&self.farms[self.current].state);
            (shared.config.clone(), shared.news.clone())
        };
        config.farm_url.clear();
        config.never_steal.clear();
        config.asked.clear();
        config.not_friends.clear();
        config.chosen = None;
        let (state, wake) = bot::start(slot, Ok(config), Start::default().hello(), news);
        self.farms.push(FarmView::new(state, wake));
        self.current = self.farms.len() - 1;
    }

    fn remove(&mut self) {
        // While this holds the state, the worker cannot save the settings once more.
        let forgotten = {
            let shared = lock(&self.farms[self.current].state);
            bot::forget_farm(shared.slot)
        };
        if let Err(error) = forgotten {
            self.farms[self.current].save_error = Some(error);
            return;
        }
        // Dropping its sender stops the worker after what it is doing now.
        self.farms.remove(self.current);
        self.current = self.current.saturating_sub(1);
    }
}

/// The farms, each on a sign with its level and gold, and what the app is doing. Returns what was clicked.
fn top_bar(ctx: &egui::Context, tabs: &[Tab], current: usize, shared: &Shared) -> Option<Wish> {
    let mut wish = None;
    let frame = Frame::new().fill(WOOD).inner_margin(Margin::symmetric(EDGE, 8));
    egui::TopBottomPanel::top("farms").frame(frame).show_separator_line(false).show(ctx, |ui| {
        let doing = if shared.status.starts_with("出错") { "稍后重试" } else { &shared.status };
        let doing = ui.painter().layout_no_wrap(say(doing), regular(BODY), Color32::WHITE);
        let away = if shared.contest.is_empty() { battle(shared).unwrap_or_default() } else { shared.contest.clone() };
        let contest = ui.painter().layout_no_wrap(say(&away), regular(SMALL), GOLD);
        ui.horizontal_top(|ui| {
            let width = doing.size().x.max(contest.size().x);
            let room = ui.available_width() - width - 20.0;
            ui.allocate_ui_with_layout(Vec2::new(room, 0.0), Layout::left_to_right(Align::Min).with_main_wrap(true), |ui| {
                ui.set_min_width(room);
                for (farm, tab) in tabs.iter().enumerate() {
                    if sign(ui, tab, farm == current) {
                        wish = Some(Wish::Show(farm));
                    }
                }
                if tabs.len() < bot::MAX_FARMS {
                    let add = say("+ 加农场");
                    let width = one_line(ui, &add, regular(BODY)) + 2.0 * ui.spacing().button_padding.x;
                    ui.allocate_ui_with_layout(Vec2::new(width, SIGN_HEIGHT), Layout::left_to_right(Align::Center), |ui| {
                        let add = Button::new(RichText::new(add).color(Color32::WHITE));
                        if ui.add(add.fill(Color32::TRANSPARENT).stroke(Stroke::NONE)).clicked() {
                            wish = Some(Wish::Add);
                        }
                    });
                }
            });
            let corner = egui::pos2(ui.max_rect().right() - width, ui.max_rect().top());
            two_lines(ui.painter(), Rect::from_min_size(corner, Vec2::new(width, SIGN_HEIGHT)), Align::Max, [doing, contest]);
        });
    });
    wish
}

const SIGN_HEIGHT: f32 = 46.0;

/// Draws lines at the left or right of a place, and leaves out the empty ones.
fn two_lines(painter: &egui::Painter, place: Rect, side: Align, lines: [Arc<Galley>; 2]) {
    let lines = lines.into_iter().filter(|line| !line.text().is_empty());
    let mut top = place.center().y - lines.clone().map(|line| line.size().y).sum::<f32>() / 2.0;
    for line in lines {
        let size = line.size();
        let left = if side == Align::Max { place.right() - size.x } else { place.left() };
        painter.galley(egui::pos2(left, top), line, Color32::WHITE);
        top += size.y;
    }
}

/// One farm in the bar at the top. Returns true when it was clicked.
fn sign(ui: &mut Ui, tab: &Tab, open: bool) -> bool {
    let (ink, small) = if open { (INK, INK) } else { (Color32::WHITE, GOLD) };
    let state = match tab {
        Tab { failed: true, .. } => "出错了，稍后重试".to_owned(),
        Tab { level: 0, .. } => String::new(),
        _ => format!("{} 级   {} 金币", tab.level, grouped(tab.gold)),
    };
    let state = say(&state);
    let name = ui.painter().layout_no_wrap(tab.name.clone(), bold(BODY), ink);
    let below = ui.painter().layout_no_wrap(state.clone(), regular(SMALL), small);
    let width = name.size().x.max(below.size().x) + 24.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, SIGN_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), open, format!("{} {state}", tab.name)));
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, if open { SURFACE } else if response.hovered() { SOIL } else { SOIL_DARK });
    if response.has_focus() {
        painter.rect_stroke(rect, 0.0, Stroke::new(2.0_f32, GOLD), StrokeKind::Inside);
    }
    two_lines(painter, rect.shrink2(Vec2::new(12.0, 0.0)), Align::Min, [name, below]);
    response.clicked()
}

/// Tells the player once that better animals are possible. Selling the old ones is their decision.
fn raptor_notice(ctx: &egui::Context, shared: &mut Shared) -> bool {
    if shared.config.swap_animals || shared.config.raptor_notice_read || !RAPTOR_LEVELS.contains(&shared.level) {
        return false;
    }
    let mut read = false;
    banner(ctx, "raptors", LEAF, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(say("可以换锋喙鸟了")).font(bold(TITLE)));
            read = banner_button(ui, "知道了");
        });
        let why = "它的蛋能做鸟蛋饼，每栏大约多赚六成。打开“牧场”里的“换更好的动物”，应用就会换。";
        paragraph(ui, why, regular(BODY), Color32::WHITE);
    });
    shared.config.raptor_notice_read = read;
    read
}

/// Tells that the game is not the same any more, until the player had a look. Returns true when they want to.
fn news_notice(ctx: &egui::Context, shared: &Shared) -> bool {
    let headlines = news::headlines(&shared.news.lock());
    let mut open = false;
    if !headlines.is_empty() {
        banner(ctx, "news", LEAF, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(say("游戏更新了")).font(bold(TITLE)));
                open = banner_button(ui, "看看");
            });
            headlines.iter().for_each(|line| quote(ui, line, regular(BODY), Color32::WHITE));
        });
    }
    open
}

/// How wide the list of pages is, so that each title fits beside the number of things to do there.
fn list_width(ctx: &egui::Context) -> f32 {
    let width = |title: &str| ctx.fonts(|fonts| fonts.layout_no_wrap(say(title), bold(BODY), INK).size().x);
    let titles = PAGES.iter().map(|(title, _)| *title).chain([OVERVIEW, SWITCHES, SETTINGS]);
    titles.fold(LIST_WIDTH, |most, title| most.max(width(title) + 56.0))
}

/// One entry in the list of pages, with the number of things to do there. Returns true when it was clicked.
fn entry(ui: &mut Ui, selected: bool, title: &str, count: usize) -> bool {
    let title = &say(title);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), selected, title));
    let painter = ui.painter();
    if selected || response.hovered() {
        painter.rect_filled(rect, 0.0, if selected { GRASS } else { SURFACE });
    }
    if response.has_focus() {
        painter.rect_stroke(rect, 0.0, Stroke::new(2.0_f32, WATER), StrokeKind::Inside);
    }
    let font = if selected { bold(BODY) } else { regular(BODY) };
    painter.text(rect.left_center() + Vec2::new(EDGE as f32, 0.0), Align2::LEFT_CENTER, title, font, INK);
    if count > 0 {
        let badge = Rect::from_center_size(rect.right_center() - Vec2::new(19.0, 0.0), Vec2::new(22.0, 19.0));
        painter.rect_filled(badge, 0.0, GOLD);
        painter.text(badge.center(), Align2::CENTER_CENTER, count.to_string(), bold(SMALL), INK);
    }
    response.clicked()
}

/// A row that only tells something.
fn fact(name: &str, detail: impl Into<String>) -> Row {
    Row { name: name.into(), of_player: false, detail: detail.into(), choices: vec![], fold: Fold::Never }
}

/// The battle that the app fights now.
fn battle(shared: &Shared) -> Option<String> {
    let (battle, since) = shared.battle.as_ref()?;
    Some(format!("正在{battle}，已经 {}", minutes_text((now() as i64 - since) / 60)))
}

/// What is left of today, from all over the farm.
fn today(shared: &Shared) -> Vec<Row> {
    let find = |title: &str, name: Option<&str>| {
        let section = shared.menu.iter().find(|s| s.title == title)?;
        section.rows.iter().find(|r| name.is_none_or(|name| r.name == name)).filter(|r| !r.detail.is_empty())
    };
    let detail = |row: &Row| row.detail.clone();
    let stolen = thefts::of_today(&shared.thefts, now() as i64);
    let mut steal = if stolen.is_empty() { "还没偷成".to_owned() } else { format!("偷成 {}", thefts::total(stolen)) };
    if let Some((neighbor, at)) = next_theft(shared) {
        steal += &format!("，{}后去偷 {}", minutes_text(minutes_until(at).max(1)), neighbor.label);
    }
    let [came, paid, _] = income::balance(&shared.incomes, &shared.costs, shared.count, now() as i64);
    let [came, paid] = [came, paid].map(|line| grouped(line.today.unwrap_or(0)));
    let facts = [
        ("收支", Some(format!("赚了 {came} 金币，花了 {paid} 金币"))),
        ("每分钟赚", Some(shared.income.clone()).filter(|income| !income.is_empty())),
        ("订单额度", Some(shared.limit.clone()).filter(|limit| !limit.is_empty())),
        ("偷菜", Some(steal)),
        ("钓鱼", Some(format!("还剩 {} 竿", shared.casts_left))),
        // The rest of it is on its own page.
        ("矿洞", find("矿洞", None).map(|row| format!("{} {}", row.name, row.detail.split('。').next().unwrap_or("")))),
        ("潜水", find("潜水", None).map(detail)),
        (menu::RIFT, battle(shared).or_else(|| find(menu::RIFT, None).map(detail))),
        ("帮邻居", find(NEIGHBORS, None).map(detail)),
        (menu::SHIP, find("货船和公会", Some(menu::SHIP)).map(detail)),
    ];
    let known = facts.into_iter().filter_map(|(name, detail)| Some((name, detail?)));
    known.map(|(name, detail)| fact(name, detail)).collect()
}

/// What the app itself knows about a part.
fn facts(title: &str, shared: &Shared) -> Vec<Row> {
    match title {
        "钓鱼" => {
            let mut rows = vec![fact("今天", format!("还剩 {} 竿，启动后钓到 {} 条", shared.casts_left, shared.fish_caught))];
            if shared.contest.starts_with("大赛") {
                rows.push(fact("大赛", shared.contest.clone()));
            }
            rows
        }
        "挖宝" => treasure_facts(shared),
        menu::RIFT => battle(shared).map(|battle| fact("现在", battle)).into_iter().collect(),
        "升级" if !shared.upgrades.is_empty() => vec![fact("现在", shared.upgrades.clone())],
        NEIGHBORS => vec![fact("启动后", format!("偷到 {} 个，被咬 {} 次", shared.stolen, shared.bitten))],
        _ => vec![],
    }
}

/// How the treasure contest goes or when the next one is, and how the last one went.
fn treasure_facts(shared: &Shared) -> Vec<Row> {
    let (contest, time) = (&shared.treasure, now() as i64);
    let [start, end] = ["start", "end"].map(|key| menu::number(&contest[key]));
    let result = |me: &Value| {
        let [rank, score] = ["rank", "score"].map(|key| menu::number(&me[key]));
        (rank > 0).then(|| format!("第 {rank} 名，{} 分{}", grouped(score), prize(me, &shared.catalog)))
    };
    let mut rows = vec![];
    if shared.contest.starts_with("挖宝") {
        rows.push(fact("这一场", shared.contest.clone()));
    } else if let Some(result) = result(&contest["me"]).filter(|_| (start..end).contains(&time)) {
        rows.push(fact("这一场", result));
    } else if end > time {
        let (day, clock) = thefts::local(start);
        rows.push(fact("下一场", format!("{} {clock}，{}", thefts::day_name(day, time), minutes_text((end - start) / 60))));
    }
    if let Some(result) = result(&contest["last"]["me"]) {
        rows.push(fact("上一场", result));
    }
    rows
}

/// How the gold per minute in the list of a part is counted.
fn explanation(title: &str, shared: &Shared) -> Option<String> {
    Some(match title {
        "订单" => format!(
            "平时每分钟：{}。每单的数只算还缺的货，已经有的按商店价扣掉。订单给的比平时多才做，赚得最多的排在上面，先做。每天能交的货有额度，占 1 点至少要多赚 1 金币才接。\
             今天轮不上的，要多赚 {:.1} 金币才留。占额度最多的最后交，可以超出一点。",
            shared.income, shared.wait_worth
        ),
        menu::CROPS => "算上季节、加成、浇水和施肥，扣掉种子和肥料钱。差不到一成时，自动会种快的那种：地空得快，好接订单。".into(),
        "牧场" => "每分钟的金币按季节、性格和好感算，扣掉饲料。买来的按四季平均，再扣掉买价。".into(),
        "潜水" => "一次约捞多少、装备多赚多少，是让应用在录下来的真实海底上潜几百次算出来的，任务奖金不算在内。".into(),
        menu::TOWNSFOLK => "委托给的钱比货值高才做，货值算上了占用的地和机器；缺的货先种先做，来得及才接。礼物按好感算：1 点至少值 8 金币，比礼物的价高才送，订单和机器要用的不送。".into(),
        menu::ZAUN => "房子由全服一起盖，应用不捐货也不捐钱。配方按每次的提示排除，最多 6 次能配出来，游戏给 7 次。管道算好了怎么转再交。每次检查只走一步。".into(),
        menu::RIFT => {
            let times = |level: &Value| format!("{} {} 倍", menu::text(&level["name"]), level["score"].as_f64().unwrap_or(1.0));
            let times = menu::list(&shared.catalog["wild"]["diff"]).map(times).collect::<Vec<_>>().join("、");
            format!("一局的分：每打倒一个敌人 1 分，每个首领 100 分，打败男爵再加 500 分，最后乘上难度：{times}。排行榜只看一周里最高的一局。")
        }
        "配方" => "成品的价减去原料的成本，再除以要的分钟数。仓库里有的原料按能卖的价算；缺的要先种、先做，成本和时间也算进去。价低的日子不卖，所以至少按平时的价算。".into(),
        _ => return None,
    })
}

/// The buttons that turn every switch. Returns true when one of them was pressed.
fn all_at_once(ui: &mut Ui, config: &mut Config) -> bool {
    ui.horizontal_wrapped(|ui| {
        let mut pressed = |some: bool, label: &str| ui.add_enabled(some, Button::new(say(label))).clicked();
        let on = pressed(Auto::ALL.iter().any(|auto| !auto.is_on(config)), "全部打开");
        let off = pressed(Auto::ALL.iter().any(|auto| auto.is_on(config)), "全部关掉");
        let back = autos::has_choice(config) && pressed(true, "恢复之前选的");
        if on || off {
            autos::turn_all(config, on);
        } else if back {
            autos::choose_again(config);
        }
        on || off || back
    })
    .inner
}

/// Every switch, grouped like the pages.
fn all_switches(ui: &mut Ui, shared: &mut Shared) -> bool {
    let Shared { config, crops, level, .. } = shared;
    let mut changed = all_at_once(ui, config);
    ui.add_space(12.0);
    columns(ui, 4, LEAST_SWITCHES, |columns| {
        for (page, parts) in PAGES.iter().filter(|(_, parts)| parts.iter().copied().flatten().any(|Part(_, autos)| !autos.is_empty())) {
            let shortest = columns.iter_mut().min_by(|a, b| a.min_rect().height().total_cmp(&b.min_rect().height()));
            let Some(ui) = shortest else { continue };
            heading(ui, page);
            for Part(_, autos) in parts.iter().copied().flatten() {
                changed |= switches(ui, autos, config, crops, *level);
            }
        }
    });
    changed
}

impl FarmView {
    fn new(state: State, wake: Sender<()>) -> Self {
        let link = lock(&state).config.farm_url.clone();
        Self { page: OVERVIEW, shown: Shown::All, confirm: None, state, wake, link, editing_link: false, link_taken: false, removing: None, save_error: None }
    }

    fn tab(&self) -> Tab {
        let shared = lock(&self.state);
        let name = match (shared.config.farm_url.is_empty(), shared.name.is_empty()) {
            (true, _) => say("新农场"),
            (false, true) => say(&format!("农场 {}", shared.slot + 1)),
            (false, false) => shared.name.clone(),
        };
        let failed = shared.status.starts_with("出错");
        Tab { name, link: shared.config.farm_url.clone(), level: shared.level, gold: shared.gold, failed }
    }

    fn show(&mut self, ctx: &egui::Context, tabs: &[Tab], current: usize, updates: &Updates, autostart: &Autostart) -> Option<Wish> {
        let state = self.state.clone();
        let mut guard = lock(&state);
        let shared = &mut *guard;
        let others: Vec<&str> =
            tabs.iter().enumerate().filter(|(i, t)| *i != current && !t.link.is_empty()).map(|(_, t)| t.link.as_str()).collect();
        if self.confirm.as_ref().is_some_and(|(_, at)| at.elapsed() > CONFIRM_TIME) {
            self.confirm = None;
        }

        let mut wish = top_bar(ctx, tabs, current, shared);
        self.banners(ctx, shared);
        let mut changed = raptor_notice(ctx, shared);
        if news_notice(ctx, shared) {
            self.open(NEWS, shared);
        }
        if shared.config.farm_url.is_empty() {
            egui::CentralPanel::default().show(ctx, |ui| {
                self.languages(ui);
                ui.add_space(24.0);
                ui.heading(say("粘贴你的农场链接就能开始"));
                changed |= self.link_form(ui, shared, &others);
                if !others.is_empty() {
                    ui.add_space(8.0);
                    note(ui, "开关先照抄刚才那个农场的，加好以后可以改。");
                    if ui.button(say("不加了")).clicked() {
                        wish = Some(Wish::Remove);
                    }
                }
            });
        } else {
            let list = list_width(ctx);
            self.list(ctx, shared, list);
            let wide = ctx.screen_rect().width() >= WIDE_WINDOW + list - LIST_WIDTH;
            // The rest of the edge at the right is the room for the scroll bar.
            let inside = Margin { left: EDGE, right: EDGE - SCROLL_ROOM as i8, top: 14, bottom: 8 };
            if wide {
                let panel = egui::SidePanel::right("activity").exact_width(ACTIVITY_WIDTH).resizable(false);
                panel.show_separator_line(false).frame(Frame::new().fill(SHADE).inner_margin(inside)).show(ctx, |ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() - SCROLL_ROOM);
                        heading(ui, "动态");
                    });
                    scroll(ui, "activity", |ui| activity(ui, shared));
                });
            } else {
                let frame = Frame::new().fill(SHADE).inner_margin(Margin::symmetric(EDGE, 5));
                let panel = egui::TopBottomPanel::bottom("latest").frame(frame).show_separator_line(false);
                panel.show(ctx, |ui| latest(ui, shared));
            }
            egui::CentralPanel::default().frame(Frame::new().fill(SURFACE).inner_margin(inside)).show(ctx, |ui| {
                scroll(ui, self.page, |ui| {
                    changed |= match PAGES.iter().find(|(page, _)| *page == self.page) {
                        Some((_, parts)) => self.parts(ui, shared, parts),
                        None if self.page == SWITCHES => all_switches(ui, shared),
                        None if self.page == SETTINGS => self.settings(ui, shared, &others, updates, autostart, &mut wish),
                        None => {
                            self.overview(ui, shared, wide);
                            false
                        }
                    };
                });
            });
        }

        if changed {
            self.save_error = bot::save_config(shared.slot, &shared.config).err();
            let _ = self.wake.send(());
        }
        wish
    }

    fn open(&mut self, page: &'static str, shared: &Shared) {
        self.page = page;
        if page == NEWS {
            shared.news.set_read();
        }
    }

    /// The list of pages at the left.
    fn list(&mut self, ctx: &egui::Context, shared: &Shared, width: f32) {
        let frame = Frame::new().fill(SHADE).inner_margin(Margin::symmetric(0, 10));
        let panel = egui::SidePanel::left("pages").exact_width(width).resizable(false);
        panel.show_separator_line(false).frame(frame).show(ctx, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let todo = |title: &str| {
                    let rows = shared.menu.iter().filter(|s| s.title == title).flat_map(|s| &s.rows);
                    rows.filter(|r| r.is_todo(&shared.config)).count()
                };
                let unread = shared.news.lock().unread();
                let mut open = |ui: &mut Ui, title: &'static str, count: usize| {
                    if entry(ui, self.page == title, title, count) {
                        self.open(title, shared);
                    }
                };
                open(ui, OVERVIEW, 0);
                open(ui, SWITCHES, 0);
                ui.add_space(12.0);
                for (page, parts) in &PAGES {
                    let todo = parts.iter().copied().flatten().map(|Part(title, _)| todo(title)).sum();
                    open(ui, page, if *page == NEWS { unread } else { todo });
                }
                ui.add_space(12.0);
                open(ui, SETTINGS, 0);
            });
        });
    }

    fn banners(&self, ctx: &egui::Context, shared: &Shared) {
        if let Some(problem) = shared.status.strip_prefix("出错：") {
            banner(ctx, "problem", ALARM, |ui| {
                paragraph(ui, &format!("上次检查没做完：{problem}"), regular(BODY), Color32::WHITE);
            });
        }
        if let Some(error) = &self.save_error {
            banner(ctx, "save-error", ALARM, |ui| {
                paragraph(ui, &format!("设置没有保存：{error}"), regular(BODY), Color32::WHITE);
            });
        }
        if shared.landing {
            banner(ctx, "landing", WATER, |ui| {
                ui.label(RichText::new(say("正在溜大鱼")).font(bold(TITLE)));
            });
        } else if shared.big_fish {
            banner(ctx, "big-fish", WATER, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(say("大鱼上钩了")).font(bold(TITLE)));
                    ui.label(say("去农场网页把它拉上来，之后会继续钓鱼。"));
                    if banner_button(ui, "打开农场网页") {
                        ctx.open_url(egui::OpenUrl::new_tab(&shared.config.farm_url));
                    }
                });
            });
        }
    }

    /// The first page: what the player has to do, the picture of the farm, the orders and the rest of the day.
    fn overview(&mut self, ui: &mut Ui, shared: &mut Shared, wide: bool) {
        if shared.plots.is_empty() {
            ui.heading(say("正在读取农场"));
            return;
        }
        let busy: Vec<&Request> = shared.requests.iter().collect();
        let todo: Vec<&Row> = shared.menu.iter().flat_map(|s| &s.rows).filter(|r| r.is_todo(&shared.config)).collect();
        let mut pressed = None;
        if !todo.is_empty() {
            heading(ui, "要你动手的");
            pressed = action_rows(ui, &todo, |choice| choice.is_todo(&shared.config), &busy, &mut self.confirm);
            ui.add_space(16.0);
        }
        scene::farm(ui, shared);
        ui.add_space(16.0);
        columns(ui, 2, LEAST_PART, |columns| {
            let last = columns.len() - 1;
            let orders = shared.menu.iter().filter(|s| s.title == "订单").flat_map(|s| &s.rows);
            let today = today(shared);
            for (column, title, rows) in [(0, "订单", orders.collect::<Vec<_>>()), (last, "今天", today.iter().collect())] {
                heading(&mut columns[column], title);
                action_rows(&mut columns[column], &rows, |_| false, &[], &mut None);
            }
        });
        if !wide {
            heading(ui, "动态");
            activity(ui, shared);
        }
        self.request(shared, pressed);
    }

    /// Hands a pressed button over to the worker.
    fn request(&self, shared: &mut Shared, pressed: Option<Request>) {
        if let Some(request) = pressed {
            shared.requests.push_back(request);
            let _ = self.wake.send(());
        }
    }

    /// A page with parts of the farm. Returns true when a setting changed.
    fn parts(&mut self, ui: &mut Ui, shared: &mut Shared, parts: &[&[Part]; 2]) -> bool {
        let mut changed = false;
        columns(ui, 2, LEAST_PART, |columns| {
            for (i, side) in parts.iter().enumerate() {
                let column = i.min(columns.len() - 1);
                for part in *side {
                    changed |= self.part(&mut columns[column], shared, part);
                }
            }
        });
        changed
    }

    fn part(&mut self, ui: &mut Ui, shared: &mut Shared, Part(title, autos): &Part) -> bool {
        heading(ui, title);
        match *title {
            THEFTS => stolen_goods(ui, &shared.thefts),
            BALANCE => accounts::balance(ui, shared),
            EARNINGS => accounts::earnings(ui, shared),
            SPENDING => accounts::spending(ui, shared),
            AMOUNTS => accounts::amounts(ui, shared, &mut self.shown),
            CHANGES => news::changes(ui, &shared.news.lock()),
            NOTICES => news::notices(ui, &shared.news.lock()),
            _ => return self.listed_part(ui, shared, title, autos),
        }
        false
    }

    /// Everything on a page except for what the window lists itself.
    fn listed_part(&mut self, ui: &mut Ui, shared: &mut Shared, title: &str, autos: &[Auto]) -> bool {
        let mut changed = false;
        if !autos.is_empty() {
            let Shared { config, crops, level, .. } = shared;
            changed = switches(ui, autos, config, crops, *level);
            ui.add_space(6.0);
        }
        let facts = facts(title, shared);
        let offers = shared.menu.iter().find(|s| s.title == title).map_or(&[][..], |s| &s.rows);
        // The buttons for a single neighbor stand in the list of neighbors.
        let (offers, single) = offers.split_at(if title == NEIGHBORS { offers.len().min(1) } else { offers.len() });
        let help: Vec<Request> = single.iter().flat_map(|r| &r.choices).filter_map(|c| c.request.clone()).collect();
        let rows: Vec<&Row> = facts.iter().chain(offers).collect();
        let busy: Vec<&Request> = shared.requests.iter().collect();
        let mut pressed = None;
        // Before the farm was read for the first time, nothing is known about it.
        if !shared.menu.is_empty() {
            // Lists with a column of their own have room for everything.
            let unfold = autos.is_empty() && title != "商店";
            pressed = part_rows(ui, title, &rows, unfold, &busy, &mut self.confirm);
        }
        let explained = match title {
            "潜水" => "一次约捞",
            menu::RIFT => " 分",
            menu::TOWNSFOLK => "金币",
            menu::ZAUN => "盖好",
            _ => "每分钟",
        };
        if let Some(how) = explanation(title, shared).filter(|_| rows.iter().any(|row| row.detail.contains(explained))) {
            ui.add_space(4.0);
            note(ui, &how);
        }
        if title == NEIGHBORS {
            ui.add_space(6.0);
            let (listed, asked) = neighbors(ui, shared, &help);
            changed |= listed;
            pressed = pressed.or(asked);
        }
        self.request(shared, pressed);
        changed
    }

    fn settings(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        others: &[&str],
        updates: &Updates,
        autostart: &Autostart,
        wish: &mut Option<Wish>,
    ) -> bool {
        let mut changed = false;
        columns(ui, 2, LEAST_PART, |columns| {
            let ui = &mut columns[0];
            heading(ui, "语言 · Language");
            self.languages(ui);
            heading(ui, "农场链接");
            if self.editing_link {
                changed |= self.link_form(ui, shared, others);
            } else if ui.button(say("更换农场链接")).clicked() {
                self.editing_link = true;
            }
            if !others.is_empty() {
                ui.add_space(4.0);
                let waiting = self.removing.map(|at| at.elapsed()).filter(|time| *time < CONFIRM_TIME);
                let label = if waiting.is_some() { "再点一次，从应用里移除" } else { "移除这个农场" };
                if ui.button(say(label)).clicked() {
                    match waiting {
                        Some(time) if time > CONFIRM_DELAY => *wish = Some(Wish::Remove),
                        Some(_) => {}
                        None => self.removing = Some(Instant::now()),
                    }
                }
                note(ui, "只从应用里移除，网页上的农场不变。");
            }
            heading(ui, "启动");
            let mut on = autostart.is_on();
            let what = "登录 Windows 后自己在托盘里跑起来，不弹窗口。农场按你选好的开关接着做";
            if switch(ui, &mut on, "开机自动启动", what) {
                self.save_error = autostart.set(on).err();
            }
            heading(ui, "设置和日志");
            note(ui, "农场链接、开关和日志都存在一个文件夹里，关机重启不影响。删了里面的文件，就要从头设置。");
            if ui.button(say("打开文件夹")).clicked() {
                let _ = home::show().spawn();
            }
            if let Err(error) = version::show(ui, updates) {
                self.save_error = Some(error);
            }

            let last = columns.len() - 1;
            let ui = &mut columns[last];
            heading(ui, "要在网页上做的");
            let rows = ONLY_ON_THE_PAGE.map(|(what, why)| fact(what, why));
            action_rows(ui, &rows.iter().collect::<Vec<_>>(), |_| true, &[], &mut None);
            ui.add_space(8.0);
            if ui.button(say("打开农场网页")).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(&shared.config.farm_url));
            }
        });
        changed
    }

    /// The languages of the window, each under its own name.
    fn languages(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for language in Language::ALL {
                let button = Button::new(language.name()).selected(language == lang::language());
                if ui.add(button).clicked() {
                    lang::choose(language);
                    self.save_error = lang::save(language).err();
                    load_fonts(ui.ctx());
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(say(APP)));
                    tray::rename();
                }
            }
        });
    }

    fn link_form(&mut self, ui: &mut Ui, shared: &mut Shared, others: &[&str]) -> bool {
        note(ui, "拿到这个链接的人都能操作你的农场，别发给别人。");
        // Hidden for the same reason.
        let field = ui.add(egui::TextEdit::singleline(&mut self.link).password(true).desired_width(280.0));
        self.link_taken &= !field.changed();
        let mut save = ui.button(say("保存链接")).clicked();
        if save {
            let link = self.link.trim().trim_end_matches('/').to_owned();
            // Two workers on one farm would get in each other's way.
            self.link_taken = others.contains(&link.as_str());
            save = !self.link_taken && !link.is_empty();
            if save {
                shared.config.farm_url = link;
                self.editing_link = false;
            }
        }
        if self.link_taken {
            ui.colored_label(ALARM, say("这个农场已经加过了"));
        }
        save
    }
}

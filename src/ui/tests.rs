//! Drives the window without a screen: it is clicked by the text that it shows.

use super::*;
use crate::autostart::tests::Computer;
use crate::bot::{Config, Crop, Neighbor, Plot};
use crate::costs;
use crate::home;
use crate::income;
use crate::lang::Language;
use crate::menu::Place;
use crate::theme;
use crate::thefts::Theft;
use crate::update::{Ask, Release, Stage, VERSION};
use egui::{Event, PointerButton, Pos2, Shape};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

const WIDTHS: [f32; 4] = [820.0, 1060.0, 1450.0, 1900.0];
/// The scale of the screen. Letters are a little wider at some of them.
const SCALES: [f32; 3] = [1.0, 1.25, 1.5];
/// What the list on the left opens.
const EVERY_PAGE: [&str; 13] =
    ["总览", "全部开关", "菜地", "牧场", "加工坊", "订单", "买卖", "钓鱼", "矿洞和潜水", "邻居", "奖励和升级", "收支", "设置"];
/// Each switch with the setting that it must change.
const SWITCHES: [(&str, &str); 42] = [
    ("收获", "harvest"), ("播种", "plant"), ("浇水", "water"), ("施肥", "fertilize"), ("买肥料", "buy_fertilizer"),
    ("先种订单缺的菜", "plant_for_orders"), ("开新地", "buy_plots"), ("采集和打扫", "gather"), ("抓虫", "bugs"),
    ("照看动物", "tend_animals"), ("喂零食", "treats"), ("买动物、扩栏位", "buy_animals"), ("换更好的动物", "swap_animals"),
    ("配种", "breed"), ("换宠物和训练", "pets"), ("机器空着就做", "make_goods"), ("做好了就收", "collect_crafts"),
    ("交订单、装货船", "deliver_orders"), ("换掉差的订单", "skip_orders"), ("买订单缺的货", "market"), ("摆摊", "stall"),
    ("卖给求购的人", "sell_wanted"), ("交公会订单", "club"),
    ("卖掉多余的", "sell_spare"), ("自动钓鱼", "fish"), ("溜大鱼", "land_big_fish"), ("钓鱼大赛", "contest"), ("海钓大赛", "sea_contest"),
    ("挖矿", "mine"),
    ("下矿前吃面包", "mine_food"), ("自动潜水", "dive"), ("挖宝大赛", "treasure"),
    ("偷菜", "steal"), ("帮邻居浇水", "help"), ("自动加好友", "friends"), ("给好友拉屎", "poop"),
    ("领奖励", "claim_rewards"), ("凑每日任务的货", "tasks"), ("捐给博物馆", "donate"), ("买升级", "upgrade"),
    ("解锁英雄", "heroes"), ("去健身房", "gym"),
];

struct Window {
    ctx: egui::Context,
    app: App,
    width: f32,
    scale: f32,
    /// What the window asked the system to do.
    commands: Vec<egui::ViewportCommand>,
}

type Texts = Vec<(String, Rect)>;
/// Stands behind a text that was cut off.
const CUT: char = '✂';

fn texts(shape: &Shape, found: &mut Texts) {
    match shape {
        Shape::Text(text) => {
            let cut = if text.galley.elided { CUT.to_string() } else { String::new() };
            found.push((text.galley.text().to_owned() + &cut, text.visual_bounding_rect()));
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, found)),
        _ => {}
    }
}

/// The switches that were drawn, told apart by their size.
fn tracks(shape: &Shape, found: &mut Vec<Rect>) {
    match shape {
        Shape::Rect(shape) if (shape.rect.size() - SWITCH).length() < 0.1 => found.push(shape.rect),
        Shape::Vec(shapes) => shapes.iter().for_each(|s| tracks(s, found)),
        _ => {}
    }
}

impl Window {
    fn new(farms: Vec<(State, Sender<()>)>, width: f32) -> Self {
        let app = App::new(farms, Default::default(), Updates::at(Stage::default(), true).0, Autostart::nowhere(), None, false);
        let window = Self { ctx: egui::Context::default(), app, width, scale: 1.0, commands: vec![] };
        theme::apply(&window.ctx);
        window
    }

    /// On a screen with another scale.
    fn scaled(mut self, number: usize) -> Self {
        self.scale = SCALES[number % SCALES.len()];
        self
    }

    fn draw(&mut self, events: Vec<Event>) -> egui::FullOutput {
        // High enough to show each page without scrolling.
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(self.width, 12_000.0));
        let mut input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.scale);
        let mut output = self.ctx.run(input, |ctx| self.app.draw(ctx));
        self.commands.extend(output.viewport_output.values_mut().flat_map(|viewport| std::mem::take(&mut viewport.commands)));
        output
    }

    fn texts(&mut self) -> Texts {
        self.draw(vec![]);
        let mut found = Vec::new();
        self.draw(vec![]).shapes.iter().for_each(|s| texts(&s.shape, &mut found));
        found.retain(|(text, _)| !text.trim().is_empty());
        found
    }

    /// Each text that takes more than one line, with these lines.
    fn paragraphs(&mut self) -> Vec<(String, Vec<String>)> {
        fn collect(shape: &Shape, found: &mut Vec<(String, Vec<String>)>) {
            match shape {
                Shape::Text(text) if text.galley.rows.len() > 1 => {
                    let line = |row: &egui::epaint::text::PlacedRow| row.glyphs.iter().map(|glyph| glyph.chr).collect();
                    found.push((text.galley.text().to_owned(), text.galley.rows.iter().map(line).collect()));
                }
                Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, found)),
                _ => {}
            }
        }
        self.draw(vec![]);
        let mut found = Vec::new();
        self.draw(vec![]).shapes.iter().for_each(|s| collect(&s.shape, &mut found));
        found
    }

    /// Each switch with the text beside it.
    fn switches(&mut self) -> Texts {
        let beside = self.texts();
        let mut found = Vec::new();
        self.draw(vec![]).shapes.iter().for_each(|s| tracks(&s.shape, &mut found));
        found.dedup();
        let text = |track: &Rect| {
            let near = |rect: &Rect| (0.0..20.0).contains(&(rect.left() - track.right())) && rect.y_range().contains(track.center().y);
            beside.iter().find(|(_, rect)| near(rect)).map_or(String::new(), |(text, _)| text.clone())
        };
        found.iter().map(|track| (text(track), *track)).collect()
    }

    fn shows(&mut self, text: &str) -> bool {
        self.texts().iter().any(|(t, _)| t == text)
    }

    fn click_at(&mut self, pos: Pos2) {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [Event::PointerMoved(pos), button(true), button(false)] {
            self.draw(vec![event]);
        }
    }

    fn click(&mut self, text: &str) {
        let found = self.texts();
        let place = found.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("no {text} in {found:?}")).1;
        self.click_at(place.center());
    }

    /// Opens the lists that are folded away.
    fn unfold(&mut self) {
        let without_numbers = |text: &str| text.replace(|c: char| c.is_ascii_digit(), "");
        let titles = ["现在做不了的 1 项", "名单，1 人"].map(|title| without_numbers(&say(title)));
        let is_title = |text: &str| titles.contains(&without_numbers(text));
        let lists = self.texts().iter().filter(|(text, _)| is_title(text)).count();
        for i in 0..lists {
            // Each open list moves the next one.
            let place = self.texts().iter().filter(|(text, _)| is_title(text)).nth(i).unwrap().1;
            let before = self.texts().len();
            self.click_at(place.center());
            (0..15).for_each(|_| drop(self.draw(vec![]))); // They open with a short movement
            if self.texts().len() < before {
                self.click_at(place.center()); // It was open already
                (0..15).for_each(|_| drop(self.draw(vec![])));
            }
        }
    }

    /// Nothing may lie on top of something else or leave the window, and only long names may be cut off.
    fn check(&mut self, page: &str) {
        let (found, switches, width) = (self.texts(), self.switches(), self.width);
        for (i, (text, rect)) in found.iter().enumerate() {
            assert!(!text.ends_with(CUT) || text.chars().count() > 10, "{text} is cut off on {page} at width {width}");
            assert!(rect.right() <= width + 0.5, "{text} leaves the window on {page} at width {width}");
            for (other, place) in &found[i + 1..] {
                let shared = rect.intersect(*place);
                assert!(shared.width() <= 1.0 || shared.height() <= 1.0, "{text} and {other} overlap on {page} at width {width}");
            }
            assert!(!switches.iter().any(|(_, s)| s.intersects(*rect)), "a switch covers {text} on {page} at width {width}");
        }
    }
}

fn farm(slot: usize, name: &str) -> ((State, Sender<()>), Receiver<()>) {
    let people = || ["friend".to_owned()];
    let config = Config {
        farm_url: format!("https://farm/{name}"),
        dive: true,
        never_steal: people().into(),
        asked: people().map(|pid| (pid, 1)).into(),
        not_friends: people().into(),
        ..Default::default()
    };
    let shared = Shared { slot, name: name.into(), config, ..Default::default() };
    let (wake, worker) = channel();
    ((Arc::new(Mutex::new(shared)), wake), worker)
}

fn wheat() -> Config {
    Config { crop: "wheat".into(), ..Default::default() }
}

const INCOME: &str = "每块地 0.27 金币（小麦），每台机器 0.24（面包），每个栏位 0.15";
const LIMIT: &str = "还剩 591/729 点，08:00 恢复";

/// A farm with something on every page: things to do, a long order, and offers that are not possible.
fn game() -> (Value, Value) {
    let game = json!({"now": 100.0, "gold": 300, "neighbors": [{"pid": "a", "farm_name": "甲的农场", "name": "甲", "level": 3, "friend": true}],
        "friends": {"count": 1, "max": 50, "in": [{"pid": "c", "farm_name": "丙的农场", "name": "一个名字特别特别长长到一行里怎么也放不下的陌生人", "level": 12}],
            "out": [{"pid": "d", "farm_name": "", "name": "丁", "level": 9}, {"pid": "e", "farm_name": "一座名字特别特别长长到一行里怎么也放不下的农场", "name": "戊", "level": 21}]},
        "wants_market": [{"pid": "a", "name": "一个名字特别特别长长到一行里怎么也放不下的邻居", "slot": 0, "item": "goose_down", "n": 2, "price": 9},
            {"pid": "b", "name": "乙", "slot": 1, "item": "honey_jelly", "n": 200, "price": 50}],
        "clubs": [{"guild": "g", "done": false, "items": [{"id": "egg", "need": 10, "got": 6}]}],
        "me": {"level": 4, "help_left": 5, "barn": {"egg": 1, "goose_down": 3}, "perk_cap": 5, "perks": [{"id": "soil", "level": 2, "price": 90}],
            "plots": [{"crop": "wheat", "ready_at": 5.0}, {"crop": null}], "next_pen": {"price": 835, "level": 12},
            "pens": [{"animal": "hen", "fed_at": 1.0, "ready_at": 5.0, "patted": true}, {"animal": "hen", "fed_at": 1.0, "ready_at": 3700.0, "patted": true}, null],
            "workshop": {"slots": [{"recipe": "honey_jelly", "at": 1.0, "ready_at": 900.0}, null], "next_slot": {"price": 1330, "level": 10}},
            "wants": [{"item": "egg", "n": 12, "price": 7, "got": 3}], "forage": {"spawns": [{"slot": 1, "kind": "forage", "item": "egg"}]},
            "mine": {"level": 5}, "dive": {"level": 5}, "ship": {"here": true, "leave_at": 9000.0, "bonus": 54, "crates": [{"item": "egg", "n": 40, "gold": 60}]},
            "orders": [{"slot": 0, "id": "a", "ready": true, "gold": 1437, "value": 9, "items": {"egg": 4, "honey_jelly": 12, "goose_down": 13}}]}});
    let catalog = json!({"feed_price": 1, "perks": [{"id": "soil", "name": "沃土", "desc": "每茬多收"}],
        "items": [{"id": "egg", "name": "鸡蛋", "today": 1}, {"id": "honey_jelly", "name": "蜜糖果冻", "today": 30}, {"id": "goose_down", "name": "鹅绒", "today": 1},
            {"id": "wheat", "name": "小麦", "today": 1}, {"id": "carrot", "name": "胡萝卜", "today": 1}],
        "crops": [{"id": "wheat", "name": "小麦", "level": 1, "minutes": 10, "yield": 2, "seed": 1}, {"id": "carrot", "name": "胡萝卜", "level": 1, "minutes": 30, "yield": 3, "seed": 2}],
        "recipes": [{"id": "honey_jelly", "name": "蜜糖果冻", "level": 3, "minutes": 40, "price": 30, "needs": {"egg": 2, "goose_down": 9}}],
        "pets": [{"id": "cat", "name": "小猫", "desc": "钓到稀有、史诗、传说的概率 +4%", "level": 3, "price": 200}],
        "supplies": [{"id": "treat", "name": "动物零食", "price": 8, "pack": 5, "level": 3, "desc": "喂给动物，提升好感，每只每天一次"},
            {"id": "compost", "name": "肥料", "price": 5, "pack": 5, "level": 1, "desc": "撒在生长中的作物上，剩余时间 -30%，每茬限用一次"}],
        "fishing": {"baits": [{"id": "crumbs", "name": "面团饵", "src": "bread", "need": 1, "makes": 5, "desc": "不会钓到垃圾，鱼更重更值钱"}], "bait_src": {"bread": "面包"}},
        "animals": [{"id": "hen", "name": "鸡", "level": 1, "price": 5, "hours": 2, "product": "egg", "count": 1, "feed": 1}, {"id": "cow", "name": "奶牛", "level": 8, "price": 5, "hours": 2, "product": "egg", "count": 1, "feed": 1}]});
    (game, catalog)
}

fn busy_farm(slot: usize, name: &str) -> ((State, Sender<()>), Receiver<()>) {
    let (farm, worker) = farm(slot, name);
    let (game, catalog) = game();
    let mut shared = lock(&farm.0);
    shared.menu = crate::menu::sections(&game, &catalog, &wheat());
    shared.level = 4;
    shared.gold = 300;
    shared.neighbors = vec![Neighbor { pid: "a".into(), label: "甲的农场 (一个名字特别特别长长到一行里怎么也放不下的邻居)".into(), level: 3, dog: true, ..Default::default() }];
    shared.config.chosen = Some(["steal".to_owned()].into());
    shared.contest = "大赛 312 分，第 4 名，还剩 12 竿".into();
    let time = now();
    shared.next_free.insert("a".into(), Some(time + 770.0));
    shared.crops = vec![Crop { id: "wheat".into(), name: "小麦".into(), level: 1, rate: 0.27 }];
    shared.income = INCOME.into();
    (shared.limit, shared.wait_worth) = (LIMIT.into(), 1.43);
    let plot = |crop: Option<&str>, left: f64| Plot { crop: crop.map(str::to_owned), planted_at: time - 3600.0, ready_at: time + left };
    shared.plots = [plot(Some("wheat"), -5.0), plot(Some("wheat"), 3590.0), plot(None, 0.0)].into_iter().cycle().take(10).collect();
    shared.next_plot = Some((835, 11));
    let place = |id: &str, name: &str, left: Option<f64>| Place { id: id.into(), name: name.into(), since: time - 60.0, ready_at: left.map(|left| time + left), young: false };
    let young = Place { young: true, ..place("hen", "鸡幼崽", None) };
    let long_name = place("golden_poro", "名字特别特别长的金色魄罗", Some(16_200.0));
    shared.pens = vec![place("hen", "鸡", Some(-5.0)), long_name, place("cow", "奶牛", None), young, Place::default()];
    shared.machines = vec![place("jam", "草莓酱", Some(290.0)), place("cake", "草莓蛋糕", Some(5930.0)), place("bread", "面包", Some(-1.0)), Place::default()];
    shared.log.push_front(format!("{}|收获：收了 小麦 ×6", now() as i64));
    drop(shared);
    trade_today(&farm.0);
    (farm, worker)
}

#[test]
fn every_switch_changes_its_own_setting_and_all_are_on_one_page() {
    let (farm, worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("全部开关");
    let settings = |config: &Config| serde_json::to_value(config).unwrap();
    let mut all_on = settings(&Config { farm_url: "https://farm/甲".into(), ..Default::default() });
    for value in all_on.as_object_mut().unwrap().values_mut().filter(|v| v.is_boolean()) {
        *value = json!(true);
    }
    let shown = window.switches();
    let names: Vec<&str> = shown.iter().map(|(text, _)| text.split("  ").next().unwrap()).collect();
    let mut expected: Vec<&str> = SWITCHES.iter().map(|(name, _)| *name).collect();
    let mut sorted = names.clone();
    (sorted.sort_unstable(), expected.sort_unstable());
    assert_eq!(sorted, expected);
    for (name, setting) in SWITCHES {
        lock(&state).config = serde_json::from_value(all_on.clone()).unwrap();
        while worker.try_recv().is_ok() {}
        let track = window.switches()[names.iter().position(|n| *n == name).unwrap()].1;
        window.click_at(track.center());
        let after = settings(&lock(&state).config);
        let changed: Vec<&String> = after.as_object().unwrap().iter().filter(|(key, value)| all_on[*key] != **value).map(|(key, _)| key).collect();
        assert_eq!(changed, [setting], "{name}");
        assert_eq!(worker.try_recv(), Ok(()), "{name} takes effect at once");
    }
}

#[test]
fn one_click_turns_every_switch_and_one_more_brings_the_choice_back() {
    let (farm, worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let on = || {
        let config = serde_json::to_value(&lock(&state).config).unwrap();
        SWITCHES.iter().map(|(_, setting)| *setting).filter(|setting| config[*setting] == true).collect::<Vec<_>>()
    };
    let chosen = on();
    lock(&state).config.chosen = None;
    assert!(!chosen.is_empty() && chosen.len() < SWITCHES.len());
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("全部开关");
    assert!(!window.shows("恢复之前选的"), "nothing was changed yet");
    let found = window.texts();
    let fields = found.iter().filter(|(text, _)| text == "菜地").map(|(_, place)| *place);
    let heading = fields.max_by(|a, b| a.left().total_cmp(&b.left())).unwrap(); // The other one is the name of the page.
    assert!(heading.top() - place(&found, "全部打开").bottom() > 20.0, "the buttons belong to all parts, not to the first one");
    for (button, left) in [("全部打开", SWITCHES.len()), ("全部关掉", 0), ("恢复之前选的", chosen.len())] {
        while worker.try_recv().is_ok() {}
        window.click(button);
        assert_eq!(on().len(), left, "{button}");
        assert_eq!(worker.try_recv(), Ok(()), "{button} takes effect at once");
    }
    assert_eq!(on(), chosen);
    assert!(!window.shows("恢复之前选的"));
}

#[test]
fn the_player_finds_the_folder_with_the_settings() {
    let (farm, _worker) = busy_farm(0, "甲");
    let mut window = Window::new(vec![farm], 820.0);
    window.click("设置");
    assert!(window.shows("设置和日志") && window.shows("打开文件夹"));
}

#[test]
fn the_player_decides_whether_the_app_starts_with_windows() {
    let (computer, (farm, worker)) = (Computer::new("window"), busy_farm(0, "甲"));
    let mut window = Window::new(vec![farm], 820.0);
    window.click("设置");
    let flip = |window: &mut Window| {
        let texts = window.texts();
        let (_, place) = texts.iter().find(|(text, _)| text.starts_with("开机自动启动")).expect("there is a switch");
        window.click_at(place.center());
        let failed = window.texts().iter().any(|(text, _)| text.starts_with("设置没有保存"));
        (window.app.autostart.is_on(), failed)
    };
    assert_eq!(flip(&mut window), (false, true), "Windows did not accept it");
    window.app.autostart = computer.program("FarmHelper.exe");
    assert_eq!([(); 3].map(|()| flip(&mut window)), [(true, false), (false, false), (true, false)]);
    assert!(worker.try_recv().is_err(), "the farm has nothing to do with it");
}

#[test]
fn leaves_nothing_to_the_player_that_a_switch_does() {
    for (what, _) in ONLY_ON_THE_PAGE {
        assert!(!what.split('、').any(|part| SWITCHES.iter().any(|(name, _)| *name == part)), "{what}");
    }
}

#[test]
fn shows_level_and_gold_of_every_farm_at_once() {
    let ((first, _first_worker), (second, _second_worker)) = (farm(0, "甲"), farm(1, "乙"));
    (lock(&first.0).level, lock(&first.0).gold) = (10, 51_837);
    (lock(&second.0).level, lock(&second.0).gold) = (9, 19_993);
    lock(&first.0).status = "运行中".into();
    let mut window = Window::new(vec![first, second], 820.0);
    assert!(window.shows("10 级   51,837 金币") && window.shows("9 级   19,993 金币"));
    let found = window.texts();
    let center = |text: &str| found.iter().find(|(t, _)| t == text).unwrap().1.center().y;
    assert!((center("运行中") - center("+ 加农场")).abs() < 2.0, "it stands in the middle while there is no contest");
    assert!(window.shows("正在读取农场") && !window.shows("今天"), "nothing is known about the farm yet");
}

#[test]
fn the_overview_shows_the_whole_farm() {
    let (farm, _worker) = busy_farm(0, "甲");
    for width in WIDTHS {
        let mut window = Window::new(vec![(farm.0.clone(), farm.1.clone())], width);
        let found = window.texts();
        // The time of a bed, an animal or a machine stands in the same line as its name.
        let beside = |name: &str, time: &str| {
            let names: Vec<Rect> = found.iter().filter(|(t, _)| t == name).map(|(_, r)| *r).collect();
            found.iter().any(|(t, r)| t == time && names.iter().any(|n| n.y_range().contains(r.center().y) && n.right() < r.left()))
        };
        for (name, time) in [("小麦", "熟了"), ("小麦", "1 小时"), ("鸡", "能收了"), ("奶牛", "还没喂"), ("鸡幼崽", "还小"), ("草莓酱", "5 分钟"), ("草莓蛋糕", "1 小时 39 分"), ("面包", "做好了")] {
            assert!(beside(name, time), "{name} {time} at width {width}: {found:?}");
        }
        for text in ["空地", "空栏位", "空着", "1,437 金币", "大赛 312 分，第 4 名，还剩 12 竿", "收支", "赚了 1,888 金币，花了 1,462 金币", "每分钟赚", INCOME, "订单额度", LIMIT] {
            assert!(found.iter().any(|(t, _)| t == text), "{text} at width {width}");
        }
        let steal = found.iter().find(|(t, _)| t.starts_with("还没偷成")).unwrap();
        assert!(steal.0.starts_with("还没偷成，13 分钟后去偷 甲的农场"), "{steal:?}");
    }
}

#[test]
fn every_part_of_the_farm_has_a_place_on_one_page() {
    let (game, catalog) = game();
    let mut parts: Vec<&str> = crate::menu::sections(&game, &catalog, &wheat()).iter().map(|s| s.title).chain(["挖宝", THEFTS, BALANCE, EARNINGS, SPENDING, AMOUNTS]).collect();
    let mut shown: Vec<&str> = PAGES.iter().flat_map(|(_, sides)| sides.iter().copied().flatten()).map(|Part(title, _)| *title).collect();
    (parts.sort_unstable(), shown.sort_unstable());
    assert_eq!(shown, parts);
}

#[test]
fn signs_of_many_farms_take_a_second_line() {
    let farms: Vec<_> = (0..bot::MAX_FARMS).map(|slot| busy_farm(slot, &format!("第 {slot} 个农场的名字"))).collect();
    let mut window = Window::new(farms.iter().map(|(farm, _)| farm.clone()).collect(), 820.0);
    window.check("总览");
    window.click("第 5 个农场的名字");
    assert_eq!(window.app.current, 5);
}

#[test]
fn asks_only_for_what_the_app_will_not_do_itself() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1060.0);
    assert!(window.shows("要你动手的") && window.shows("收 1 只"));
    assert!(!window.shows("换一单") && !window.shows("买 10 份 10 金币"), "buttons that spend something are on their own page");
    lock(&state).config.tend_animals = true;
    assert!(window.shows("要你动手的") && !window.shows("收 1 只"), "the app collects it with the next check");
    let mut config = lock(&state).config.clone();
    (config.gather, config.help, config.collect_crafts, config.friends) = (true, true, true, true);
    (config.harvest, config.plant) = (true, true);
    lock(&state).config = config;
    assert!(!window.shows("要你动手的"));
}

#[test]
fn the_latest_activity_and_the_contest_are_on_every_page() {
    for width in WIDTHS {
        let (farm, _worker) = busy_farm(0, "甲");
        let mut window = Window::new(vec![farm], width);
        for page in EVERY_PAGE {
            window.click(page);
            for wanted in ["收获：收了 小麦 ×6", "大赛 312 分，第 4 名，还剩 12 竿"] {
                assert!(window.shows(wanted), "{wanted} on {page} at width {width}");
            }
        }
    }
}

#[test]
fn tells_when_the_next_treasure_contest_is_and_how_the_last_one_went() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    lock(&state).contest.clear();
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("矿洞和潜水");
    assert!(window.shows("挖宝") && !window.shows("下一场"), "nothing is known about it yet");
    let time = now() as i64;
    for hours in [2, 23] {
        let start = time + hours * 3600;
        let ((day, clock), today) = (thefts::local(start), thefts::local(time).0);
        lock(&state).treasure = json!({"start": start, "end": start + 600, "last": null});
        assert!(window.shows(&format!("{} {clock}，10 分钟", if day == today { "今天" } else { "明天" })));
        assert!(!window.shows("上一场"));
    }
    let last = |me: Value| json!({"start": time + 7200, "end": time + 7800, "last": {"start": time - 79_200, "me": me}});
    lock(&state).treasure = last(json!({"rank": 2, "score": 1372, "chests": 287, "gold": 800}));
    assert!(window.shows("第 2 名，1,372 分，奖 800 金币"));
    lock(&state).treasure = last(json!({"rank": 14, "score": 96, "chests": 20, "gold": 0}));
    assert!(window.shows("第 14 名，96 分"));
    lock(&state).catalog = json!({"dig": {"join": ["fertilizer", 3]}, "supplies": [{"id": "fertilizer", "name": "肥料"}]});
    assert!(window.shows("第 14 名，96 分，参与奖 肥料 ×3"));
    // The farm is home again while the others still dig.
    let me = json!({"rank": 31, "score": 3, "chests": 1});
    lock(&state).treasure = json!({"start": time - 60, "end": time + 540, "me": me, "last": null});
    assert!(window.shows("这一场") && window.shows("第 31 名，3 分，参与奖 肥料 ×3") && !window.shows("下一场"));

    let standing = "挖宝大赛进行中，还剩 5 分 11 秒";
    lock(&state).contest = standing.into();
    let count = |window: &mut Window| window.texts().iter().filter(|(text, _)| text == standing).count();
    assert!(window.shows("这一场") && !window.shows("下一场"));
    assert_eq!(count(&mut window), 2, "it is also at the top of every page");
    window.click("钓鱼");
    assert_eq!(count(&mut window), 1, "it has nothing to do with fishing");
}

#[test]
fn nothing_overlaps_on_any_page() {
    for width in WIDTHS {
        let (farm, _worker) = busy_farm(0, "甲");
        let mut window = Window::new(vec![farm], width);
        for page in EVERY_PAGE {
            window.click(page);
            window.check(page);
        }
        // The question before a purchase makes its button longer.
        window.click("牧场");
        window.click("买 50 份 50 金币");
        assert!(window.shows("确定买 50 份 50 金币？"));
        window.check("牧场");
    }
}

#[test]
fn breaks_lines_where_a_reader_expects_it() {
    let (farm, _worker) = busy_farm(0, "甲");
    for width in (820..1900).step_by(90) {
        let mut window = Window::new(vec![(farm.0.clone(), farm.1.clone())], width as f32);
        for page in EVERY_PAGE {
            window.click(page);
            for (text, lines) in window.paragraphs() {
                let wrong = lines[1..].iter().find(|line| line.starts_with([' ', '，', '。', '、', '：', '；', '）']));
                assert_eq!(wrong, None, "{text} on {page} at width {width}");
                assert!(!text.contains("撒在生长中的作物上") || lines.len() == 2, "the buttons squeeze it at width {width}: {lines:?}");
            }
        }
    }
}

/// Looks at every page with saved states of real farms, what their logs say about gold, and every list open. Lists all
/// texts, to read them through and to find what is still Chinese in the other languages.
#[test]
#[ignore]
fn real_farms_fit_into_every_window() {
    std::thread::scope(|threads| {
        for language in Language::ALL {
            threads.spawn(move || real_farms_fit(language));
        }
    });
}

fn real_farms_fit(language: Language) {
    lang::choose(language);
    let mut said = std::collections::BTreeSet::new();
    for file in std::env::var("FARM_TEST_STATES").unwrap().split(',') {
        let game: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let (farm, _worker) = farm(0, "甲");
        for log in std::env::var("FARM_TEST_LOGS").unwrap_or_default().split(',').filter(|file| !file.is_empty()) {
            let log = std::fs::read_to_string(log).unwrap();
            let entries = log.lines().filter_map(|line| line.split_once(' ')).filter_map(|(at, text)| Some((at.parse().ok()?, text)));
            entries.for_each(|(at, text)| trade(&farm.0, &[(at, text)]));
        }
        bot::Bot::new(farm.0.clone()).unwrap().apply(&game);
        for (number, width) in (820..2600).step_by(110).enumerate() {
            let mut window = Window::new(vec![farm.clone()], width as f32).scaled(number);
            for page in EVERY_PAGE {
                window.click(&say(page));
                window.unfold();
                window.check(page);
                for (text, lines) in window.paragraphs() {
                    let wrong = lines[1..].iter().find(|line| line.starts_with([' ', '，', '。', '、', '：', '；', '）']));
                    assert_eq!(wrong, None, "{text} on {page} at width {width}");
                }
                said.extend(window.texts().into_iter().map(|(text, _)| format!("{language:?} {page}: {}", text.replace('\n', "⏎"))));
            }
        }
    }
    println!("{}", Vec::from_iter(said).join("\n"));
}

#[test]
fn facts_and_buttons_of_a_part_are_one_list() {
    let (farm, _worker) = busy_farm(0, "甲");
    let mut window = Window::new(vec![farm], 1450.0);
    window.click("邻居");
    let found = window.texts();
    let place = |text: &str| found.iter().find(|(t, _)| t.starts_with(text)).unwrap_or_else(|| panic!("no {text} in {found:?}")).1;
    let (fact, button) = (place("偷到 0 个"), place("今天还能帮 5 次"));
    assert_eq!(fact.left(), button.left(), "the details stand below each other");
    assert!(button.top() - fact.top() < 42.0, "there is no gap between them");
}

#[test]
fn opens_one_page_at_a_time_and_folds_what_is_not_possible() {
    let ((first, _first_worker), (second, _second_worker)) = (busy_farm(0, "甲"), busy_farm(1, "乙"));
    let mut window = Window::new(vec![first, second], 1060.0);
    window.click("牧场");
    assert!(window.shows("买 10 份 10 金币") && window.shows("买 50 份 50 金币") && !window.shows("换一单"));
    assert!(window.shows("买鸡") && !window.shows("买奶牛"));
    window.unfold();
    assert!(window.shows("买奶牛"));
    let found = window.texts();
    let detail = |name: &str| {
        let row = found.iter().find(|(t, _)| t == name).unwrap().1;
        let beside = found.iter().map(|(_, r)| r).filter(|r| r.y_range().contains(row.center().y) && r.left() > row.right());
        beside.map(|r| r.left()).fold(f32::MAX, f32::min)
    };
    assert_eq!(detail("买奶牛"), detail("饲料"), "both lists have the same columns");

    // The other farm opens at the same page.
    window.click("乙");
    assert!(window.app.current == 1 && window.shows("买 10 份 10 金币"));
    window.click("收 1 只");
    let pressed = lock(&window.app.farms[1].state).requests.front().map(|r| r.name.clone());
    assert_eq!(pressed.as_deref(), Some("收牧场"));
    assert!(window.shows("正在做…"));
}

#[test]
fn a_button_shows_that_the_mouse_is_on_it() {
    let (farm, _worker) = busy_farm(0, "甲");
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("牧场");
    let place = window.texts().iter().find(|(t, _)| t == "买 10 份 10 金币").unwrap().1;
    let mut fill = |pos: Pos2| {
        window.draw(vec![Event::PointerMoved(pos)]);
        let shapes = window.draw(vec![]).shapes;
        let button = |s: &egui::epaint::ClippedShape| match &s.shape {
            Shape::Rect(shape) if shape.rect.contains_rect(place) && shape.rect.width() < place.width() + 30.0 => Some(shape.fill),
            _ => None,
        };
        shapes.iter().find_map(button).unwrap()
    };
    assert_eq!((fill(Pos2::ZERO), fill(place.center())), (Color32::WHITE, theme::GRASS));
}

#[test]
fn a_button_that_spends_gold_works_on_the_second_click() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("订单");
    window.click("换一单");
    assert!(lock(&state).requests.is_empty(), "the first click only asks");
    window.click("确定换一单？");
    assert!(lock(&state).requests.is_empty(), "a double click does not confirm");
    std::thread::sleep(CONFIRM_DELAY);
    window.click("确定换一单？");
    assert_eq!(lock(&state).requests.front().map(|r| r.name.clone()).as_deref(), Some("换订单"));
}

#[test]
fn a_switch_that_needs_another_one_waits_for_it() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("钓鱼");
    let track = |window: &mut Window, name: &str| window.switches().iter().find(|(text, _)| text.starts_with(name)).unwrap().1.center();
    let (fish, land) = (track(&mut window, "自动钓鱼"), track(&mut window, "溜大鱼"));
    window.click_at(land);
    assert!(!lock(&state).config.land_big_fish, "it does nothing while the app does not fish");
    window.click_at(fish);
    window.click_at(land);
    assert!(lock(&state).config.fish && lock(&state).config.land_big_fish);
}

#[test]
fn any_pause_between_two_thefts_can_be_typed() {
    let ((first, worker), (second, _second_worker)) = (busy_farm(0, "甲"), farm(1, "乙"));
    let (state, other) = (first.0.clone(), second.0.clone());
    lock(&state).config.steal = true;
    let mut window = Window::new(vec![first, second], 1060.0);
    window.click("邻居");
    let label = "每偷一块，等";
    let field = |window: &mut Window, number: usize| {
        let row = window.texts().iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("no {label}")).1;
        let beside = |rect: &Rect| rect.left() > row.right() && rect.y_range().contains(row.center().y);
        let numbers: Texts = window.texts().into_iter().filter(|(t, r)| t.parse::<f64>().is_ok() && beside(r)).collect();
        numbers[number].clone()
    };
    let press = |window: &mut Window, key: egui::Key| {
        window.draw(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        window.draw(vec![]);
    };
    let enter = |window: &mut Window, number: usize, text: &str| {
        let place = field(window, number).1.center();
        window.click_at(place);
        window.draw(vec![Event::Text(text.into())]);
        while worker.try_recv().is_ok() {}
        press(window, egui::Key::Enter);
        (lock(&state).config.steal_pause, worker.try_recv().is_ok())
    };
    assert_eq!(enter(&mut window, 1, "12.5"), ([4.0, 12.5], true), "it is saved at once");
    assert_eq!(enter(&mut window, 0, "20"), ([20.0, 20.0], true), "the longest pause is never shorter than the shortest");
    assert_eq!(enter(&mut window, 1, "6"), ([6.0, 6.0], true));
    assert_eq!(enter(&mut window, 0, "0"), ([1.0, 6.0], true), "the game needs a moment");
    assert_eq!(enter(&mut window, 1, "1000").0, [1.0, 120.0]);
    assert_eq!(enter(&mut window, 1, "快").0, [1.0, 120.0], "that is no number");
    assert_eq!((field(&mut window, 0).0, field(&mut window, 1).0), ("1".into(), "120".into()));
    assert_eq!(lock(&other).config.steal_pause, [4.0, 8.0], "each farm has its own");
    lock(&state).config.steal = false;
    assert_eq!(enter(&mut window, 0, "9"), ([1.0, 120.0], false), "it does nothing while the app does not steal");
}

#[test]
fn ticking_a_neighbor_puts_them_on_the_never_steal_list() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("邻居");
    let found = window.texts();
    let place = |text: &str| found.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("no {text} in {found:?}")).1;
    // The box is below the heading of its column, in the line of the neighbor.
    let row = found.iter().find(|(t, _)| t.starts_with("甲的农场")).unwrap().1;
    fn boxes(shape: &Shape, found: &mut Vec<Rect>) {
        match shape {
            Shape::Rect(shape) if (shape.rect.width() - shape.rect.height()).abs() < 0.1 => found.push(shape.rect),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| boxes(s, found)),
            _ => {}
        }
    }
    let mut squares = Vec::new();
    window.draw(vec![]).shapes.iter().for_each(|s| boxes(&s.shape, &mut squares));
    let square = squares.iter().find(|r| r.y_range().contains(row.center().y) && r.left() > row.right()).unwrap();
    assert!((square.center().y - row.center().y).abs() < 1.0, "{square} stands in the middle of the line {row}");
    let hit = Pos2::new(place("不偷").left() + 9.0, row.center().y);
    window.click_at(hit);
    let saved = serde_json::to_string(&lock(&state).config).unwrap();
    let loaded: Config = serde_json::from_str(&saved).unwrap();
    assert!(loaded.never_steal.contains("a") && loaded.never_steal.contains("friend"));
    window.click_at(hit);
    assert!(!lock(&state).config.never_steal.contains("a"));
}

#[test]
fn explains_the_gold_per_minute_where_it_is_shown() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1060.0);
    let explained = |window: &mut Window, start: &str| window.texts().iter().any(|(t, _)| t.starts_with(start));
    for (page, start) in [("菜地", "算上季节"), ("牧场", "每分钟的金币按季节"), ("加工坊", "成品的价减去原料的成本")] {
        window.click(page);
        assert!(explained(&mut window, start), "{page}");
    }
    window.click("订单");
    let (mut game, catalog) = game();
    game["me"]["ship"] = Value::Null; // Its crates tell the same
    for (gold, shown) in [(1437, true), (0, false)] {
        game["me"]["orders"] = json!([{"slot": 0, "id": "a", "ready": true, "gold": gold, "value": 9, "items": {"egg": 4}}]);
        lock(&state).menu = crate::menu::sections(&game, &catalog, &wheat());
        assert_eq!(window.texts().iter().any(|(t, _)| t.contains("，每个栏位每分钟 ")), shown, "an order with a price of {gold}");
        assert_eq!(explained(&mut window, &format!("平时每分钟：{INCOME}。")), shown);
        assert_eq!(window.texts().iter().any(|(t, _)| t.contains("今天轮不上的，要多赚 1.4 金币才留")), shown);
        assert_eq!(window.texts().iter().any(|(t, _)| t.contains("每单的数只算还缺的货")), shown);
    }
}

#[test]
fn explains_what_a_dive_brings_where_it_is_shown() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("矿洞和潜水");
    let (mut game, catalog) = game();
    for (level, shown) in [(1, true), (99, false)] {
        game["me"]["dive"] = json!({"level": level, "left": 2, "daily": 3, "air": 45, "deep": 2, "deep_name": "海草林", "gears": []});
        lock(&state).menu = crate::menu::sections(&game, &catalog, &wheat());
        assert_eq!(window.texts().iter().any(|(t, _)| t.contains("一次约捞 123 金币")), shown);
        assert_eq!(window.texts().iter().any(|(t, _)| t.starts_with("一次约捞多少、装备多赚多少")), shown, "level {level}");
    }
}

#[test]
fn the_app_can_choose_the_crop_itself() {
    let (farm, worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let crop = |id: &str, name: &str, level: i64, rate: f64| Crop { id: id.into(), name: name.into(), level, rate };
    lock(&state).crops = vec![crop("wheat", "小麦", 1, 0.27), crop("carrot", "胡萝卜", 1, 0.14), crop("rose", "玫瑰", 9, 0.0)];
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("菜地");
    window.click("自动（小麦）");
    assert!(window.shows("小麦   每分钟 0.27 金币") && !window.texts().iter().any(|(t, _)| t.contains("玫瑰")), "roses come at a later level");
    while worker.try_recv().is_ok() {}
    window.click("胡萝卜   每分钟 0.14 金币");
    assert_eq!(lock(&state).config.crop, "carrot");
    assert!(worker.try_recv().is_ok(), "it takes effect at once");
    window.click("胡萝卜");
    window.click("自动，哪种赚得多种哪种");
    assert_eq!(lock(&state).config.crop, bot::AUTO_CROP);
}

#[test]
fn helps_the_neighbor_in_whose_line_the_button_is() {
    let ((state, wake), worker) = busy_farm(0, "甲");
    let (mut game, catalog) = game();
    let names = [("a", "甲的农场"), ("b", "乙的农场"), ("c", "丙的农场")];
    game["neighbors"] = names.iter().map(|(pid, name)| json!({"pid": pid, "farm_name": name, "level": 3})).collect();
    {
        let mut shared = lock(&state);
        shared.menu = crate::menu::sections(&game, &catalog, &wheat());
        shared.neighbors = names.map(|(pid, name)| Neighbor { pid: pid.into(), label: name.into(), level: 3, ..Default::default() }).into();
    }
    let mut window = Window::new(vec![(state.clone(), wake)], 1060.0);
    window.click("邻居");
    let found = window.texts();
    let line = found.iter().find(|(t, _)| t == "乙的农场").unwrap().1;
    let buttons: Vec<Rect> = found.iter().filter(|(t, _)| t == "帮浇水").map(|(_, rect)| *rect).collect();
    assert_eq!(buttons.len(), 3, "one for each neighbor");
    while worker.try_recv().is_ok() {}
    window.click_at(buttons.iter().find(|rect| rect.y_range().contains(line.center().y)).unwrap().center());
    let asked: Vec<Value> = lock(&state).requests.iter().map(|r| r.body["pid"].clone()).collect();
    assert_eq!(asked, [json!("b")]);
    assert!(worker.try_recv().is_ok(), "it is done at once");
}

#[test]
fn the_player_can_answer_and_take_back_requests_to_be_friends() {
    let (farm, _worker) = busy_farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1450.0);
    assert!(window.shows("同意"), "it is among what the player has to do");
    lock(&state).config.friends = true;
    assert!(!window.shows("同意"), "the app does it with the next check");
    window.click("邻居");
    assert!(window.shows("1/50 个，等 2 个人回应") && window.shows("同意") && window.shows("拒绝"));
    assert!(window.shows("名单，3 人") && !window.shows("撤回"), "the long list is folded away");
    window.unfold();
    assert!(window.shows("丁") && window.shows("9 级，还没回应") && window.shows("撤回"));
    let pressed = || lock(&state).requests.back().map(|r| (r.name.clone(), r.route, r.body.clone()));
    window.click("删好友");
    assert_eq!(pressed(), None, "it asks again first");
    std::thread::sleep(CONFIRM_DELAY);
    window.click("确定删好友？");
    assert_eq!(pressed(), Some(("删好友 甲".into(), "/friend", json!({"op": "remove", "pid": "a"}))));
    window.click("拒绝");
    assert_eq!(pressed().unwrap().2, json!({"op": "decline", "pid": "c"}));
}

#[test]
fn all_lists_of_a_page_are_equally_wide() {
    fn shaded(shape: &Shape, found: &mut Vec<Rect>) {
        match shape {
            Shape::Rect(shape) if shape.fill == theme::SHADE => found.push(shape.rect),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| shaded(s, found)),
            _ => {}
        }
    }
    let (farm, _worker) = busy_farm(0, "甲");
    for width in [820.0, 1060.0, 1400.0, 2600.0] {
        let mut window = Window::new(vec![farm.clone()], width);
        // On the first page a list across the whole page stands above two columns.
        for page in &EVERY_PAGE[1..] {
            window.click(page);
            window.draw(vec![]);
            let mut found = Vec::new();
            window.draw(vec![]).shapes.iter().for_each(|s| shaded(&s.shape, &mut found));
            // The lists in the left column start at the edge of the page.
            let lists = found.iter().filter(|r| (r.left() - LIST_WIDTH - f32::from(EDGE)).abs() < 1.0);
            let ends: Vec<i32> = lists.map(|r| r.right().round() as i32).collect();
            assert!(ends.windows(2).all(|two| two[0] == two[1]), "{ends:?} on {page} at width {width}");
        }
    }
}

#[test]
fn closing_the_window_keeps_the_farms_running() {
    let commands = |events: Vec<egui::ViewportEvent>, keep: bool| {
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().events = events;
        let output = egui::Context::default().run(input, |ctx| close_to_tray(ctx, keep));
        output.viewport_output[&egui::ViewportId::ROOT].commands.clone()
    };
    let close = || vec![egui::ViewportEvent::Close];
    assert_eq!(commands(close(), true), [egui::ViewportCommand::CancelClose, egui::ViewportCommand::Minimized(true)]);
    assert!(commands(close(), false).is_empty(), "it was told to quit, or there is no icon to open it again");
    assert!(commands(vec![], true).is_empty());
}

#[test]
fn lists_thefts_by_day_with_the_latest_first() {
    let today = now() as i64;
    let read = |at: i64, text: &str| Theft::read(at, text).unwrap();
    for width in WIDTHS {
        let (farm, _worker) = farm(0, "甲");
        let state = farm.0.clone();
        let mut window = Window::new(vec![farm], width);
        window.click("邻居");
        assert!(window.shows("还没有偷成的。偷到菜以后，时间、谁家和偷到了什么都会记在这里。"));
        lock(&state).thefts = vec![
            read(today - 10 * 86_400, "偷菜：从 小禾 家偷了 3 个玉米"),
            read(today, "偷菜：从 一个名字特别特别长长到一行里怎么也放不下的邻居的名字还要再长一点 家偷了 1 个南瓜"),
            read(today, "偷菜：从 小满 家偷了 2 个白菜"),
        ];
        assert!(window.shows("一共偷成 3 次，共 6 个。被咬和没偷到的不算") && window.shows("2 次，共 3 个"));
        let found = window.texts();
        let top = |text: &str| found.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("no {text} in {found:?}")).1.top();
        assert!(top("今天") < top("白菜 ×2") && top("白菜 ×2") < top("南瓜 ×1") && top("南瓜 ×1") < top("玉米 ×3"));
        window.check("邻居");
        // Several plots of the same neighbor at once are one line.
        lock(&state).thefts.extend(vec![read(today, "偷菜：从 小鱼 家偷了 2 个花生"); 3]);
        assert!(window.shows("花生 ×6") && window.shows("3 块地") && !window.shows("花生 ×2"));
        assert!(window.shows("一共偷成 6 次，共 12 个。被咬和没偷到的不算"));
        window.check("邻居");
    }
}

/// Lets the log of a farm say what was done with its gold.
fn trade(state: &State, entries: &[(i64, &str)]) {
    let mut shared = lock(state);
    for (at, text) in entries {
        costs::add(&mut shared.costs, *at, text);
        income::add(&mut shared.incomes, *at, text);
    }
}

const TRADES: [&str; 11] = [
    "播种：种下 7 块小麦（种子 7 金币）",
    "买缺的货（羊毛 ×2，112 金币）：买了 一个名字特别特别长长到一行里怎么也放不下的邻居 的 2 个羊毛，花了 112 金币",
    "卖出（小麦）：卖了 12 样东西，得 12 金币",
    "播种：种下 8 块小麦（种子 8 金币）",
    "求购（鹅绒 ×2，每个 26 金币）：挂出去了：收 2 个鹅绒，一个 26 金币（先押 52 金币）",
    "卖出（奶茶）：卖了 3 样东西，得 135 金币",
    "卖给 另一个名字特别特别长长到一行里怎么也放不下的邻居（羊毛 ×1，到手 55 金币）：卖给 另一个名字特别特别长长到一行里怎么也放不下的邻居 1 个羊毛，到手 55 金币",
    "大鱼：深海鱼王 海怪巨鱿王 拉上来了 · 1,600 金 · 300 经验",
    "钓鱼：钓到普通的鲫鱼（0.41 kg），卖了 3 金币",
    "卖出（小麦）：卖了 20 样东西，得 20 金币",
    "开地：开了第 8 块地（1,335 金币）；升到 9 级，奖励 63 金币",
];

/// The start of this minute. All of its seconds belong to the same day.
fn minute() -> i64 {
    now() as i64 / 60 * 60
}

/// The trades of today, one each second.
fn trade_today(state: &State) {
    let start = minute();
    TRADES.iter().enumerate().for_each(|(i, text)| trade(state, &[(start + i as i64, text)]));
}

/// A window at the page with the gold, and a farm that earned and spent some today and ten days ago.
fn accounts(width: f32) -> (Window, State, Receiver<()>) {
    let (farm, worker) = farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], width);
    window.click("收支");
    let before = minute() - 10 * 86_400;
    trade(&state, &[(before, "升级：沃土升到 5 级（12,360 金币）"), (before + 1, "交订单：交了提莫的单子，拿到 121 金币")]);
    trade_today(&state);
    (lock(&state).count.earned, lock(&state).count.spent) = (5000, 20_000);
    (window, state, worker)
}

impl Window {
    /// What the page itself shows, without the list of pages and the activity.
    fn page(&mut self) -> Texts {
        let right = if self.width < WIDE_WINDOW { self.width } else { self.width - ACTIVITY_WIDTH };
        self.texts().into_iter().filter(|(_, r)| r.left() > LIST_WIDTH && r.right() < right).collect()
    }
}

/// Where a text stands that comes only once, or the first one.
fn place(found: &Texts, text: &str) -> Rect {
    found.iter().find(|(t, _)| t.starts_with(text)).unwrap_or_else(|| panic!("no {text} in {found:?}")).1
}

/// What stands to the right of a text, in the same line.
fn beside(found: &Texts, name: Rect) -> Vec<&str> {
    let mut line: Vec<_> = found.iter().filter(|(_, r)| r.y_range().contains(name.center().y) && r.left() > name.right()).collect();
    line.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    line.into_iter().map(|(text, _)| text.as_str()).collect()
}

#[test]
fn adds_up_what_came_in_and_was_spent_by_kind() {
    for width in WIDTHS {
        let (mut window, _state, _worker) = accounts(width);
        let found = window.page();
        // Each amount stands in the line of its name and ends where the title of its column ends.
        let amount = |name: &str, column: &str| {
            let (line, edge) = (place(&found, name), place(&found, column).right());
            let within = |r: &Rect| r.y_range().contains(line.center().y) && (r.right() - edge).abs() < 5.0; // A 1 has some room at its side
            found.iter().find(|(_, r)| within(r)).map(|(text, _)| text.as_str())
        };
        for (name, day, all) in [
            ("赚了", Some("1,888"), "5,000"), ("花了", Some("1,462"), "19,948"), ("净赚", Some("426"), "-14,948"),
            ("卖东西", Some("222"), "343"), ("交订单", Some("0"), "121"), ("卖给商店", Some("167"), "167"), ("卖给别的玩家", Some("55"), "55"),
            ("别的收入", Some("1,666"), "1,666"), ("奖励", Some("63"), "63"), ("钓鱼", Some("1,603"), "1,603"),
            ("应用没记到的", None, "2,991"), ("游戏统计的总收入", None, "5,000"),
            ("一次性升级", Some("1,335"), "13,695"), ("农场天赋", Some("0"), "12,360"), ("开地、栏位", Some("1,335"), "1,335"),
            ("日常开销", Some("127"), "127"), ("种子、肥料", Some("15"), "15"), ("买别人的货", Some("112"), "112"), ("求购押金", Some("52"), "52"),
            ("应用没记到的花费", None, "6,126"), ("游戏统计的总花费", None, "20,000"),
        ] {
            assert_eq!((amount(name, "今天"), amount(name, "一共")), (day, Some(all)), "{name} at width {width}");
        }
        assert!(!window.shows("宠物") && !window.shows("货船") && !window.shows("求购鹅绒"), "no gold came from or went into these");
        assert!(window.shows("今天有 1,335 花在升级、开地这些一次性的上面。不算它们，今天净赚 1,761。"));
        window.check("收支");
        window.click("全部开关");
        assert_eq!(window.texts().iter().filter(|(t, _)| t == "收支").count(), 1, "a page without switches has no place among them");
    }
}

#[test]
fn lists_every_amount_by_day_with_the_latest_first() {
    for width in WIDTHS {
        let (mut window, _state, _worker) = accounts(width);
        let found = window.page();
        // What is added up over the day comes first, so nobody misses the sales.
        let lines = [
            ("卖出奶茶 ×3", "+135"), ("卖出小麦 ×32", "+32"), ("钓到的鱼 ×1", "+3"), ("种子（2 次）", "-15"),
            ("升到 9 级", "+63"), ("开了第 8 块地", "-1,335"), ("深海鱼王 海怪巨鱿王", "+1,600"), ("卖给 另一个名字", "+55"), ("买了 一个名字", "-112"),
            ("交了提莫的单子", "+121"), ("沃土升到 5 级", "-12,360"),
        ];
        let places: Vec<Rect> = lines.iter().map(|(name, _)| place(&found, name)).collect();
        assert!(places.windows(2).all(|two| two[0].bottom() < two[1].top()), "{places:?} at width {width}");
        for (place, (name, gold)) in places.iter().zip(lines) {
            assert_eq!(beside(&found, *place), [gold], "{name} at width {width}");
        }
        assert_eq!(beside(&found, place(&found, "赚 1,888，花 1,462")), ["+426"], "the sum of the day");
        assert_eq!(beside(&found, place(&found, "赚 121，花 12,360")), ["-12,239"]);
        assert_eq!(found.iter().filter(|(t, _)| t == "合计").count(), 4, "the sums have no time");
    }
}

#[test]
fn lists_only_what_came_in_or_only_what_was_spent() {
    for width in WIDTHS {
        let (mut window, _state, _worker) = accounts(width);
        // The line of the day is the first one below the buttons.
        let today = |window: &mut Window| {
            let found = window.page();
            let buttons = place(&found, "全部");
            let days = found.iter().filter(|(t, r)| t == "今天" && r.top() > buttons.bottom() && r.left() > buttons.left() - 20.0).map(|(_, r)| *r);
            let day = days.min_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
            beside(&found, day).into_iter().map(str::to_owned).collect::<Vec<_>>()
        };
        window.click("只看赚的");
        assert!(window.shows("交了提莫的单子") && !window.shows("开了第 8 块地") && !window.shows("种子（2 次）"));
        assert_eq!(today(&mut window), ["+1,888"], "at width {width}");
        window.check("收支");
        window.click("只看花的");
        assert!(!window.shows("交了提莫的单子") && window.shows("开了第 8 块地") && window.shows("种子（2 次）"));
        assert_eq!(today(&mut window), ["-1,462"], "at width {width}");
        window.check("收支");
        window.click("全部");
        assert!(window.shows("交了提莫的单子") && window.shows("开了第 8 块地"));
        window.check("收支");
    }
}

#[test]
fn a_new_farm_has_no_amounts_yet() {
    for width in WIDTHS {
        let (farm, _worker) = farm(0, "甲");
        let mut window = Window::new(vec![farm], width);
        window.click("收支");
        assert!(window.shows("还没有收入。卖了东西、交了订单、领了奖励以后，赚在哪里、赚了多少都会记在这里。"));
        assert!(window.shows("还没有花费。买了东西以后，花在哪里、花了多少都会记在这里。"));
        assert!(window.shows("赚了多少、花了多少、什么时候，会一笔一笔列在这里。"));
        assert!(!window.shows("只看赚的"), "there is nothing to choose from");
        window.check("收支");
    }
}

#[test]
fn tells_when_a_choice_has_no_amounts() {
    let (farm, _worker) = farm(0, "甲");
    let state = farm.0.clone();
    let mut window = Window::new(vec![farm], 1450.0);
    window.click("收支");
    trade(&state, &[(minute(), TRADES[0]), (minute(), "钓鱼：钓到普通的鲫鱼（0.41 kg），卖了 0 金币")]);
    window.click("只看赚的");
    assert!(window.shows("还没有赚到金币。") && !window.shows("种子"));
    window.click("只看花的");
    assert!(!window.shows("还没有花过金币。") && window.shows("种子"));
    assert!(!window.texts().iter().any(|(t, _)| t.starts_with("钓到的鱼")), "nothing was paid for the fish");
}

#[test]
fn farms_are_compared_by_the_same_amounts() {
    let ((mut window, _state, _worker), (second, _second_worker)) = (accounts(1450.0), farm(1, "乙"));
    trade(&second.0, &[(now() as i64, TRADES[0]), (now() as i64, TRADES[2])]);
    window.app.farms.push(FarmView::new(second.0, second.1));
    window.click("只看赚的");
    window.click("乙");
    assert!(window.shows("卖出小麦 ×12") && !window.shows("种子"), "only what came in, like on the farm before");
}

#[test]
fn looks_after_several_farms() {
    let ((first, _first_worker), (second, second_worker)) = (farm(0, "甲"), farm(1, "乙"));
    let mut window = Window::new(vec![first, second], 1060.0);
    window.click("乙");
    assert_eq!(window.app.current, 1);

    // At level 9 the player is told about better animals, until they have read it.
    assert!(!window.shows("可以换锋喙鸟了"));
    lock(&window.app.farms[1].state).level = 9;
    assert!(window.shows("可以换锋喙鸟了"));
    window.click("知道了");
    assert!(!window.shows("可以换锋喙鸟了"));
    assert!(lock(&window.app.farms[1].state).config.raptor_notice_read);
    while second_worker.try_recv().is_ok() {} // Changed settings wake the worker

    // One more farm starts with the same switches, but with nobody on its list.
    window.click("+ 加农场");
    assert_eq!((window.app.farms.len(), window.app.current), (3, 2));
    let config = lock(&window.app.farms[2].state).config.clone();
    assert!(config.dive && config.farm_url.is_empty());
    assert!(config.never_steal.is_empty() && config.asked.is_empty() && config.not_friends.is_empty(), "these belong to the other farm");
    window.app.farms[2].link = "https://farm/甲/".into();
    window.click("保存链接");
    assert!(window.shows("这个农场已经加过了"));
    assert!(lock(&window.app.farms[2].state).config.farm_url.is_empty());
    window.click("不加了");
    assert_eq!((window.app.farms.len(), window.app.current), (2, 1));

    // A farm goes only after a second, separate click, and its worker is told.
    window.click("设置");
    window.click("移除这个农场");
    window.click("再点一次，从应用里移除");
    assert_eq!(window.app.farms.len(), 2, "a double click is not enough");
    std::thread::sleep(CONFIRM_DELAY + Duration::from_millis(50));
    assert_eq!(second_worker.try_recv(), Err(TryRecvError::Empty));
    window.click("再点一次，从应用里移除");
    assert_eq!(window.app.farms.len(), 1);
    assert_eq!(second_worker.try_recv(), Err(TryRecvError::Disconnected));
    window.click("设置");
    assert!(window.shows("甲") && !window.shows("移除这个农场"));
}

#[test]
fn the_settings_tell_about_new_versions() {
    let new = || Release::of("99.0.0");
    let seen = |stage: Stage, auto: bool, hurry: bool| {
        let ((state, wake), _worker) = farm(0, "甲");
        let mut window = Window::new(vec![(state, wake)], 820.0);
        window.app.updates = Updates::at(stage, auto).0;
        if hurry {
            window.app.updates.take();
        }
        window.click("设置");
        window.check("设置");
        assert!(window.shows(&format!("版本 {VERSION}")) && window.shows("更新说明"));
        let texts: Vec<String> = window.texts().into_iter().map(|(text, _)| text).collect();
        let buttons = ["检查更新", "更新到 99.0.0", "现在换上"].into_iter().filter(|button| texts.iter().any(|text| text == button)).collect::<Vec<_>>();
        (texts, buttons)
    };
    let says = |(texts, buttons): (Vec<String>, Vec<&'static str>), words: &str, expected: &[&str]| {
        assert!(texts.iter().any(|text| text == words), "no {words} in {texts:?}");
        assert_eq!(buttons, expected, "{words}");
    };
    says(seen(Stage::Latest(None), true, false), "还没检查过有没有新版。", &["检查更新"]);
    let (_, time) = thefts::local(minute());
    says(seen(Stage::Latest(Some(minute())), true, false), &format!("今天 {time} 看过，这是最新版。"), &["检查更新"]);
    says(seen(Stage::Looking, true, false), "正在检查…", &[]);
    says(seen(Stage::Found(new()), false, false), "有新版 99.0.0。", &["更新到 99.0.0"]);
    says(seen(Stage::Loading(new()), true, false), "正在下载 99.0.0…", &[]);
    let waits = "99.0.0 已经下载好。窗口收进托盘后，或者你 5 分钟没碰电脑时，就换上。";
    says(seen(Stage::Ready(new()), true, false), waits, &["现在换上"]);
    says(seen(Stage::Ready(new()), false, false), "99.0.0 已经下载好。", &["现在换上"]);
    says(seen(Stage::Ready(new()), true, true), "农场做完手上的事，就换上 99.0.0。", &[]);
    says(seen(Stage::TakenOver, true, false), "正在换上新版。", &[]);
    says(seen(Stage::Failed("没能检查更新：网络问题".into()), true, false), "没能检查更新：网络问题", &["检查更新"]);
    let stopped = "99.0.0 在这台电脑上没能用，先不自动下载了。想再试，就点「检查更新」";
    says(seen(Stage::Failed(stopped.into()), true, false), stopped, &["检查更新"]);
}

#[test]
fn the_player_decides_about_new_versions() {
    let ((state, wake), worker) = farm(0, "甲");
    let mut window = Window::new(vec![(state, wake)], 820.0);
    let mut at = |stage: Stage, auto: bool, click: &str| {
        let (updates, asked) = Updates::at(stage, auto);
        window.app.updates = updates;
        window.click("设置");
        let place = window.texts().into_iter().find(|(text, _)| text.starts_with(click)).unwrap_or_else(|| panic!("no {click}")).1;
        window.click_at(place.center());
        let updates = &window.app.updates;
        (asked.try_iter().collect::<Vec<_>>(), updates.is_auto(), updates.in_a_hurry())
    };
    let file = home::file("update.json");
    let _ = std::fs::remove_file(&file);
    let new = || Release::of("99.0.0");
    assert_eq!(at(Stage::default(), true, "检查更新"), (vec![Ask::Look], true, false));
    assert_eq!(at(Stage::Found(new()), false, "更新到 99.0.0"), (vec![Ask::Load], false, true));
    assert_eq!(at(Stage::Ready(new()), true, "现在换上"), (vec![Ask::Load], true, true));
    assert!(!file.exists(), "nothing was changed yet");
    assert_eq!(at(Stage::default(), true, "自动更新"), (vec![], false, false));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"auto\":false}");
    assert_eq!(at(Stage::default(), false, "自动更新"), (vec![Ask::Look], true, false), "it looks at once");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"auto\":true}");
    let _ = std::fs::remove_file(&file);
    assert!(worker.try_recv().is_err(), "the farm has nothing to do with it");
}

#[test]
fn a_new_version_waits_until_every_farm_is_at_rest() {
    let ((first, first_worker), (second, second_worker)) = (farm(0, "甲"), farm(1, "乙"));
    let states = [first.0.clone(), second.0.clone()];
    let window = Window::new(vec![first, second], 1060.0);
    let rest = |farm: usize| lock(&states[farm]).resting = true;
    let leaving = || states.iter().map(|state| lock(state).leaving).collect::<Vec<_>>();
    assert!(!window.app.all_rest(false));
    assert!(first_worker.try_recv().is_err(), "nobody is woken for nothing");

    assert!(!window.app.all_rest(true));
    assert_eq!(leaving(), [true, true]);
    assert!(first_worker.try_recv().is_ok() && second_worker.try_recv().is_ok(), "they would sleep on for a minute");
    rest(0);
    assert!(!window.app.all_rest(true), "the second one still does something");
    rest(1);
    assert!(window.app.all_rest(true));

    // The player came back, so it did not happen.
    while first_worker.try_recv().is_ok() {}
    window.app.all_rest(false);
    assert_eq!(leaving(), [false, false]);
    assert!(first_worker.try_recv().is_ok(), "it goes on at once");

    // A worker that broke does nothing any more. That must not keep the version away that repairs it.
    lock(&states[1]).resting = false;
    drop(second_worker);
    window.app.all_rest(true);
    assert!(window.app.all_rest(true));
}

#[test]
fn the_player_chooses_the_language() {
    let (farm, _worker) = busy_farm(0, "甲");
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("设置");
    window.click("한국어");
    assert!(window.shows("설정") && window.shows("한눈에 보기") && window.shows("농장 링크") && !window.shows("设置"));
    window.commands.clear();
    window.click("English");
    assert!(window.shows("Settings") && window.shows("Overview") && window.shows("Farm link"));
    let title = |command: &egui::ViewportCommand| matches!(command, egui::ViewportCommand::Title(title) if title == "Farm Helper");
    assert!(window.commands.iter().any(title), "the title follows: {:?}", window.commands);
    let file = home::file("language.json");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "\"English\"", "the next start knows it");
    window.click("中文");
    assert!(window.shows("设置") && window.shows("总览"));
    std::fs::remove_file(file).unwrap();
}

#[test]
fn the_language_can_be_chosen_before_there_is_a_farm() {
    let (farm, _worker) = farm(0, "");
    lock(&farm.0).config.farm_url.clear();
    for language in Language::ALL {
        lang::choose(language);
        let mut window = Window::new(vec![(farm.0.clone(), farm.1.clone())], 820.0);
        assert!(["中文", "English", "한국어"].iter().all(|name| window.shows(name)));
        assert!(window.shows(&say("粘贴你的农场链接就能开始")));
        window.check("粘贴你的农场链接就能开始");
    }
}

/// Exchanges what is made up for these tests, and all names of players, for words that show at once what was not translated.
fn foreign(text: &str) -> String {
    const WORDS: [(&str, &str); 14] = [
        ("一个名字特别特别长长到一行里怎么也放不下的陌生人", "Somebody with a name too long for a line"),
        ("另一个名字特别特别长长到一行里怎么也放不下的邻居", "Another one with a name too long for it"),
        ("一个名字特别特别长长到一行里怎么也放不下的邻居", "Neighbor with a name too long for a line"),
        ("一座名字特别特别长长到一行里怎么也放不下的农场", "Farm with a name much too long for a line"),
        ("名字特别特别长的金色魄罗", "金色魄罗"),
        ("撒在生长中的作物上，剩余时间 -30%，每茬限用一次", "撒在生长中的作物上，剩余时间 -30%，最多省 3 小时，每茬限用一次"),
        ("甲的农场", "Farm of Abe"), ("丙的农场", "Farm of Cat"), ("甲", "Abe"), ("乙", "Bob"), ("丙", "Cat"), ("丁", "Dan"), ("戊", "Eve"),
        ("小满", "Fay"),
    ];
    WORDS.iter().fold(text.to_owned(), |text, (old, new)| text.replace(old, new))
}

/// The busy farm among foreigners. Whatever is still Chinese in its window was not translated.
fn foreign_farm() -> ((State, Sender<()>), Receiver<()>) {
    let (farm, worker) = busy_farm(0, "Abe");
    let mut shared = lock(&farm.0);
    let (game, catalog) = game();
    let changed = |value: &Value| serde_json::from_str::<Value>(&foreign(&value.to_string())).unwrap();
    shared.menu = crate::menu::sections(&changed(&game), &changed(&catalog), &wheat());
    shared.neighbors[0].label = foreign(&shared.neighbors[0].label);
    shared.pens.iter_mut().for_each(|pen| pen.name = foreign(&pen.name));
    shared.costs.iter_mut().for_each(|cost| cost.what = foreign(&cost.what));
    shared.incomes.iter_mut().for_each(|income| income.what = foreign(&income.what));
    let time = now() as i64;
    let stolen = ["偷菜：从 Fay 家偷了 3 个玉米", "偷菜：从 Neighbor with a name too long for a line 家偷了 1 个海克斯果"];
    shared.thefts = [86_400 * 9, 0].iter().zip(stolen).map(|(ago, text)| Theft::read(time - ago, text).unwrap()).collect();
    for text in stolen.iter().copied().chain(TRADES) {
        shared.log.push_front(format!("{}|{}", time - 86_400, foreign(text)));
    }
    shared.config.swap_animals = false;
    (shared.level, shared.stolen, shared.bitten, shared.upgrades) = (9, 12, 1, "沃土 11   丰收 6   牧草 0".into());
    drop(shared);
    (farm, worker)
}

#[test]
fn everything_is_said_in_the_chosen_language() {
    let is_chinese = |chr: char| ('\u{3000}'..='\u{9fff}').contains(&chr) || ('\u{ff00}'..='\u{ffef}').contains(&chr);
    for language in [Language::English, Language::Korean] {
        lang::choose(language);
        for (number, width) in (820..=1900).step_by(60).enumerate() {
            let (farm, _worker) = foreign_farm();
            for status in ["运行中", "正在偷菜…", "出错：收获：农场暂时连不上，过一会儿再试"] {
                lock(&farm.0).status = status.into();
                lock(&farm.0).big_fish = status == "运行中";
                let mut window = Window::new(vec![farm.clone()], width as f32).scaled(number);
                // Everything on the pages is the same in the other states.
                for page in EVERY_PAGE.iter().take(if status == "运行中" { EVERY_PAGE.len() } else { 1 }) {
                    window.click(&say(page));
                    window.unfold();
                    window.check(page);
                    let left = window.texts().into_iter().find(|(text, _)| text.contains(is_chinese) && text != "中文");
                    assert_eq!(left, None, "{language:?} on {page} at width {width}");
                }
            }
        }
    }
}

#[test]
fn names_of_players_stay_as_they_are() {
    lang::choose(Language::English);
    let (farm, _worker) = busy_farm(0, "面包");
    let (game, catalog) = game();
    let game: Value = serde_json::from_str(&game.to_string().replace("甲的农场", "胡萝卜").replace("乙", "蓝莓").replace("丁", "西瓜")).unwrap();
    lock(&farm.0).menu = crate::menu::sections(&game, &catalog, &wheat());
    lock(&farm.0).neighbors[0].label = "胡萝卜".into();
    lock(&farm.0).thefts = vec![Theft::read(now() as i64, "偷菜：从 玉米 家偷了 2 个玉米").unwrap()];
    let mut window = Window::new(vec![farm], 1900.0);
    assert!(window.shows("面包"), "the own farm");
    window.click("Neighbors");
    window.unfold();
    assert!(window.shows("胡萝卜") && window.shows("西瓜") && window.shows("玉米") && window.shows("Corn ×2"));
    window.click("Trade");
    window.unfold();
    assert!(window.shows("蓝莓"));
}

#[test]
fn the_words_around_a_field_are_one_sentence() {
    lang::choose(Language::English);
    let (farm, _worker) = busy_farm(0, "Abe");
    let mut window = Window::new(vec![farm], 1060.0);
    window.click("Neighbors");
    assert!(window.shows("After each plot, wait") && window.shows("to") && window.shows("seconds"), "{:?}", window.texts());
}

#[test]
fn a_long_name_gets_smaller_before_it_is_cut_off() {
    lang::choose(Language::English);
    let (farm, _worker) = busy_farm(0, "Abe");
    lock(&farm.0).machines[0].ready_at = Some(now() + 8_400.0);
    for width in (820..=1900).step_by(20) {
        let mut window = Window::new(vec![farm.clone()], width as f32);
        assert!(window.shows("2h 20m") && window.shows("Strawberry jam"), "at width {width}: {:?}", window.texts());
    }
}

#[test]
fn the_fonts_have_every_character() {
    let tables = [include_str!("../lang/app.txt"), include_str!("../lang/game.txt"), include_str!("../lang/names.txt")];
    for (column, language) in Language::ALL.into_iter().enumerate() {
        lang::choose(language);
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let words = tables.iter().flat_map(|table| table.lines()).filter_map(|line| line.split(" | ").nth(column));
        let words: Vec<&str> = words.chain(["中文 English 한국어", "甲的农场 0123456789"]).collect();
        for font in [regular(BODY), bold(BODY)] {
            ctx.fonts(|fonts| words.iter().for_each(|text| assert!(fonts.has_glyphs(&font, text), "{language:?}: {text}")));
        }
    }
}

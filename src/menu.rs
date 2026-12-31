//! Turns the game state into the list of things the player can do now.
//!
//! The window shows the list as buttons. `plan` sends the same kind of requests on its own.

use crate::autos::Auto;
use crate::bot::{Config, Crop};
use crate::club;
use crate::dive;
use crate::eta::{self, Served, Time};
use crate::folk::{self, Errand, Town};
use crate::friends;
use crate::market;
use crate::plan::{self, best_hero, outlook, pairs, SAME_KIND};
use crate::thefts;
use crate::wild;
use crate::worth::{Step, Worth, DAY, GAP};
use crate::zaun;
use serde_json::{json, Value};
use std::collections::HashMap;

const LOCKED_ANIMALS: usize = 3; // How many animals of later levels are listed
const LISTED_CROPS: usize = 8; // The best ones are enough to compare
/// The row that tells when the ship comes or leaves.
pub const SHIP: &str = "货船";
const CLUB: &str = "公会订单";
/// The part that compares the crops.
pub const CROPS: &str = "种什么赚得多";
pub const FRIENDS: &str = "好友";
pub const RIFT: &str = "峡谷狂潮";
pub const TOWNSFOLK: &str = "镇民";
pub const ZAUN: &str = "祖安";

/// One message to the game.
#[derive(Clone, PartialEq, Debug)]
pub struct Request {
    pub name: String,
    pub route: &'static str,
    pub body: Value,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Free and worth doing now. The app does it itself while this switch is on.
    Todo(Auto),
    /// Free, but a matter of taste.
    Option,
    /// Spends or gives away something, so the button asks again first.
    Spend,
    /// Not possible now. The button is gray.
    Blocked,
    /// Not possible now, and the label says why.
    Reason,
}

pub struct Choice {
    pub label: String,
    /// `None` when it cannot be done now.
    pub request: Option<Request>,
    pub kind: Kind,
}

impl Choice {
    pub fn is_todo(&self, config: &Config) -> bool {
        matches!(self.kind, Kind::Todo(auto) if !auto.works(config))
    }
}

/// When a row is folded away below the others.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fold {
    Never,
    /// One of many offers, while it is not possible.
    Impossible,
    /// Somebody on a long list that is seldom needed.
    Always,
}

pub struct Row {
    pub name: String,
    /// The name is the one of a player, which is the same in every language.
    pub of_player: bool,
    pub detail: String,
    pub choices: Vec<Choice>,
    pub fold: Fold,
}

impl Row {
    /// Whether there is something worth doing now that the app leaves to the player.
    pub fn is_todo(&self, config: &Config) -> bool {
        self.choices.iter().any(|c| c.is_todo(config))
    }

    pub fn is_folded(&self) -> bool {
        match self.fold {
            Fold::Never => false,
            Fold::Impossible => self.choices.iter().all(|c| c.request.is_none()),
            Fold::Always => true,
        }
    }
}

/// The game lists its items either by id or one after the other.
pub fn item_info<'a>(catalog: &'a Value, id: &str) -> &'a Value {
    let found = match &catalog["items"] {
        Value::Object(map) => map.get(id),
        other => list(other).find(|i| i["id"] == id),
    };
    found.unwrap_or(&Value::Null)
}

/// What can be done in one part of the farm.
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

pub fn number(value: &Value) -> i64 {
    value.as_f64().unwrap_or(0.0) as i64
}

pub fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub fn is_true(value: &Value) -> bool {
    value.as_bool().unwrap_or(false)
}

/// A number with a comma after the thousands.
pub fn grouped(number: i64) -> String {
    let digits = number.abs().to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    if number < 0 { format!("-{text}") } else { text }
}

fn gold(amount: i64) -> String {
    format!("{} 金币", grouped(amount))
}

pub fn act(name: impl Into<String>, body: Value) -> Request {
    Request { name: name.into(), route: "/act", body }
}

fn row(name: impl Into<String>, detail: impl Into<String>, choices: Vec<Choice>) -> Row {
    Row { name: name.into(), of_player: false, detail: detail.into(), choices, fold: Fold::Never }
}

fn offer(name: impl Into<String>, detail: impl Into<String>, choices: Vec<Choice>) -> Row {
    Row { fold: Fold::Impossible, ..row(name, detail, choices) }
}

fn can(auto: Auto, label: impl Into<String>, request: Request) -> Choice {
    Choice { label: label.into(), request: Some(request), kind: Kind::Todo(auto) }
}

fn option(label: impl Into<String>, request: Request) -> Choice {
    Choice { label: label.into(), request: Some(request), kind: Kind::Option }
}

fn ask(label: impl Into<String>, request: Request) -> Choice {
    Choice { label: label.into(), request: Some(request), kind: Kind::Spend }
}

fn cannot(reason: impl Into<String>) -> Choice {
    Choice { label: reason.into(), request: None, kind: Kind::Reason }
}

fn when(possible: bool, choice: Choice) -> Choice {
    if possible || choice.request.is_none() { choice } else { Choice { request: None, kind: Kind::Blocked, ..choice } }
}

fn wait_text(seconds: f64) -> String {
    minutes_text((seconds / 60.0).ceil().max(1.0) as i64)
}

pub fn minutes_text(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, _) => format!("{minutes} 分钟"),
        (hours, 0) => format!("{hours} 小时"),
        (hours, rest) => format!("{hours} 小时 {rest} 分"),
    }
}

/// Every reward that can be claimed right now.
pub fn rewards(game: &Value, catalog: &Value) -> Vec<Request> {
    let me = &game["me"];
    let mut found = Vec::new();
    let mut claim = |what: &str, body: Value| found.push(act(format!("领奖励（{what}）"), body));
    if me["checkin"]["done"] == false {
        claim("签到", json!({"action": "checkin"}));
    }
    let tasks = &me["tasks"];
    for task in list(&tasks["list"]).filter(|t| t["done"] == false && number(&t["have"]) >= number(&t["need"])) {
        claim(text(&task["text"]), json!({"action": "task_claim", "i": task["i"]}));
    }
    if tasks["bonus"] == false && list(&tasks["list"]).count() > 0 && list(&tasks["list"]).all(|t| is_true(&t["done"])) {
        claim("每日宝箱", json!({"action": "task_bonus"}));
    }
    if number(&me["newbie"]["ready"]) > 0 {
        claim("新手任务", json!({"action": "newbie_claim", "id": "all"}));
    }
    for goal in list(&me["ach"]).filter(|a| number(&a["need"]) > 0 && number(&a["have"]) >= number(&a["need"])) {
        let name = list(&catalog["achievements"]).find(|a| a["id"] == goal["id"]).map_or("成就", |a| text(&a["name"]));
        claim(name, json!({"action": "claim", "ach": goal["id"]}));
    }
    let event = &me["event"];
    let tier = &event["tiers"][number(&event["claimed"]) as usize];
    if tier.is_object() && number(&event["score"]) >= number(&tier["need"]) {
        claim("本周活动", json!({"action": "event_claim"}));
    }
    if number(&event["last"]["gold"]) > 0 {
        claim("上周活动名次", json!({"action": "event_prize"}));
    }
    for set in list(&me["museum"]["sets"]).filter(|s| is_true(&s["done"]) && !is_true(&s["claimed"])) {
        claim(text(&set["name"]), json!({"action": "museum_claim", "set": set["id"]}));
    }
    if number(&me["pet_gifts"]) > 0 {
        claim("宠物礼物", json!({"action": "pet_gift"}));
    }
    // The fountain of the town grants a wish every day, its town hall gives something every week.
    let town = &game["town"];
    if is_true(&town["wish"]) && list(&town["done"]).any(|work| work == "square") {
        claim("每日许愿", json!({"action": "town_wish"}));
    }
    if is_true(&town["supply"]) {
        claim("镇民补给", json!({"action": "town_supply"}));
    }
    // The lift of the other town brings a basket every day, and clear air a present.
    let zaun = &game["zaun"];
    if is_true(&zaun["lift"]) && list(&zaun["done"]).any(|work| work == "z_lift") {
        claim("升降机的货篮", json!({"action": "z_lift"}));
    }
    if is_true(&zaun["pump"]["city"]["can"]) {
        claim("清风礼包", json!({"action": "pump_gift"}));
    }
    if number(&game["mail"]["gifts"]) > 0 {
        let body = json!({"op": "claim"});
        found.push(Request { name: "领奖励（信箱）".into(), route: "/mail", body });
    }
    // The game already tells who gave enough before the order is full.
    for club in list(&game["clubs"]).filter(|c| is_true(&c["done"]) && is_true(&c["can_claim"]) && !is_true(&c["claimed"])) {
        let body = json!({"op": "claim", "guild": club["guild"]});
        found.push(Request { name: "领奖励（公会）".into(), route: "/club", body });
    }
    found
}

pub fn needs(order: &Value) -> impl Iterator<Item = (&String, i64)> {
    order.as_object().into_iter().flatten().map(|(item, count)| (item, number(count)))
}

pub fn ready_animals(me: &Value, now: f64) -> usize {
    let ready = |p: &&Value| is_true(&p["ready"]) || p["ready_at"].as_f64().is_some_and(|t| t <= now);
    list(&me["pens"]).filter(|p| p.is_object() && !is_true(&p["baby"])).filter(ready).count()
}

pub fn waiting_animals(me: &Value, now: f64, field: &str) -> usize {
    let hatched = |p: &&Value| p["hatch_at"].as_f64().is_none_or(|t| t <= now);
    let missing = |p: &&Value| p[field].is_null() || p[field] == false;
    list(&me["pens"]).filter(|p| p.is_object()).filter(hatched).filter(missing).count()
}

pub fn ready_crafts(me: &Value, now: f64) -> usize {
    let ready = |s: &&Value| is_true(&s["ready"]) || s["ready_at"].as_f64().is_some_and(|t| t <= now);
    list(&me["workshop"]["slots"]).filter(|s| s.is_object()).filter(ready).count()
}

/// A pen or a machine, for the picture of the farm.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Place {
    /// The animal or the recipe. Empty when nothing is there.
    pub id: String,
    pub name: String,
    pub since: f64,
    /// `None` while the animal is hungry.
    pub ready_at: Option<f64>,
    /// Young animals do not give anything yet.
    pub young: bool,
}

fn places(all: &Value, names: &Value, what: &str, since: &str) -> Vec<Place> {
    let place = |place: &Value| {
        let (id, young) = (text(&place[what]), is_true(&place["baby"]));
        let name = list(names).find(|n| n["id"] == id).map_or(id, |n| text(&n["name"]));
        let name = if young { format!("{name}幼崽") } else { name.to_owned() };
        Place { id: id.into(), name, since: place[since].as_f64().unwrap_or(0.0), ready_at: place["ready_at"].as_f64(), young }
    };
    list(all).map(place).collect()
}

pub fn pens(game: &Value, catalog: &Value) -> Vec<Place> {
    places(&game["me"]["pens"], &catalog["animals"], "animal", "fed_at")
}

pub fn machines(game: &Value, catalog: &Value) -> Vec<Place> {
    places(&game["me"]["workshop"]["slots"], &catalog["recipes"], "recipe", "at")
}

struct Lister<'a> {
    game: &'a Value,
    me: &'a Value,
    catalog: &'a Value,
    items: HashMap<&'a str, (&'a str, i64)>,
    now: f64,
    gold: i64,
    level: i64,
    config: &'a Config,
    worth: Worth<'a>,
}

/// What a plot, a machine and a pen earn in a minute while no order needs them.
pub fn usual_income(game: &Value, catalog: &Value, config: &Config) -> String {
    let (me, worth) = (&game["me"], Worth::new(&game["me"], catalog, config));
    let name = |thing: &Value| item_info(catalog, text(&thing["id"]))["name"].as_str().unwrap_or("?").to_owned();
    let plot = worth.filler().map(|crop| format!("每块地 {:.2} 金币（{}）", worth.plot, name(crop)));
    let made = worth.made.filter(|_| list(&me["workshop"]["slots"]).count() > 0);
    let machine = made.map(|recipe| format!("每台机器 {:.2}（{}）", worth.machine, name(recipe)));
    let pen = list(&me["pens"]).any(Value::is_object).then(|| format!("每个栏位 {:.2}", worth.pen));
    [plot, machine, pen].into_iter().flatten().collect::<Vec<_>>().join("，")
}

/// When the game takes orders again after the daily limit is used up.
fn next_day(game: &Value) -> String {
    game["day_end"].as_f64().map_or("明天".into(), |end| format!("{} ", thefts::local(end as i64).1))
}

/// What is left of the daily limit for orders, if the game tells.
pub fn day_limit(game: &Value) -> String {
    let me = &game["me"];
    if me["day_value_left"].is_null() {
        return String::new();
    }
    let left = format!("还剩 {}/{} 点", number(&me["day_value_left"]), number(&me["day_value_max"]));
    format!("{}，{}恢复", if eta::used_up(me) { "用完了" } else { &left }, next_day(game))
}

/// Every crop with what a plot earns with it: first the one that the app would plant, then the best ones. Those of a later
/// level come last.
pub fn crops(game: &Value, catalog: &Value, config: &Config) -> Vec<Crop> {
    let crop = |(c, rate): (&Value, f64)| Crop { id: text(&c["id"]).into(), name: text(&c["name"]).into(), level: number(&c["level"]), rate };
    let worth = Worth::new(&game["me"], catalog, config);
    let mut open = worth.crops();
    open.sort_by_key(|(c, _)| worth.choice() != Some(*c)); // Keeps the order of the others
    let locked = list(&catalog["crops"]).filter(|c| number(&c["level"]) > number(&game["me"]["level"]));
    open.into_iter().chain(locked.map(|c| (c, 0.0))).map(crop).collect()
}

/// What the plots, machines and pens earn in a minute that an order needs.
fn per_minute(rates: [f64; 3]) -> String {
    let needed = ["每块地", "每台机器", "每个栏位"].into_iter().zip(rates).filter(|(_, rate)| *rate > 0.0);
    let texts = needed.enumerate().map(|(i, (place, rate))| match i {
        0 => format!("{place}每分钟 {rate:.2} 金币"),
        _ => format!("{place} {rate:.2}"),
    });
    texts.collect::<Vec<_>>().join("，")
}

/// How long an order takes, and whether that pays off. The daily limit is free again in `next_day` seconds.
fn prospects(served: &Served, game: &Value) -> String {
    let made = match served.time {
        Time::In(seconds) if served.tomorrow => format!("大约 {}做好", wait_text(seconds)),
        Time::In(seconds) => format!("大约还要 {}", wait_text(seconds)),
        _ => String::new(),
    };
    let turn = if served.tomorrow {
        let limit = if eta::used_up(&game["me"]) { "用完了" } else { "先给更赚的单" };
        format!("今天的额度{limit}，{}恢复后交", next_day(game))
    } else if served.last && served.time == Time::Now {
        "占的额度最多，等别的单先交，今天最后交".into()
    } else if served.time == Time::Now && served.share > game["me"]["day_value_left"].as_f64().map_or(f64::INFINITY, |left| left.max(0.0)) {
        // The app has tried to hand it over already.
        format!("超出今天剩下的额度，游戏不收的话，{}恢复后交", next_day(game))
    } else {
        String::new()
    };
    let small = if served.gain < served.share * eta::SHARE_WORTH { "小" } else { "一般" };
    let profit = match served.gain {
        _ if served.worthwhile => per_minute(served.rates),
        gain if gain < 0.0 => format!("不划算，少赚约 {:.0} 金币", -gain),
        gain if served.share > 0.0 => format!("赚头{small}，占 {:.0} 点额度只多赚 {gain:.0} 金币", served.share),
        gain => format!("赚头小，只多赚 {gain:.0} 金币"),
    };
    [made, turn, profit].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("，")
}

/// Lists every part of the farm.
pub fn sections(game: &Value, catalog: &Value, config: &Config) -> Vec<Section> {
    let mut items = HashMap::new();
    match &catalog["items"] {
        Value::Object(map) => {
            for (id, item) in map {
                items.insert(id.as_str(), (text(&item["name"]), number(&item["today"])));
            }
        }
        other => {
            for item in list(other) {
                items.insert(text(&item["id"]), (text(&item["name"]), number(&item["today"])));
            }
        }
    }
    let lister = Lister {
        game,
        me: &game["me"],
        catalog,
        items,
        now: game["now"].as_f64().unwrap_or(0.0),
        gold: number(&game["gold"]),
        level: number(&game["me"]["level"]),
        config,
        worth: Worth::new(&game["me"], catalog, config),
    };
    let section = |title, rows| Section { title, rows };
    let (orders, ship) = lister.orders();
    vec![
        section("菜地", lister.field()),
        section(CROPS, lister.crops()),
        section("采集和打扫", lister.gather()),
        section("牧场", lister.ranch()),
        section("宠物", lister.pets()),
        section("加工坊", lister.workshop()),
        section("配方", lister.recipes()),
        section("订单", orders),
        section("货船和公会", ship),
        section("仓库", lister.barn()),
        section("求购和摆摊", lister.trade()),
        section("商店", lister.shop()),
        section("钓鱼", lister.fishing()),
        section("鱼饵", lister.baits()),
        section("矿洞", lister.mine()),
        section("潜水", lister.dive()),
        section("挖宝", lister.maps()),
        section(RIFT, lister.rift()),
        section("峡谷强化", lister.rift_upgrades()),
        section("徽记商店", lister.rift_shop()),
        section(TOWNSFOLK, lister.folk()),
        section(ZAUN, lister.zaun()),
        section("邻居", lister.help()),
        section(FRIENDS, lister.friends()),
        section("奖励", lister.rewards()),
        section("升级", lister.upgrades()),
    ]
}

impl Lister<'_> {
    fn name<'b>(&'b self, item: &'b str) -> &'b str {
        self.items.get(item).map(|i| i.0).filter(|n| !n.is_empty()).unwrap_or(item)
    }

    fn has(&self, item: &str) -> i64 {
        number(&self.me["barn"][item])
    }

    /// A purchase button, or the reason it cannot be bought yet.
    fn buy(&self, prefix: &str, price: i64, level: i64, request: Request) -> Choice {
        if level > self.level {
            return cannot(format!("{level} 级解锁"));
        }
        when(price <= self.gold, ask(format!("{prefix}{}", gold(price)), request))
    }

    fn needs_text(&self, wanted: &Value) -> String {
        let part = |(item, count): (&String, i64)| format!("{} {}/{count}", self.name(item), self.has(item));
        needs(wanted).map(part).collect::<Vec<_>>().join("，")
    }

    fn enough(&self, wanted: &Value) -> bool {
        needs(wanted).all(|(item, count)| self.has(item) >= count)
    }

    /// Several goods with how many there are of each. `who` is the hero whose shards they are.
    fn goods_text(&self, goods: &Value, who: &str) -> String {
        let name = |id: &str| match id {
            "shard" => format!("{who}碎片"),
            "figure" => "小铜像".to_owned(),
            _ => match self.items.get(id) {
                Some((name, _)) => (*name).to_owned(),
                None => list(&self.catalog["supplies"]).find(|s| s["id"] == id).map_or(id, |s| text(&s["name"])).to_owned(),
            },
        };
        list(goods).map(|part| format!("{} ×{}", name(text(&part[0])), number(&part[1]))).collect::<Vec<_>>().join("、")
    }

    /// What the people of the towns want today, and how much they like the farm.
    fn folk(&self) -> Vec<Row> {
        let towns: Vec<Town> = Town::ALL.into_iter().filter(|town| town.folk(self.game).is_object()).collect();
        if towns.is_empty() {
            return vec![];
        }
        let all: Vec<_> = folk::jobs(self.game).collect();
        let (done, open): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, _, job)| is_true(&job["done"]));
        let detail = format!("做完 {} 件，一天最多 {} 件", done.len(), number(&self.catalog["folk"]["jobs_day"]));
        let mut rows = vec![row("今天的委托", detail, vec![])];
        // Those that the app would do come first.
        let (chosen, worthwhile) = (folk::errands(self.game, self.catalog, self.config), folk::worthwhile(self.game, self.catalog, self.config));
        let place = |among: &[Errand], who: &str| among.iter().position(|errand| errand.who == who);
        let mut open: Vec<_> = open.into_iter().map(|(town, who, job)| (place(&worthwhile, who).unwrap_or(usize::MAX), town, who, job)).collect();
        open.sort_by_key(|(place, ..)| *place);
        for (_, town, who, job) in open {
            let wish = match text(&job["k"]) {
                "bring" => format!("要 {} 个{}，你有 {} 个", number(&job["n"]), self.name(text(&job["item"])), self.has(text(&job["item"]))),
                "find" => format!("在镇上找 {} 样东西，找到 {} 样", list(&job["spots"]).count(), list(&job["got"]).count()),
                "word" => format!("给{}带句话", town.name(self.catalog, text(&job["to"]))),
                _ => "新的委托".to_owned(),
            };
            let name = format!("{}的委托", town.name(self.catalog, who));
            let choice = if place(&chosen, who).is_some() {
                let ready = job["k"] != "bring" || self.has(text(&job["item"])) >= number(&job["n"]);
                when(ready, can(Auto::Towns, "去做", Request { name: name.clone(), route: "/errand", body: json!({"who": who}) }))
            } else if folk::errands_left(self.game, self.catalog) == 0 {
                cannot("今天满了")
            } else {
                cannot(folk::judge(self.game, self.catalog, self.config, job).err().unwrap_or("先做别的"))
            };
            let mut detail = format!("{wish}。给 {}", gold(number(&job["gold"])));
            if let Some((_, cost)) = folk::goods(self.game, self.catalog, self.config, job).filter(|_| job["k"] == "bring") {
                detail += &format!("，货值 {}", gold(cost.round() as i64));
            }
            rows.push(row(name, detail, vec![choice]));
        }
        let visits = folk::visits(self.game, self.catalog, self.config, &outlook(self.game, self.catalog, self.config));
        let talks = visits.iter().filter(|visit| visit.talk).count();
        let mut gifts: Vec<(&str, i64)> = Vec::new();
        for item in visits.iter().filter_map(|visit| visit.gift) {
            match gifts.iter_mut().find(|(known, _)| *known == item) {
                Some((_, count)) => *count += 1,
                None => gifts.push((item, 1)),
            }
        }
        let gifts = gifts.iter().map(|(item, count)| format!("{} ×{count}", self.name(item))).collect::<Vec<_>>().join("、");
        let parts = [(talks > 0).then(|| format!("还能跟 {talks} 个人说话")), (!gifts.is_empty()).then(|| format!("送{gifts}"))];
        let around = Request { name: "说话和送礼".into(), route: "/folk", body: json!({}) };
        rows.push(match parts.into_iter().flatten().collect::<Vec<_>>().join("，") {
            nothing if nothing.is_empty() => row("说话和送礼", "今天都走过了", vec![]),
            detail => row("说话和送礼", detail, vec![can(Auto::Towns, "走一圈", around)]),
        });
        let mut friends = Vec::new();
        for town in towns {
            let (folk, rules) = (town.folk(self.game), town.rules(self.catalog));
            for (who, person) in rules["list"].as_object().into_iter().flatten() {
                let (points, name) = (number(&folk["p"][who]), text(&person["name"]));
                let next = list(&rules["hearts"]).map(number).zip(list(&rules["reward"])).find(|(need, _)| *need > points);
                let detail = match next {
                    Some((need, goods)) => {
                        let likes = list(&person["likes"]).map(|item| self.name(text(item))).collect::<Vec<_>>().join("、");
                        format!("好感 {points}，再有 {} 点送{}。喜欢{likes}", need - points, self.goods_text(goods, name))
                    }
                    None => format!("好感 {points}，满了"),
                };
                friends.push((-points, Row { fold: Fold::Always, ..row(name, detail, vec![]) }));
            }
        }
        friends.sort_by_key(|(points, _)| *points);
        rows.extend(friends.into_iter().map(|(_, row)| row));
        rows
    }

    /// What there is in the second town: the buildings, their games, and the shop.
    fn zaun(&self) -> Vec<Row> {
        let (zaun, rules) = (&self.game["zaun"], &self.catalog["zaun"]);
        if !zaun.is_object() {
            let level = number(&rules["level"]);
            return if level > self.level { vec![row(ZAUN, "", vec![cannot(format!("{level} 级解锁"))])] } else { vec![] };
        }
        let name = |id: &Value| list(&rules["works"]).find(|work| work["id"] == *id).map_or("", |work| text(&work["name"])).to_owned();
        let (done, all) = (list(&zaun["done"]).count(), list(&rules["works"]).count());
        let (now, next) = (&zaun["cur"], &zaun["next"]);
        let works = if now.is_object() {
            let percent = 100 * number(&now["got"]) / number(&now["need"]).max(1);
            format!("盖好 {done}/{all}，正在盖{}，进度 {percent}%", name(&now["id"]))
        } else if next.is_object() {
            format!("盖好 {done}/{all}，下一处是{}，还没开工", name(&next["id"]))
        } else {
            format!("{all} 处都盖好了")
        };
        let mut rows = vec![row("盖房子", works, vec![])];
        let moves = zaun::moves(self.game, self.catalog);
        let play = |game: &str, label: &str| {
            let next = moves.iter().find(|next| next.name == game).cloned();
            next.map(|next| can(Auto::Towns, label, Request { route: "/play", ..next })).into_iter().collect::<Vec<_>>()
        };
        let pay = |game: &Value| if is_true(&game["paid"]) { format!("{} 金币", number(&game["gold"])) } else { String::new() };
        let (lab, pump) = (&zaun["lab"], &zaun["pump"]);
        if lab.is_object() {
            let most = number(&rules["lab"]["tries"]);
            let wheels = format!("{} 个银轮和 1 瓶药剂", number(&rules["lab"]["wheel"][0]));
            let prize = [pay(lab), wheels].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("、");
            let detail = match text(&lab["state"]) {
                "new" => format!("今天还没配，能试 {most} 次。配成给 {prize}"),
                "play" => format!("试了 {}/{most} 次。配成给 {prize}", list(&lab["tries"]).count()),
                _ => "今天配完了".to_owned(),
            };
            rows.push(row(zaun::LAB, detail, play(zaun::LAB, if number(&lab["potion"]) > 0 { "拿药剂" } else { "试一次" })));
        }
        if pump.is_object() {
            let city = &pump["city"];
            let mut detail = format!("今天接通 {}/{} 局", number(&pump["no"]), number(&pump["max"]));
            if is_true(&pump["paid"]) {
                detail += &format!("，每局 {}", pay(pump));
            }
            let sky = match city["until"].as_f64().filter(|until| *until > self.now) {
                Some(until) => format!("现在放晴，还有 {}", wait_text(until - self.now)),
                None => format!("全城 {}/{} 局，满了就放晴，人人有礼包", number(&city["got"]), number(&city["goal"])),
            };
            rows.push(row(zaun::PUMP, format!("{detail}。{sky}"), play(zaun::PUMP, "接一局")));
        }
        if list(&zaun["done"]).any(|work| work == "z_lift") {
            rows.extend(self.token_shop(rules, &zaun["shop"]["buys"], "z_shop", "银轮换", |price| format!("{price} 个银轮")));
        }
        rows
    }

    fn rewards(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = rewards(self.game, self.catalog)
            .into_iter()
            .map(|r| {
                let name = r.name.trim_start_matches("领奖励（").trim_end_matches('）').to_owned();
                row(name, "可以领了", vec![can(Auto::Rewards, "领取", r)])
            })
            .collect();
        let tasks = &self.me["tasks"];
        for task in list(&tasks["list"]).filter(|t| number(&t["have"]) < number(&t["need"])) {
            let detail = format!("每日任务 {}/{}，{}", number(&task["have"]), number(&task["need"]), gold(number(&tasks["gold"])));
            rows.push(row(text(&task["text"]), detail, vec![cannot("还没完成")]));
        }
        let event = &self.me["event"];
        let tier = &event["tiers"][number(&event["claimed"]) as usize];
        if tier.is_object() && number(&event["score"]) < number(&tier["need"]) {
            let detail = format!("{}/{} 分，{}", number(&event["score"]), number(&tier["need"]), gold(number(&tier["gold"])));
            rows.push(row("本周活动", detail, vec![cannot("还没完成")]));
        }
        let donations = number(&self.me["museum"]["can"]);
        if donations > 0 {
            let give = act("捐博物馆", json!({"action": "museum_give", "key": "all"}));
            rows.push(row("博物馆", "捐出去的东西拿不回来", vec![ask(format!("捐 {donations} 样"), give)]));
        }
        rows
    }

    fn field(&self) -> Vec<Row> {
        let crop = self.worth.filler().map_or("", |crop| text(&crop["id"]));
        let plots: Vec<&Value> = list(&self.me["plots"]).collect();
        let ripe = |p: &Value| is_true(&p["ripe"]) || p["ready_at"].as_f64().is_some_and(|t| t <= self.now);
        let count = |test: &dyn Fn(&Value) -> bool| plots.iter().filter(|p| test(p)).count();
        let growing = |p: &Value| p["crop"].is_string() && !ripe(p);
        let ready = count(&|p| p["crop"].is_string() && ripe(p));
        let empty = count(&|p| !p["crop"].is_string());
        let dry = count(&|p| growing(p) && !is_true(&p["watered"]));
        let hungry = count(&|p| growing(p) && !is_true(&p["fertilized"]) && !is_true(&p["fert_full"]));
        let bags = number(&self.me["items"]["fertilizer"]);
        let all = |name: &str, action: &str| act(name, json!({"action": action, "plot": "all"}));
        let plant = act("播种", json!({"action": "plant", "plot": "all", "crop": crop}));
        let mut rows = vec![
            row("收获", format!("{ready} 块熟了"), vec![when(ready > 0, can(Auto::Harvest, "全部收", all("收获", "harvest")))]),
            row("播种", format!("{empty} 块空地，种{}", self.name(crop)), vec![when(empty > 0, can(Auto::Plant, "全部种", plant))]),
            row("浇水", format!("{dry} 块没浇"), vec![when(dry > 0, can(Auto::Water, "全部浇", all("浇水", "water")))]),
            row(
                "施肥",
                format!("{hungry} 块没施，有 {bags} 袋肥料"),
                vec![when(hungry > 0 && bags > 0, option("全部施", all("施肥", "fertilize")))],
            ),
        ];
        let next = &self.me["next_plot"];
        if next.is_object() {
            let buy = self.buy("", number(&next["price"]), number(&next["level"]), act("开地", json!({"action": "buy_plot"})));
            let detail = format!("现在 {} 块，多一块每天约多赚 {}", plots.len(), gold((self.worth.plot * DAY).round() as i64));
            rows.push(row("开地", detail, vec![buy]));
        }
        rows
    }

    /// What a plot earns with the best crops.
    fn crops(&self) -> Vec<Row> {
        let to_row = |(crop, rate): (&Value, f64)| {
            let round = self.worth.round(crop);
            let detail = format!("每分钟 {rate:.2} 金币，{}收 {:.1} 个", wait_text((round.minutes - GAP) * 60.0), round.goods);
            row(self.name(text(&crop["id"])), detail, vec![])
        };
        self.worth.crops().into_iter().take(LISTED_CROPS).map(to_row).collect()
    }

    /// The orders of the customers, and what the ship and the clubs ask for.
    fn orders(&self) -> (Vec<Row>, Vec<Row>) {
        let mut rows = Vec::new();
        let served = eta::serve(self.game, self.catalog, self.config);
        let time = |action: &'static str, slot: i64| {
            let Some(served) = eta::find(&served, action, slot) else { return String::new() };
            let told = match &served.time {
                Time::Never(item) => format!("做不了，{}现在出不了", self.name(item)),
                Time::Luck => "要碰运气，算不出多久".into(),
                Time::Now | Time::In(_) => prospects(served, self.game),
            };
            if told.is_empty() { told } else { format!("\n{told}") }
        };
        let pay = |pay: &Value| gold(number(pay));
        // The one that the farm works for first is on top.
        let normal = list(&self.me["orders"]).filter(|o| is_true(&o["ready"])).map(|o| (o, "deliver"));
        let daily = list(&self.me["daily"]).filter(|o| !is_true(&o["done"])).map(|o| (o, "deliver_daily"));
        let mut open: Vec<(&Value, &'static str)> = normal.chain(daily).collect();
        open.sort_by_key(|(order, action)| eta::position(&served, action, number(&order["slot"])));
        for (order, action) in open {
            let normal = action == "deliver";
            let (kind, name) = if normal { ("", "交订单") } else { ("今日加工单：", "交加工单") };
            let detail = format!("{kind}{}{}", self.needs_text(&order["items"]), time(action, number(&order["slot"])));
            let deliver = act(name, json!({"action": action, "slot": order["slot"], "id": order["id"]}));
            let possible = self.enough(&order["items"]) && !(normal && eta::used_up(self.me));
            let mut choices = vec![when(possible, can(Auto::Orders, "交货", deliver))];
            if normal {
                choices.push(ask("换一单", act("换订单", json!({"action": "skip_order", "slot": order["slot"]}))));
            }
            rows.push(row(pay(&order["gold"]), detail, choices));
        }
        for empty in list(&self.me["orders"]).filter(|o| !is_true(&o["ready"])) {
            let wait = wait_text(empty["at"].as_f64().unwrap_or(0.0) - self.now);
            rows.push(row("空着", format!("下一单还要 {wait}"), vec![]));
        }
        let (orders, mut rows, ship) = (rows, Vec::new(), &self.me["ship"]);
        if is_true(&ship["here"]) {
            for (i, load) in list(&ship["crates"]).enumerate().filter(|(_, c)| !is_true(&c["done"])) {
                let (item, need) = (text(&load["item"]), number(&load["n"]));
                let request = act("装船", json!({"action": "ship_load", "crate": i}));
                let choice = when(self.has(item) >= need, can(Auto::Orders, "装箱", request));
                let late = eta::find(&served, "ship_load", i as i64).is_some_and(|s| s.late && matches!(s.time, Time::In(_)));
                let time = if late { "\n赶不上开船".into() } else { time("ship_load", i as i64) };
                let detail = format!("{} {}/{need}{time}", self.name(item), self.has(item));
                rows.push(row(pay(&load["gold"]), detail, vec![choice]));
            }
            let full = list(&ship["crates"]).all(|c| is_true(&c["done"]));
            let send = can(Auto::Orders, "开船", act("开船", json!({"action": "ship_send"})));
            let leaves = wait_text(ship["leave_at"].as_f64().unwrap_or(0.0) - self.now);
            let detail = format!("{leaves}后离开，箱子都装满能开船，再给 {}", pay(&ship["bonus"]));
            rows.push(row(SHIP, detail, vec![when(full, send)]));
        } else if let Some(next) = ship["next_at"].as_f64() {
            rows.push(row(SHIP, format!("{}后到", wait_text(next - self.now)), vec![]));
        }
        let gifts = club::give(self.game, self.catalog, self.config, &mut outlook(self.game, self.catalog, self.config));
        for club in list(&self.game["clubs"]).filter(|c| !is_true(&c["done"])) {
            let share = match club::missing(club, &self.worth) {
                Some(0) => "，你交的够领奖了".to_owned(),
                Some(missing) => format!("。要交够 5% 才有份，你还差约 {}的货，交的时候也当场给钱", gold(missing)),
                None => "。要交够 5% 才有份，剩下要的货不够你凑了，这次没有奖".to_owned(),
            };
            let detail = format!("全服交了 {}/{} 个，交满后发奖{share}", number(&club["got"]), number(&club["need"]));
            rows.push(row(CLUB, detail, vec![]));
            for (item, missing) in club::open(club) {
                let count = self.has(item).min(missing);
                let gift = gifts.iter().find(|g| g.body["guild"] == club["guild"] && g.body["item"] == item);
                let choice = match gift {
                    Some(gift) => can(Auto::Club, format!("交 {} 个", number(&gift.body["count"])), gift.clone()),
                    None => when(count > 0, ask(format!("交 {count} 个"), club::gift(club, item, json!("all")))),
                };
                rows.push(row(CLUB, format!("还缺 {missing} 个{}，你有 {} 个", self.name(item), self.has(item)), vec![choice]));
            }
        }
        (orders, rows)
    }

    /// What the player asks for and offers now, and what others ask for. What pays off comes first.
    fn trade(&self) -> Vec<Row> {
        let priced = |entry: &Value| format!("{} ×{}，每个 {}", self.name(text(&entry["item"])), number(&entry["n"]), gold(number(&entry["price"])));
        let mut rows = Vec::new();
        for (slot, want) in list(&self.me["wants"]).enumerate().filter(|(_, w)| w.is_object()) {
            let cancel = act("撤掉求购", json!({"action": "want_cancel", "slot": slot}));
            rows.push(row("求购", format!("{}，收到 {} 个", priced(want), number(&want["got"])), vec![option("撤掉", cancel)]));
        }
        for (slot, offer) in list(&self.me["stall"]).enumerate().filter(|(_, o)| o["item"].is_string()) {
            let take = act("从摊上领回", json!({"action": "stall_take", "slot": slot}));
            rows.push(row("我的摊", priced(offer), vec![option("领回", take)]));
        }
        let sales = market::sales(self.game, self.catalog, self.config, &mut outlook(self.game, self.catalog, self.config));
        let mut others = Vec::new();
        for want in list(&self.game["wants_market"]).filter(|w| w["pid"] != self.me["pid"]) {
            let item = text(&want["item"]);
            let (has, shop) = (self.has(item), self.items.get(item).map_or(0, |i| i.1));
            let label = |count: i64| format!("卖 {count} 个 {}", gold(market::received(self.catalog, want, count)));
            let good = sales.iter().find(|s| s.body["pid"] == want["pid"] && s.body["slot"] == want["slot"]);
            let choice = match (good, has.min(number(&want["n"]))) {
                (Some(sale), _) => can(Auto::SellWanted, label(number(&sale.body["count"])), sale.clone()),
                (None, 0) => cannot("你没有"),
                (None, count) => ask(label(count), market::sale(self.catalog, want, count)),
            };
            let mut detail = format!("要{}，商店 {shop}，你有 {has} 个", priced(want));
            let made = self.made_for(want);
            if let Some(rate) = made {
                detail += &format!("，专门做每分钟 {rate:.2} 金币");
            }
            let fold = if made.is_some() { Fold::Never } else { Fold::Impossible };
            // First what can be sold now, then what earns most when it is made.
            let place = made.unwrap_or(if good.is_some() { f64::MAX } else { 0.0 });
            others.push((place, Row { of_player: true, fold, ..row(text(&want["name"]), detail, vec![choice]) }));
        }
        others.sort_by(|a, b| b.0.total_cmp(&a.0));
        rows.extend(others.into_iter().map(|(_, row)| row));
        rows
    }

    fn made_for(&self, want: &Value) -> Option<f64> {
        market::made_for(&self.worth, self.me, self.catalog, want).filter(|_| want["pid"] != self.me["pid"])
    }

    fn barn(&self) -> Vec<Row> {
        let mut stock: Vec<(&str, i64, i64)> = needs(&self.me["barn"])
            .filter(|(_, count)| *count > 0)
            .map(|(item, count)| (item.as_str(), count, self.items.get(item.as_str()).map_or(0, |i| i.1)))
            .collect();
        stock.sort_by_key(|(item, count, price)| (-count * price, *item));
        let to_row = |(item, count, price): (&str, i64, i64)| {
            let mut choices = Vec::new();
            if price > 0 {
                choices.push(ask(format!("全卖 {}", gold(count * price)), market::to_shop(self.catalog, item, json!("all"))));
            }
            if number(&self.catalog["mill"][item]) > 0 {
                let some = count.min(10);
                let mill = act("磨饲料", json!({"action": "mill", "item": item, "count": some}));
                choices.push(ask(format!("磨 {some} 个做饲料"), mill));
            }
            let detail = if price > 0 { format!("{count} 个，每个 {}", gold(price)) } else { format!("{count} 个") };
            row(self.name(item), detail, choices)
        };
        stock.into_iter().map(to_row).collect()
    }

    fn ranch(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let animals = |id: &Value| list(&self.catalog["animals"]).find(|a| a["id"] == *id);
        let star = |animal: &Value| animal["star"].as_i64().map_or(String::new(), |star| format!("{star} 星，"));
        let rules = &self.catalog["ranch"];
        let feed = self.has("feed");
        let all = |name: &str, action: &str| act(name, json!({"action": action, "pen": "all"}));
        if list(&self.me["pens"]).any(Value::is_object) {
            let ready = ready_animals(self.me, self.now);
            let unfed = waiting_animals(self.me, self.now, "fed_at");
            let unpatted = waiting_animals(self.me, self.now, "patted");
            rows.push(row(
                "全部动物",
                format!("{} 只", list(&self.me["pens"]).filter(|p| p.is_object()).count()),
                vec![
                    when(ready > 0, can(Auto::Animals, format!("收 {ready} 只"), all("收牧场", "collect"))),
                    when(unfed > 0 && feed > 0, can(Auto::Animals, format!("喂 {unfed} 只"), all("喂动物", "feed"))),
                    when(unpatted > 0, can(Auto::Animals, format!("摸 {unpatted} 只"), all("摸动物", "pat"))),
                ],
            ));
        }
        let buy_feed = |count: i64| {
            let request = act("买饲料", json!({"action": "buy_feed", "count": count}));
            self.buy(&format!("买 {count} 份 "), count * number(&self.catalog["feed_price"]), 1, request)
        };
        rows.push(row("饲料", format!("有 {feed} 份"), vec![buy_feed(10), buy_feed(50)]));
        for (i, pen) in list(&self.me["pens"]).enumerate().filter(|(_, p)| p.is_object()) {
            let name = animals(&pen["animal"]).map_or("动物", |a| text(&a["name"]));
            let young = is_true(&pen["baby"]);
            let name = if young { format!("{name}幼崽") } else { name.to_owned() };
            let detail = match pen["ready_at"].as_f64() {
                Some(time) if time > self.now => format!("{}后{}", wait_text(time - self.now), if young { "再喂" } else { "能收" }),
                Some(_) if !young => "能收了".into(),
                _ => "还没喂".into(),
            };
            let detail = if young {
                format!("{}长大 {}/{}，{detail}", star(pen), number(&pen["grow"]), number(&pen["grow_need"]))
            } else {
                format!("{}{detail}，每分钟 {:.2} 金币", star(pen), self.worth.animal_now(pen))
            };
            let treat = option("喂零食", act("喂零食", json!({"action": "treat", "pen": i})));
            let treats = number(&self.me["items"]["treat"]) > 0 && !is_true(&pen["treated"]);
            let sell = ask("卖掉", act("卖动物", json!({"action": "sell_animal", "pen": i})));
            rows.push(row(name, detail, vec![when(treats, treat), sell]));
        }
        let free = list(&self.me["pens"]).filter(|p| p.is_null()).count();
        for (i, baby) in list(&self.me["nursery"]).enumerate() {
            let name = format!("{}幼崽", animals(&baby["kind"]).map_or("动物", |a| text(&a["name"])));
            let request = act("幼崽进牧场", json!({"action": "nursery_move", "i": i}));
            rows.push(match baby["hatch_at"].as_f64().filter(|t| *t > self.now) {
                Some(time) => row(name, format!("{}后出生", wait_text(time - self.now)), vec![]),
                None => {
                    let price = animals(&baby["kind"]).map_or(0.0, |a| number(&a["price"]) as f64);
                    let back = (price * rules["baby_refund"].as_f64().unwrap_or(0.2)).round().max(1.0) as i64;
                    let give = ask(format!("送走，得 {}", gold(back)), act("送走幼崽", json!({"action": "nursery_sell", "i": i})));
                    row(name, format!("{}在产房里", star(baby)), vec![when(free > 0, can(Auto::Breed, "放进牧场", request)), give])
                }
            });
        }
        for pair in pairs(self.me, self.catalog, self.config, self.now) {
            let Some(animal) = animals(&json!(pair.kind)) else { continue };
            let rest = list(&self.me["pens"]).enumerate().filter(|(i, _)| [pair.a, pair.b].contains(i)).filter_map(|(_, p)| p["rest_until"].as_f64());
            let detail = if pair.rested {
                let hours = number(&animal["hours"]) as f64 * rules["breed_hours_x"].as_f64().unwrap_or(2.0);
                format!("能配种，{}后生", wait_text(hours * 3600.0))
            } else {
                format!("配过了，再歇 {}", wait_text(rest.fold(0.0, f64::max) - self.now))
            };
            let breed = |label: &str, boost: bool| {
                let request = act("配种", json!({"action": "breed", "a": pair.a, "b": pair.b, "boost": boost}));
                when(pair.rested, self.buy(label, pair.price, 1, request))
            };
            let mut choices = vec![breed("配种 ", false)];
            if self.has(pair.rare) > 0 {
                choices.push(breed(&format!("放{}配 ", self.name(pair.rare)), true));
            }
            rows.push(row(format!("一对{}", text(&animal["name"])), detail, choices));
        }
        let (mut open, mut locked): (Vec<&Value>, Vec<&Value>) =
            list(&self.catalog["animals"]).partition(|a| number(&a["level"]) <= self.level);
        locked.sort_by_key(|a| number(&a["level"]));
        let rate = |animal: &Value| self.worth.animal_bought(animal);
        open.sort_by(|a, b| rate(b).total_cmp(&rate(a)));
        let owned = |animal: &Value| list(&self.me["pens"]).filter(|p| p["animal"] == animal["id"]).count();
        let next_animal = open.iter().find(|a| owned(a) < SAME_KIND).map_or(0.0, |a| rate(a));
        for animal in open.into_iter().chain(locked.into_iter().take(LOCKED_ANIMALS)) {
            let level = number(&animal["level"]);
            let product = self.name(text(&animal["product"]));
            let habits = format!("{} 小时产一次{product}，吃 {} 份饲料", number(&animal["hours"]), number(&animal["feed"]));
            let detail = format!("{habits}，扣掉买价平均每分钟 {:.2} 金币", rate(animal));
            let choices = if free == 0 && level <= self.level {
                vec![cannot("没有空栏位")]
            } else {
                let buy = |sex: &str| act("买动物", json!({"action": "buy_animal", "animal": animal["id"], "sex": sex}));
                let price = number(&animal["price"]);
                let female = self.buy("买母的 ", price, level, buy("f"));
                if level > self.level { vec![female] } else { vec![female, self.buy("买公的 ", price, level, buy("m"))] }
            };
            rows.push(offer(format!("买{}", text(&animal["name"])), detail, choices));
        }
        let next = &self.me["next_pen"];
        if next.is_object() {
            let request = act("扩栏位", json!({"action": "buy_pen"}));
            let choice = self.buy("", number(&next["price"]), number(&next["level"]), request);
            let detail = format!("现在空着 {free} 个，每天约多赚 {}", gold((next_animal * DAY).round() as i64));
            rows.push(offer("多一个栏位", detail, vec![choice]));
        }
        rows
    }

    fn workshop(&self) -> Vec<Row> {
        let shop = &self.me["workshop"];
        if !shop.is_object() {
            let cost = &self.catalog["workshop"];
            let request = act("盖加工坊", json!({"action": "buy_workshop"}));
            return vec![row("盖加工坊", "", vec![self.buy("", number(&cost["price"]), number(&cost["level"]), request)])];
        }
        let mut rows = Vec::new();
        let ready = ready_crafts(self.me, self.now);
        let collect = act("收加工品", json!({"action": "collect_craft", "slot": "all"}));
        let slots: Vec<&Value> = list(&shop["slots"]).collect();
        let free = slots.iter().filter(|s| s.is_null()).count() as i64;
        for slot in slots.iter().filter(|s| s.is_object()) {
            let left = slot["ready_at"].as_f64().unwrap_or(0.0) - self.now;
            let detail = if left > 0.0 { format!("还要 {}", wait_text(left)) } else { "做好了".into() };
            rows.push(row(format!("在做{}", self.name(text(&slot["recipe"]))), detail, vec![]));
        }
        let detail = format!("{} 台机器，空着 {free} 台", slots.len());
        rows.insert(0, row("加工品", detail, vec![when(ready > 0, can(Auto::Crafts, format!("收 {ready} 样"), collect))]));
        let next = &shop["next_slot"];
        if next.is_object() {
            let request = act("加机器", json!({"action": "buy_bench"}));
            let detail = format!("每天约多赚 {}", gold((self.worth.machine * DAY).round() as i64));
            rows.push(offer("多一台机器", detail, vec![self.buy("", number(&next["price"]), number(&next["level"]), request)]));
        }
        rows
    }

    fn recipes(&self) -> Vec<Row> {
        let free = list(&self.me["workshop"]["slots"]).any(Value::is_null);
        let known = list(&self.catalog["recipes"]).filter(|r| self.me["workshop"].is_object() && number(&r["level"]) <= self.level);
        // A part of something better is worth as much as both together, and other players may pay more than the shop.
        let rated = |recipe| {
            let (rate, steps) = (self.worth.recipe(recipe), self.worth.steps(text(&recipe["id"]), |item| self.worth.there(item)));
            let step = steps.into_iter().max_by(|a, b| a.rate.total_cmp(&b.rate)).filter(|step| step.rate > rate);
            let asked = list(&self.game["wants_market"]).filter(|w| w["item"] == recipe["id"]).filter_map(|w| self.made_for(w)).max_by(f64::total_cmp);
            let best = asked.into_iter().chain(step.as_ref().map(|step| step.rate)).fold(rate, f64::max);
            (recipe, rate, step, asked, best)
        };
        let mut known: Vec<_> = known.map(rated).collect();
        known.sort_by(|a, b| b.4.total_cmp(&a.4).then(b.1.total_cmp(&a.1)));
        let to_row = |(recipe, rate, step, asked, _): (&Value, f64, Option<Step>, Option<f64>, f64)| {
            let make = act("加工", json!({"action": "craft", "recipe": recipe["id"]}));
            // Waiting for a machine does not help while something is missing.
            let choice = match (self.enough(&recipe["needs"]), free) {
                (false, _) => cannot("材料不够"),
                (true, false) => cannot("没有空机器"),
                (true, true) => option("做一份", make),
            };
            let minutes = wait_text(recipe["minutes"].as_f64().unwrap_or(0.0) * 60.0);
            let price = self.worth.price(text(&recipe["id"]));
            let parts: f64 = needs(&recipe["needs"]).map(|(item, count)| count as f64 * self.worth.price(item)).sum();
            let mut profit = match rate {
                rate if rate > 0.0 => format!("每分钟 {rate:.2} 金币"),
                _ if price > parts => "为它现种不划算".to_owned(),
                _ => "还不如直接卖原料".to_owned(),
            };
            if let Some(step) = step {
                profit += &format!("，做成{}合起来有 {:.2}", self.name(text(&step.goal["id"])), step.rate);
            }
            if let Some(rate) = asked {
                profit += &format!("，卖给求购的人有 {rate:.2}");
            }
            let detail = format!("{}，{minutes}，卖 {}，{profit}", self.needs_text(&recipe["needs"]), gold(price.round() as i64));
            offer(text(&recipe["name"]), detail, vec![choice])
        };
        known.into_iter().map(to_row).collect()
    }

    fn gather(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for spawn in list(&self.me["forage"]["spawns"]) {
            let name = self.name(text(&spawn["item"]));
            rows.push(if spawn["kind"] == "forage" {
                let pick = act("采集", json!({"action": "forage", "slot": spawn["slot"]}));
                row(name, "长在农场里", vec![can(Auto::Gather, "采", pick)])
            } else {
                row(name, "虫子，打开自动抓虫就会去抓", vec![])
            });
        }
        let poops = list(&self.me["poops"]).count();
        if poops > 0 {
            let clean = act("打扫", json!({"action": "poop_clean", "id": "all"}));
            rows.push(row("地上的屎", format!("{poops} 坨"), vec![can(Auto::Gather, "全扫掉", clean)]));
        }
        if rows.is_empty() {
            let wait = self.me["forage"]["next_at"].as_f64().map(|t| format!("{}后会再长", wait_text(t - self.now)));
            rows.push(row("现在没有能采的", wait.unwrap_or_default(), vec![]));
        }
        rows
    }

    fn mine(&self) -> Vec<Row> {
        let mine = &self.me["mine"];
        if self.level < number(&mine["level"]) {
            return vec![row("矿洞", "", vec![cannot(format!("{} 级解锁", number(&mine["level"])))])];
        }
        let (eaten, most) = crate::plan::meals_today(mine, number(&self.catalog["mine_food"][crate::plan::BREAD]));
        let energy = format!(
            "{}/{}，每 {} 分钟回 1 点。饱腹 {}，今天吃了 {eaten}/{most} 个面包。最深到过第 {} 层",
            number(&mine["en"]), number(&mine["en_max"]), number(&mine["regen_sec"]) / 60,
            number(&mine["fen"]), number(&mine["best"])
        );
        let mut rows = vec![row("体力", energy, vec![])];
        let next = &mine["next_pick"];
        if next.is_object() {
            let request = act("升级镐子", json!({"action": "upgrade_pick"}));
            let choice = self.buy("", number(&next["price"]), number(&next["level"]), request);
            let choice = when(choice.request.is_none() || self.enough(&next["needs"]), choice);
            let detail = format!("现在 {} 级，升级要 {}", number(&mine["pick"]), self.needs_text(&next["needs"]));
            rows.push(row("镐子", detail, vec![choice]));
        }
        rows
    }

    fn dive(&self) -> Vec<Row> {
        let dive = &self.me["dive"];
        if self.level < number(&dive["level"]) {
            return vec![row("潜水屋", "", vec![cannot(format!("{} 级解锁", number(&dive["level"])))])];
        }
        let detail = format!(
            "今天还有 {} 次，氧气 {} 秒，最深能到{}，一次约捞 {}",
            number(&dive["left"]), number(&dive["air"]), text(&dive["deep_name"]), gold(dive::haul(dive).round() as i64)
        );
        let mut rows = vec![row("下水", detail, vec![])];
        for gear in list(&dive["gears"]) {
            let next = &gear["next"];
            if !next.is_object() {
                continue;
            }
            let choice = self.buy("", number(&next["price"]), number(&next["level"]), plan::better_gear(gear));
            let choice = when(choice.request.is_none() || self.enough(&next["needs"]), choice);
            let more = dive::gear_gain(dive, gear);
            let adds = if more >= 1.0 {
                format!("每天约多赚 {}，{:.0} 天回本", gold(more.round() as i64), plan::gear_days(self.me, gear, &self.worth).ceil())
            } else {
                "升了也不会多赚".into()
            };
            let detail = format!("现在 {} 级，升级要 {}\n{adds}", number(&gear["lv"]), self.needs_text(&next["needs"]));
            rows.push(row(text(&gear["name"]), detail, vec![choice]));
        }
        rows
    }

    /// The treasure maps, with a button for the next step to the gold of one.
    fn maps(&self) -> Vec<Row> {
        let price = |trade: plan::Trade| {
            let (price, token, owned) = (trade.price, trade.token, grouped(trade.owned));
            let what = if trade.is_mole { format!("先用 {price} 枚{token}换寻宝鼹鼠，有 {owned} 枚") } else { format!("{price} 枚{token}换 1 张，有 {owned} 枚") };
            if trade.sold_out { what + "，这周已经换完" } else { what }
        };
        let (detail, choice) = match plan::treasure_step(self.me, self.catalog, self.config) {
            Some(step) if step.body["action"] == "map_dig" => ("红叉在农场里，还没挖".to_owned(), Some(can(Auto::Maps, "去挖", step))),
            Some(step) if step.body["action"] == "map_open" => {
                (format!("有 {} 张，还没打开", number(&self.me["items"]["treasure_map"])), Some(can(Auto::Maps, "打开", step)))
            }
            step => {
                let prices: Vec<String> = plan::treasure_trades(self.me, self.catalog, self.config).into_iter().map(price).collect();
                (prices.join("。"), step.map(|step| ask(if step.body["id"] == plan::MOLE { "换鼹鼠" } else { "换一张" }, step)))
            }
        };
        if detail.is_empty() { vec![] } else { vec![row("藏宝图", detail, choice.into_iter().collect())] }
    }

    /// What the farm has reached in this mode, if the game has it and the farm may play. Then also the rules.
    fn rift_open(&self) -> Option<(&Value, &Value)> {
        let (rift, rules) = (&self.me["wild"], &self.catalog["wild"]);
        (rift.is_object() && self.level >= number(&rules["level"])).then_some((rift, rules))
    }

    fn rift(&self) -> Vec<Row> {
        let Some((rift, rules)) = self.rift_open() else {
            let level = number(&self.catalog["wild"]["level"]);
            return if level > self.level { vec![row(RIFT, "", vec![cannot(format!("{level} 级解锁"))])] } else { vec![] };
        };
        let [gold, most, marks] = ["gold", "gold_max", "mark"].map(|part| grouped(number(&rift[part])));
        let today = format!("拿到 {gold}/{most} 金币、{marks}/{} 枚徽记", number(&rules["mark_day"]));
        let won = match wild::name(self.catalog, number(&rift["diff"]) as usize) {
            "" => "还没打赢过".to_owned(),
            level => format!("打赢过{level}"),
        };
        let best = match number(&rift["best"]["score"]) {
            0 => String::new(),
            points => format!("，最高 {} 分", grouped(points)),
        };
        let (all, missing) = (wild::heroes(self.catalog).len(), wild::missing(self.me, self.catalog));
        let names = missing.iter().map(|hero| wild::hero_name(self.catalog, hero)).collect::<Vec<_>>().join("、");
        let heroes = if missing.is_empty() { format!("{all} 个都通关了") } else { format!("{}/{all} 个通关，还差 {names}", all - missing.len()) };
        vec![row("今天", today, vec![]), row("成绩", won + &best, vec![]), row("英雄", heroes, vec![])]
    }

    /// What the hero can keep for all battles. The skills are those of the hero that the app plays.
    fn rift_upgrades(&self) -> Vec<Row> {
        let Some((rift, rules)) = self.rift_open() else { return vec![] };
        let upgrade = |kind: &str, id: &str, name: &str, effect: String, costs: &Value| {
            let level = number(&rift[if kind == "skill" { "sk" } else { "up" }][id]);
            let request = act(format!("峡谷强化（{name}）"), json!({"action": "wild_up", "k": kind, "id": id, "lv": level}));
            let choice = match costs[level as usize].as_i64() {
                Some(price) => self.buy("", price, 0, request),
                None => cannot("满级"),
            };
            offer(name, format!("{effect}，{level}/{} 级", list(costs).count()), vec![choice])
        };
        let attribute = |up: &Value| {
            let (id, effect, each) = (text(&up["id"]), text(&up["desc"]), up["per"].as_f64().unwrap_or(0.0));
            let each = if up["unit"] == "%" { format!("{}%", (each * 1000.0).round() / 10.0) } else { each.to_string() };
            let effect = match id {
                "revive" => effect.to_owned(), // It says everything already
                "cd" => format!("{effect}，每级 −{each}"),
                _ => format!("{effect}，每级 +{each}"),
            };
            upgrade("attr", id, text(&up["name"]), effect, &up["costs"])
        };
        let skill = |(id, name): &(&str, &str)| {
            let effect = format!("{}，每级伤害 +7%、冷却 −2%", wild::hero_name(self.catalog, wild::HERO)); // Only the page knows these numbers
            upgrade("skill", id, name, effect, &rules["skill_cost"])
        };
        let skills = wild::SKILLS.iter().filter(|_| rules["skill_cost"].is_array());
        list(&rules["up"]).map(attribute).chain(skills.map(skill)).collect()
    }

    /// What the marks buy, except for things that are only there to be looked at.
    fn rift_shop(&self) -> Vec<Row> {
        let price = |price: i64| format!("{price} 枚徽记");
        self.rift_open().map_or_else(Vec::new, |(rift, rules)| self.token_shop(rules, &rift["buys"], "wild_shop", "徽记换", price))
    }

    /// The useful part of a shop that takes something else than gold.
    fn token_shop(&self, rules: &Value, buys: &Value, action: &str, what: &str, price_text: fn(i64) -> String) -> Vec<Row> {
        let token = &rules["token"];
        let tokens = number(&self.me["items"][token["id"].as_str().unwrap_or(text(token))]);
        let useful = |goods: &&Value| ["shard", "zshard", "prop", "supply"].contains(&text(&goods["kind"]));
        // Some shards are for one hero of the town, whom the player picks. The app picks the one that brings most.
        let hero = best_hero(list(&rules["heroes"]).map(text), &self.worth);
        let goods = |goods: &Value| {
            let (id, count, price) = (text(&goods["id"]), number(&goods["n"]), number(&goods["cost"]));
            let hero = hero.filter(|_| goods["kind"] == "zshard");
            let owned = match (hero, text(&goods["kind"])) {
                (Some(hero), _) => &self.me["hero"]["sh"][hero],
                (None, "shard") => &self.me["hero"]["shard"],
                _ => &self.me["items"][id],
            };
            let left = goods["week"].as_i64().map(|week| week - number(&buys[id]));
            let detail = match left {
                Some(..=0) => "这周已经换完".to_owned(),
                Some(left) => format!("有 {} 个，这周还能换 {left} 次", number(owned)),
                None => format!("有 {} 个", number(owned)),
            };
            let name = hero.map_or(text(&goods["name"]).to_owned(), |hero| format!("{}碎片", wild::hero_name(self.catalog, hero)));
            let mut body = json!({"action": action, "id": id});
            if let Some(hero) = hero {
                body["who"] = json!(hero);
            }
            let request = act(format!("{what}（{name}）"), body);
            let possible = price <= tokens && left.is_none_or(|left| left > 0);
            let label = if count > 1 { format!("{name} ×{count}") } else { name };
            offer(label, detail, vec![when(possible, ask(price_text(price), request))])
        };
        list(&rules["shop"]).filter(useful).map(goods).collect()
    }

    fn fishing(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let keep = is_true(&self.me["fish_keep"]);
        let request = act("钓到的鱼", json!({"action": "fish_pref", "keep": !keep}));
        let detail = if keep { "现在放进仓库" } else { "现在当场卖掉" };
        rows.push(row("钓到的鱼", detail, vec![option(if keep { "改成当场卖" } else { "改成放仓库" }, request)]));
        for (drink, casts) in needs(&self.catalog["drinks"]).filter(|(drink, _)| self.has(drink) > 0) {
            let request = act("喝茶饮", json!({"action": "drink", "item": drink, "count": 1}));
            let detail = format!("有 {} 杯，今天多钓 {casts} 竿", self.has(drink));
            rows.push(row(self.name(drink), detail, vec![ask("喝一杯", request)]));
        }
        rows
    }

    fn baits(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for bait in list(&self.catalog["fishing"]["baits"]) {
            let source = text(&bait["src"]);
            let (need, makes) = (number(&bait["need"]), number(&bait["makes"]));
            let owned = number(&self.me["items"][text(&bait["id"])]);
            let from = text(&self.catalog["fishing"]["bait_src"][source]);
            let request = act("做鱼饵", json!({"action": "bait_make", "bait": bait["id"], "n": 1}));
            // Bugs and fish come in many kinds, so for those the game decides whether there is enough.
            let possible = if source == "bread" { self.has(source) >= need } else { self.has_kind(source) >= need };
            let detail = format!("有 {owned} 个，{need} 个{from}做 {makes} 个。{}", text(&bait["desc"]));
            rows.push(offer(text(&bait["name"]), detail, vec![when(possible, ask(format!("做 {makes} 个"), request))]));
        }
        rows
    }

    fn has_kind(&self, kind: &str) -> i64 {
        let is_kind = |item: &String| match &self.catalog["items"] {
            Value::Object(map) => map.get(item).is_some_and(|i| i["kind"] == kind),
            other => list(other).any(|i| i["id"] == item.as_str() && i["kind"] == kind),
        };
        needs(&self.me["barn"]).filter(|(item, _)| is_kind(item)).map(|(_, count)| count).sum()
    }

    fn upgrades(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let cap = number(&self.me["perk_cap"]);
        for perk in list(&self.me["perks"]) {
            let info = list(&self.catalog["perks"]).find(|p| p["id"] == perk["id"]).unwrap_or(&Value::Null);
            let request = act("升级", json!({"action": "upgrade_perk", "perk": perk["id"]}));
            let level = number(&perk["level"]);
            let choice = match perk["price"].as_f64() {
                Some(price) if level < cap => self.buy("", price as i64, 1, request),
                _ => cannot("到上限了"),
            };
            let mut detail = format!("{level} 级，{}", text(&info["desc"]));
            let (price, more) = (number(&perk["price"]) as f64, self.worth.perk(perk));
            if more >= 1.0 && level < cap {
                detail += &format!("，每天约多赚 {}，{:.0} 天回本", gold(more.round() as i64), (price / more).ceil());
            }
            rows.push(offer(text(&info["name"]), detail, vec![choice]));
        }
        let rod = &self.me["next_rod"];
        if rod.is_object() {
            let choice = self.buy("", number(&rod["price"]), number(&rod["level"]), act("升鱼竿", json!({"action": "upgrade_rod"})));
            rows.push(offer("升鱼竿", format!("现在 {} 级", number(&self.me["rod"])), vec![choice]));
        }
        let prices = &self.catalog["fishing"]["gear_prices"];
        for gear in list(&self.catalog["fishing"]["gears"]) {
            let level = number(&self.me["fishing"]["gear"][text(&gear["id"])]);
            let cost = &prices[level as usize];
            let request = act("升渔具", json!({"action": "gear_up", "gear": gear["id"]}));
            let choice = if cost.is_object() {
                self.buy("", number(&cost["price"]), number(&cost["level"]), request)
            } else {
                cannot("到上限了")
            };
            rows.push(offer(text(&gear["name"]), format!("{level} 级，{}", text(&gear["desc"])), vec![choice]));
        }
        for stat in list(&self.me["gym"]["stats"]) {
            let request = act("健身", json!({"action": "gym_train", "stat": stat["id"]}));
            let choice = self.buy("", number(&stat["price"]), number(&stat["need"]), request);
            let full = number(&stat["level"]) >= number(&stat["max"]);
            let choice = if full { cannot("到上限了") } else { choice };
            rows.push(offer(format!("练{}", text(&stat["name"])), text(&stat["next"]), vec![choice]));
        }
        rows
    }

    fn pets(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for pet in list(&self.catalog["pets"]) {
            let mine = list(&self.me["pets"]).find(|p| p["id"] == pet["id"]).unwrap_or(&Value::Null);
            let request = |name: &str, action: &str| act(name, json!({"action": action, "pet": pet["id"]}));
            // Some cost what the contests give instead of gold.
            let trade = list(&self.catalog["swap"]["list"]).find(|goods| goods["id"] == pet["id"]).and_then(|goods| needs(&goods["need"]).next());
            let trade = trade.map(|(coin, price)| {
                let name = list(&self.catalog["props"]).find(|prop| prop["id"] == **coin).map_or(coin.as_str(), |prop| text(&prop["name"]));
                (name, number(&self.me["items"][coin]), price)
            });
            let mut choices = Vec::new();
            if number(&mine["level"]) < 1 {
                choices.push(match trade {
                    Some((coin, owned, price)) => when(owned >= price, ask("兑换", plan::at_the_stall(coin, text(&pet["name"]), text(&pet["id"])))),
                    None => self.buy("", number(&pet["price"]), number(&pet["level"]), request("领养宠物", "buy_pet")),
                });
            } else {
                let follows = self.me["pet"] == pet["id"];
                choices.push(if follows { cannot("跟着你") } else { option("带上", request("带宠物", "use_pet")) });
                if let Some(price) = mine["train"].as_f64() {
                    let allowed = number(&mine["level"]) < number(&self.me["pet_cap"]);
                    let train = self.buy("训练 ", price as i64, 1, request("训练宠物", "train_pet"));
                    choices.push(when(allowed, train));
                }
            }
            let detail = match (number(&mine["level"]), trade) {
                (0, Some((coin, owned, price))) => format!("{}，要 {coin} {owned}/{price}", text(&pet["desc"])),
                (0, None) => text(&pet["desc"]).to_owned(),
                (level, _) => format!("{level} 级，{}", text(&mine["desc"])),
            };
            let owned = number(&mine["level"]) > 0;
            let fold = if owned { Fold::Never } else { Fold::Impossible };
            rows.push(Row { fold, ..row(text(&pet["name"]), detail, choices) });
        }
        rows
    }

    fn shop(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for item in list(&self.catalog["supplies"]) {
            let pack = number(&item["pack"]).max(1);
            let level = number(&item["level"]);
            let buy = |count: i64| {
                let request = act("买东西", json!({"action": "buy_supply", "item": item["id"], "count": count}));
                self.buy(&format!("买 {count} 个 "), count * number(&item["price"]), level, request)
            };
            let choices = if level > self.level { vec![buy(pack)] } else { vec![buy(pack), buy(pack * 5)] };
            let owned = number(&self.me["items"][text(&item["id"])]);
            rows.push(offer(text(&item["name"]), format!("有 {owned} 个，{}", text(&item["desc"])), choices));
        }
        for (id, name, detail) in [("dog", "看门狗", "看着菜地，咬偷菜的人"), ("sprinkler", "洒水器", "种下去的菜自动浇水")] {
            let cost = &self.catalog[id];
            let request = act(name, json!({"action": format!("buy_{id}")}));
            let choice = self.buy("", number(&cost["price"]), number(&cost["level"]), request);
            rows.push(offer(name, detail, vec![if is_true(&self.me[id]) { cannot("已经有了") } else { choice }]));
        }
        let worn = &self.me["scarecrow"];
        for look in list(&self.catalog["scarecrows"]) {
            let owned = list(&worn["own"]).any(|id| *id == look["id"]);
            let request = act("稻草人", json!({"action": "scarecrow", "id": look["id"]}));
            let choice = if worn["wear"] == look["id"] {
                cannot("穿着")
            } else if owned {
                option("换上", request)
            } else {
                self.buy("", number(&look["price"]), number(&look["level"]), request)
            };
            rows.push(offer(format!("稻草人：{}", text(&look["name"])), "只是好看", vec![choice]));
        }
        for decor in list(&self.catalog["decor"]) {
            let owned = list(&self.me["decor"]).any(|id| *id == decor["id"]);
            let request = act("买装饰", json!({"action": "buy_decor", "decor": decor["id"]}));
            let choice = self.buy("", number(&decor["price"]), number(&decor["level"]), request);
            rows.push(offer(text(&decor["name"]), text(&decor["desc"]), vec![if owned { cannot("已经有了") } else { choice }]));
        }
        rows
    }

    /// Who wants to be friends, and folded away everybody else whom the player knows.
    fn friends(&self) -> Vec<Row> {
        let friends = &self.game["friends"];
        if !friends.is_object() {
            return vec![];
        }
        let (count, most, open) = (number(&friends["count"]), number(&friends["max"]), list(&friends["out"]).count() as i64);
        let left = most - count - open;
        let mut now = format!("{count}/{most} 个");
        if open > 0 {
            now += &format!("，等 {open} 个人回应");
        }
        if self.config.friends && left > 0 && !friends::has_room(friends) {
            now += &format!("。不再主动加人，剩下的 {left} 个位子留给你自己用");
        }
        let about = |person: &Value, what: &str, choices| {
            Row { of_player: true, ..row(friends::who(person), format!("{} 级，{what}", number(&person["level"])), choices) }
        };
        let accept = |person| when(count < most, can(Auto::Friends, "同意", friends::request("accept", person)));
        let mut rows = vec![row("现在", now, vec![])];
        let poops = number(&self.me["poop_left"]);
        if self.me["poop_left"].is_number() {
            let detail = format!("今天还能拉 {poops} 坨，每家每天一坨，对方扫掉能得肥料");
            rows.push(row("拉屎", detail, vec![when(poops > 0, option("拉一圈", friends::poop(&Value::Null)))]));
        }
        rows.extend(list(&friends["in"]).map(|p| about(p, "想加你", vec![accept(p), option("拒绝", friends::request("decline", p))])));

        let waiting = list(&friends["out"]).map(|p| about(p, "还没回应", vec![option("撤回", friends::request("cancel", p))]));
        let (close, others): (Vec<&Value>, Vec<&Value>) = list(&self.game["neighbors"]).partition(|p| is_true(&p["friend"]));
        // The author of the game is everybody's friend.
        let close = close.into_iter().filter(|p| !is_true(&p["author"])).map(|p| {
            let poop = self.me["poop_left"].is_number().then(|| when(poops > 0, option("拉一坨", friends::poop(p))));
            about(p, "是好友", poop.into_iter().chain([ask("删好友", friends::request("remove", p))]).collect())
        });
        let asked = |person: &&Value| list(&friends["in"]).chain(list(&friends["out"])).any(|p| p["pid"] == person["pid"]);
        let others = others.into_iter().filter(|p| !asked(p));
        let others = others.map(|p| about(p, "是邻居", vec![when(count < most, option("加好友", friends::request("add", p)))]));
        rows.extend(waiting.chain(close).chain(others).map(|row| Row { fold: Fold::Always, ..row }));
        rows
    }

    fn help(&self) -> Vec<Row> {
        let left = number(&self.me["help_left"]);
        // The worker looks up which plots still need water. Without a neighbor it goes to all of them.
        let water = |pid: &Value| Request { name: "帮浇水".into(), route: "/help", body: json!({"pid": pid, "what": "water", "left": left}) };
        let around = when(left > 0, can(Auto::Help, "帮一圈", water(&Value::Null)));
        let mut rows = vec![row("所有邻居", format!("今天还能帮 {left} 次"), vec![around])];
        rows.extend(list(&self.game["neighbors"]).map(|n| {
            let button = when(left > 0, option("帮浇水", water(&n["pid"])));
            Row { of_player: true, ..offer(text(&n["farm_name"]), format!("{} 级", number(&n["level"])), vec![button]) }
        }));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tomatoes() -> Config {
        Config { crop: "tomato".into(), ..Default::default() }
    }

    fn catalog() -> Value {
        json!({"items": [{"id": "tomato", "name": "番茄", "today": 1}, {"id": "wheat", "name": "小麦", "today": 1}],
               "mill": {"wheat": 1}, "achievements": [{"id": "fish", "name": "钓鱼佬"}]})
    }

    fn actions(requests: &[Request]) -> Vec<&str> {
        requests.iter().map(|r| text(&r.body["action"])).collect()
    }

    #[test]
    fn lists_what_battles_brought_and_what_they_can_be_paid_for() {
        let rules = json!({"level": 5, "mark_day": 30, "token": "rift_mark", "heroes": ["garen", "akali", "zed", "jinx"], "diff": [{"name": "青铜"}, {"name": "白银"}], "up": [
                {"id": "dmg", "name": "力量", "per": 0.05, "max": 5, "unit": "%", "desc": "伤害", "costs": [300, 600, 1200, 2100, 3300]},
                {"id": "armor", "name": "护甲", "per": 1, "max": 3, "unit": "", "desc": "每次受到的伤害减少", "costs": [500, 1000, 2000]},
                {"id": "cd", "name": "急速", "per": 0.025, "max": 4, "unit": "%", "desc": "技能冷却", "costs": [400, 800, 1600, 2800]},
                {"id": "revive", "name": "复活", "per": 1, "max": 1, "unit": "", "desc": "阵亡后复活一次", "costs": [6000]}],
            "skill_cost": [150, 350], "shop": [{"id": "t_new", "kind": "title", "n": 1, "cost": 10, "name": "峡谷新星"}, {"id": "hshard", "kind": "shard", "n": 1, "cost": 4, "week": 10, "name": "万能碎片"},
                {"id": "treasure_map", "kind": "prop", "n": 1, "cost": 15, "week": 1, "name": "藏宝图"}, {"id": "fertilizer", "kind": "supply", "n": 5, "cost": 2, "name": "肥料"}]});
        let catalog = json!({"items": [], "wild": rules});
        let page = |level: i64, wild: Value| {
            let game = json!({"gold": 5000, "me": {"level": level, "hero": {"shard": 3}, "items": {"rift_mark": 7, "fertilizer": 12}, "wild": wild}});
            sections(&game, &catalog, &tomatoes())
        };
        let texts = |page: &[Section], title: &str| -> Vec<String> {
            let rows = &page.iter().find(|s| s.title == title).unwrap().rows;
            rows.iter().map(|r| [&r.name, &r.detail].into_iter().chain(r.choices.iter().map(|c| &c.label)).cloned().collect::<Vec<_>>().join("|")).collect()
        };
        let played = json!({"diff": 1, "wins": {"akali": 3, "zed": 1}, "gold": 1170, "gold_max": 1435, "mark": 6, "up": {"dmg": 4, "armor": 3}, "sk": {"akali_q": 2, "akali_w": 1}, "best": {"score": 11973}, "buys": {"hshard": 4, "treasure_map": 1}});
        let rows = page(19, played);
        assert_eq!(texts(&rows, RIFT), ["今天|拿到 1,170/1,435 金币、6/30 枚徽记", "成绩|打赢过青铜，最高 11,973 分", "英雄|2/4 个通关，还差 盖伦、金克丝"]);
        assert_eq!(texts(&rows, "峡谷强化"), [
            "力量|伤害，每级 +5%，4/5 级|3,300 金币", "护甲|每次受到的伤害减少，每级 +1，3/3 级|满级", "急速|技能冷却，每级 −2.5%，0/4 级|400 金币",
            "复活|阵亡后复活一次，0/1 级|6,000 金币", "寒影|阿卡丽，每级伤害 +7%、冷却 −2%，2/2 级|满级", "霞阵|阿卡丽，每级伤害 +7%、冷却 −2%，1/2 级|350 金币",
            "隼舞|阿卡丽，每级伤害 +7%、冷却 −2%，0/2 级|150 金币", "表里杀缭乱|阿卡丽，每级伤害 +7%、冷却 −2%，0/2 级|150 金币",
        ]);
        assert_eq!(texts(&rows, "徽记商店"), ["万能碎片|有 3 个，这周还能换 6 次|4 枚徽记", "藏宝图|这周已经换完|15 枚徽记", "肥料 ×5|有 12 个|2 枚徽记"]);
        let sent = |title: &str, at: usize| {
            let rows = &rows.iter().find(|s| s.title == title).unwrap().rows;
            rows[at].choices[0].request.as_ref().map(|r| (r.name.clone(), r.body.clone()))
        };
        // The game wants to know the level that the button showed.
        assert_eq!(sent("峡谷强化", 0), Some(("峡谷强化（力量）".into(), json!({"action": "wild_up", "k": "attr", "id": "dmg", "lv": 4}))));
        assert_eq!(sent("峡谷强化", 3), None, "too expensive");
        assert_eq!(sent("峡谷强化", 5), Some(("峡谷强化（霞阵）".into(), json!({"action": "wild_up", "k": "skill", "id": "akali_w", "lv": 1}))));
        assert_eq!(sent("徽记商店", 0), Some(("徽记换（万能碎片）".into(), json!({"action": "wild_shop", "id": "hshard"}))));
        assert_eq!(sent("徽记商店", 1), None);
        assert_eq!(texts(&page(19, json!({"diff": 0, "gold": 0, "gold_max": 1435, "mark": 0, "best": null})), RIFT)[1], "成绩|还没打赢过");
        let all = page(19, json!({"diff": 5, "wins": {"akali": 3, "zed": 1, "garen": 1, "jinx": 1}}));
        assert_eq!(texts(&all, RIFT)[2], "英雄|4 个都通关了");
        let young = page(4, json!({"diff": 0}));
        assert_eq!((texts(&young, RIFT), texts(&young, "峡谷强化").len()), (vec!["峡谷狂潮||5 级解锁".to_owned()], 0));
        assert!(sections(&json!({"me": {}}), &json!({}), &tomatoes()).iter().find(|s| s.title == RIFT).unwrap().rows.is_empty(), "an older game");
    }

    #[test]
    fn claims_only_finished_rewards() {
        let game = json!({"mail": {"gifts": 0}, "me": {
            "checkin": {"done": true},
            "tasks": {"bonus": false, "list": [{"i": 0, "have": 0, "need": 1, "done": false, "text": "a"},
                                               {"i": 1, "have": 6, "need": 6, "done": false, "text": "b"},
                                               {"i": 2, "have": 2, "need": 2, "done": true, "text": "c"}]},
            "newbie": {"ready": 0}, "pet_gifts": 0,
            "ach": [{"id": "fish", "have": 13, "need": 10}, {"id": "rich", "have": 5, "need": 1000}],
            "event": {"claimed": 0, "score": 13, "tiers": [{"need": 20, "gold": 30}]},
            "museum": {"sets": [{"id": "x", "done": false, "claimed": false}]}}});
        let found = rewards(&game, &catalog());
        assert_eq!(actions(&found), ["task_claim", "claim"]);
        assert_eq!(found[0].body["i"], 1);
        assert!(rewards(&json!({"me": {}}), &catalog()).is_empty());
    }

    #[test]
    fn claims_what_the_town_gives_for_free() {
        let claimed = |town: Value| actions(&rewards(&json!({"me": {}, "town": town}), &catalog())).join(" ");
        assert_eq!(claimed(json!({"done": ["square", "hall"], "wish": true, "supply": true})), "town_wish town_supply");
        assert_eq!(claimed(json!({"done": ["square", "hall"], "wish": false, "supply": false})), "", "both were claimed already");
        assert_eq!(claimed(json!({"done": [], "wish": true, "supply": false})), "", "there is no fountain yet");
    }

    /// The rows of a section, each with its buttons in brackets. One that is folded away has a star.
    fn lines(game: &Value, catalog: &Value, config: &Config, title: &str) -> Vec<String> {
        let found = sections(game, catalog, config).into_iter().find(|section| section.title == title).unwrap();
        let line = |row: Row| {
            let labels: Vec<&str> = row.choices.iter().map(|c| c.label.as_str()).collect();
            let gray = row.choices.iter().any(|c| c.request.is_none());
            format!("{}{}：{}{}", if row.is_folded() { "*" } else { "" }, row.name, row.detail, if labels.is_empty() { String::new() } else { format!(" [{}{}]", labels.join(", "), if gray { " –" } else { "" }) })
        };
        found.rows.into_iter().map(line).collect()
    }

    #[test]
    fn lists_the_treasure_maps_with_the_next_step() {
        let map = |more: Value| [json!({"id": "treasure_map", "kind": "prop", "n": 1, "name": "藏宝图"}), more].iter().flat_map(|part| part.as_object().unwrap().clone()).collect::<Value>();
        let catalog = json!({"items": [], "wild": {"level": 5, "token": "rift_mark", "shop": [map(json!({"cost": 15, "week": 1}))]}, "swap": {"list": [map(json!({"need": {"ev_dig": 5}}))]}});
        let game = |items: Value, bought: i64, cross: Value| json!({"me": {"level": 19, "items": items, "wild": {"buys": {"treasure_map": bought}}, "dig_x": cross}});
        let maps = |items: Value, bought: i64, cross: Value| lines(&game(items, bought, cross), &catalog, &Config::default(), "挖宝");
        assert_eq!(maps(json!({"rift_mark": 1200, "ev_dig": 2}), 0, Value::Null), ["藏宝图：15 枚徽记换 1 张，有 1,200 枚。5 枚海盗金币换 1 张，有 2 枚 [换一张]"]);
        assert_eq!(maps(json!({"rift_mark": 105, "ev_dig": 2}), 1, Value::Null), ["藏宝图：15 枚徽记换 1 张，有 105 枚，这周已经换完。5 枚海盗金币换 1 张，有 2 枚"]);
        assert_eq!(maps(json!({"rift_mark": 105, "treasure_map": 2}), 0, Value::Null), ["藏宝图：有 2 张，还没打开 [打开]"]);
        assert_eq!(maps(json!({"treasure_map": 1}), 0, json!(0)), ["藏宝图：红叉在农场里，还没挖 [去挖]"]);
        assert!(lines(&json!({"me": {}}), &json!({}), &Config::default(), "挖宝").is_empty(), "an older game");
        // Who digs in the mine gets the pet that finds more ore before any map for coins.
        let digs = Config { mine: true, pets: true, ..Default::default() };
        let mut with_mole = catalog.clone();
        with_mole["swap"]["list"].as_array_mut().unwrap().push(json!({"id": "gold_mole", "kind": "pet", "name": "寻宝鼹鼠", "need": {"ev_dig": 20}}));
        let saving = |coins: i64| lines(&game(json!({"rift_mark": 105, "ev_dig": coins}), 1, Value::Null), &with_mole, &digs, "挖宝");
        assert_eq!(saving(19), ["藏宝图：15 枚徽记换 1 张，有 105 枚，这周已经换完。先用 20 枚海盗金币换寻宝鼹鼠，有 19 枚"]);
        assert_eq!(saving(20), ["藏宝图：15 枚徽记换 1 张，有 105 枚，这周已经换完。先用 20 枚海盗金币换寻宝鼹鼠，有 20 枚 [换鼹鼠]"]);
        // Marks and coins are spent, so that button asks again. The other two only bring something.
        let button = |items: Value, cross: Value| {
            let rows = sections(&game(items, 0, cross), &catalog, &Config::default()).into_iter().find(|s| s.title == "挖宝").unwrap().rows;
            (rows[0].choices[0].kind == Kind::Spend, text(&rows[0].choices[0].request.as_ref().unwrap().body["action"]).to_owned())
        };
        assert_eq!(button(json!({"rift_mark": 15}), Value::Null), (true, "wild_shop".into()));
        assert_eq!(button(json!({"ev_dig": 5}), Value::Null), (true, "swap".into()));
        assert_eq!(button(json!({"treasure_map": 1}), Value::Null), (false, "map_open".into()));
        assert_eq!(button(json!({}), json!(3)), (false, "map_dig".into()));
    }

    #[test]
    fn some_pets_cost_what_the_contests_give_and_no_gold() {
        let pet = |id: &str, name: &str, price: i64, coin: &str| json!({"id": id, "name": name, "price": price, "level": 1, "desc": "敲矿石时 2% 概率多掉一个", "swap": coin});
        let catalog = json!({
            "items": [], "props": [{"id": "ev_dig", "name": "海盗金币"}],
            "pets": [pet("cat", "小猫", 200, ""), pet("gold_mole", "寻宝鼹鼠", 835, "ev_dig")],
            "swap": {"list": [{"id": "gold_mole", "kind": "pet", "need": {"ev_dig": 20}}]},
        });
        let game = |coins: i64, level: i64| json!({"gold": 90_000, "me": {"level": 9, "items": {"ev_dig": coins}, "pets": [{"id": "gold_mole", "level": level, "desc": "敲矿石时 2% 概率多掉一个"}]}});
        let pets = |coins: i64, level: i64| lines(&game(coins, level), &catalog, &Config::default(), "宠物");
        let cat = "小猫：敲矿石时 2% 概率多掉一个 [200 金币]";
        assert_eq!(pets(2, 0), [cat, "*寻宝鼹鼠：敲矿石时 2% 概率多掉一个，要 海盗金币 2/20 [兑换 –]"]);
        assert_eq!(pets(20, 0), [cat, "寻宝鼹鼠：敲矿石时 2% 概率多掉一个，要 海盗金币 20/20 [兑换]"]);
        assert_eq!(pets(20, 1), [cat, "寻宝鼹鼠：1 级，敲矿石时 2% 概率多掉一个 [带上]"]);
        let rows = sections(&game(20, 0), &catalog, &Config::default()).into_iter().find(|s| s.title == "宠物").unwrap().rows;
        let request = rows[1].choices[0].request.as_ref().unwrap();
        assert_eq!((request.name.as_str(), &request.body), ("海盗金币换（寻宝鼹鼠）", &json!({"action": "swap", "id": "gold_mole", "count": 1})));
        assert!(rows[1].choices[0].kind == Kind::Spend);
    }

    #[test]
    fn lists_what_the_people_of_the_towns_want() {
        use crate::folk::tests::{bring, catalog, farm};
        let find = json!({"k": "find", "gold": 95, "on": true, "done": false, "spots": [[7, 110, 372], [3, 60, 380]], "got": [7]});
        let word = json!({"k": "word", "gold": 99, "to": "galio", "on": false, "done": false});
        let done = json!({"k": "word", "gold": 91, "to": "lux", "on": true, "done": true});
        let mut game = farm(json!({"pumpkin": 3}), json!({"galio": bring("pumpkin", 20, 15), "lux": find, "xinzhao": word, "fiora": done}));
        let lines = |game: &Value| lines(game, &catalog(), &Config { towns: true, ..Default::default() }, TOWNSFOLK);
        let shown = lines(&game);
        assert_eq!(shown[..4], [
            "今天的委托：做完 1 件，一天最多 3 件",
            "拉克丝的委托：在镇上找 2 样东西，找到 1 样。给 95 金币 [去做]",
            "赵信的委托：给加里奥带句话。给 99 金币 [去做]",
            "加里奥的委托：要 20 个南瓜，你有 3 个。给 15 金币，货值 100 金币 [不划算 –]",
        ]);
        assert_eq!(shown[4], "说话和送礼：还能跟 6 个人说话，送南瓜 ×3 [走一圈]");
        assert!(shown[5..].iter().all(|line| line.starts_with('*')) && shown.len() == 5 + 8, "{shown:#?}");
        // Better pay for the pumpkins, which are not there yet.
        (game["me"]["folk"]["jobs"]["galio"]["gold"], game["me"]["folk"]["jobs"]["lux"]["done"]) = (json!(150), json!(true));
        assert_eq!(lines(&game)[2], "加里奥的委托：要 20 个南瓜，你有 3 个。给 150 金币，货值 100 金币 [先做别的 –]", "only one more today, and the word pays more");
        game["me"]["folk"]["jobs"]["xinzhao"]["done"] = json!(true);
        assert_eq!(lines(&game)[1], "加里奥的委托：要 20 个南瓜，你有 3 个。给 150 金币，货值 100 金币 [去做 –]");
        // Everybody with the present that comes next, the best friends first.
        game["me"]["folk"]["p"] = json!({"lux": 13, "galio": 50});
        let shown = lines(&game);
        let friends: Vec<&String> = shown.iter().filter(|line| line.starts_with('*')).collect();
        assert_eq!(friends[..3], ["*加里奥：好感 50，满了", "*拉克丝：好感 13，再有 9 点送动物零食 ×5、金鱼饵 ×3。喜欢南瓜", "*菲奥娜：好感 0，再有 4 点送肥料 ×3。喜欢鸡蛋"]);
        for list_name in ["talk", "gift"] {
            game["me"]["folk"][list_name] = json!(["lux", "galio", "xinzhao", "sylas"]);
            game["zaun"]["folk"][list_name] = json!(["ekko", "singed"]);
        }
        assert!(lines(&game).contains(&"说话和送礼：今天都走过了".to_owned()));
        assert_eq!(lines(&json!({"me": {}})), Vec::<String>::new(), "there is no town yet");
    }

    #[test]
    fn lists_the_games_of_zaun_and_what_its_wheels_buy() {
        let mut catalog = crate::zaun::tests::rules();
        catalog["items"] = json!([]);
        // The game tells the names of most heroes of Zaun only where it lists the people.
        catalog["champs"] = json!({"zac": {"name": "扎克"}});
        catalog["zaun"]["folk"] = json!({"list": {"janna": {"name": "迦娜"}, "zac": {"name": "扎克"}}});
        catalog["hero"] = json!({"unlock": 3, "up": [3, 5], "max_lv": 3, "role": {"janna": "sin", "zac": "tank"}, "roles": {"sin": {"perk": "trade"}, "tank": {"perk": "pasture"}}});
        catalog["zaun"]["level"] = json!(5);
        catalog["zaun"]["works"] = json!([{"id": "z_lift", "name": "尖啸升降机"}, {"id": "z_lab", "name": "炼金实验室"}, {"id": "z_pump", "name": "彭斯卡泵站"}]);
        catalog["zaun"]["token"] = json!({"id": "silver_wheel", "name": "银轮"});
        catalog["zaun"]["heroes"] = json!(["zac", "janna"]);
        catalog["zaun"]["shop"] = json!([{"id": "zshard", "kind": "zshard", "n": 1, "cost": 4, "week": 5, "name": "祖安英雄碎片"}, {"id": "treat", "kind": "supply", "n": 5, "cost": 3, "name": "动物零食"}, {"id": "t_zgray", "kind": "title", "n": 1, "cost": 60, "name": "灰霾行者"}]);
        let config = Config { towns: true, ..Default::default() };
        let at_level = |level: i64, zaun: Value| lines(&json!({"me": {"level": level, "items": {"silver_wheel": 3, "treat": 2}}, "zaun": zaun}), &catalog, &config, ZAUN);
        let lines = |zaun: Value| at_level(9, zaun);
        assert_eq!(lines(json!({"done": [], "cur": null, "next": {"id": "z_lift", "hold": true}, "lab": null, "pump": null})), ["盖房子：盖好 0/3，下一处是尖啸升降机，还没开工"]);
        let grid = json!({"w": 2, "h": 2, "k": "LITL", "inn": 0, "outs": [1], "r": [6, 1, 0, 0]});
        let lab = |state: &str, potion: i64, tries: Value| json!({"state": state, "potion": potion, "tries": tries, "gold": 60, "paid": true});
        let pump = |no: i64, grid: &Value| json!({"no": no, "max": 3, "gold": 20, "paid": true, "grid": grid, "city": {"got": 120, "goal": 300, "can": false}});
        let open = |lab: Value, pump: Value| json!({"done": ["z_lift", "z_lab"], "cur": {"id": "z_pump", "got": 40, "need": 160}, "next": null, "lab": lab, "pump": pump, "shop": {"buys": {"zshard": 1}, "own": []}});
        assert_eq!(lines(open(lab("play", 0, json!([[[0, 1, 2, 3], 1, 2]])), pump(1, &grid))), [
            "盖房子：盖好 2/3，正在盖彭斯卡泵站，进度 25%",
            "炼金实验室：试了 1/7 次。配成给 60 金币、4 个银轮和 1 瓶药剂 [试一次]",
            "彭斯卡泵站：今天接通 1/3 局，每局 20 金币。全城 120/300 局，满了就放晴，人人有礼包 [接一局]",
            "*迦娜碎片：有 0 个，这周还能换 4 次 [4 个银轮 –]",
            "动物零食 ×5：有 2 个 [3 个银轮]",
        ]);
        let over = lines(open(lab("won", 1, json!([])), pump(3, &Value::Null)));
        assert_eq!(over[1..3], ["炼金实验室：今天配完了 [拿药剂]", "彭斯卡泵站：今天接通 3/3 局，每局 20 金币。全城 120/300 局，满了就放晴，人人有礼包"]);
        assert_eq!(lines(json!({"done": ["z_lift", "z_lab", "z_pump"], "cur": null, "next": null}))[0], "盖房子：3 处都盖好了");
        assert_eq!((at_level(3, Value::Null), at_level(5, Value::Null)), (vec!["祖安： [5 级解锁 –]".to_owned()], vec![]));
    }

    #[test]
    fn claims_what_zaun_gives_for_free() {
        let claimed = |zaun: Value| actions(&rewards(&json!({"me": {}, "zaun": zaun}), &catalog())).join(" ");
        let city = |can: bool| json!({"no": 0, "max": 3, "city": {"can": can, "until": 0}});
        assert_eq!(claimed(json!({"done": ["z_lift", "z_lab", "z_pump"], "lift": true, "pump": city(true)})), "z_lift pump_gift");
        assert_eq!(claimed(json!({"done": ["z_lift", "z_lab", "z_pump"], "lift": false, "pump": city(false)})), "", "both were claimed already");
        assert_eq!(claimed(json!({"done": [], "lift": true, "pump": null})), "", "nothing is built yet");
    }

    #[test]
    fn spending_needs_a_second_click_and_enough_gold() {
        let mut catalog = catalog();
        catalog["supplies"] = json!([{"id": "treat", "name": "零食", "price": 8, "pack": 5, "level": 3, "desc": ""}]);
        let choice = |gold: i64, level: i64| {
            let game = json!({"gold": gold, "me": {"level": level}});
            let page = sections(&game, &catalog, &tomatoes());
            let shop = page.into_iter().find(|s| s.title == "商店").unwrap();
            shop.rows.into_iter().next().unwrap().choices.into_iter().next().unwrap()
        };
        assert!(choice(100, 3).request.is_some() && choice(100, 3).kind == Kind::Spend);
        assert!(choice(10, 3).request.is_none() && choice(10, 3).kind == Kind::Blocked);
        assert_eq!(choice(100, 2).label, "3 级解锁");
    }

    #[test]
    fn the_log_tells_what_a_button_sold() {
        let game = json!({"me": {"level": 4, "barn": {"tomato": 9}}});
        let barn = sections(&game, &catalog(), &tomatoes()).into_iter().find(|s| s.title == "仓库").unwrap().rows;
        assert_eq!(barn[0].choices[0].label, "全卖 9 金币");
        let sale = barn[0].choices[0].request.clone().unwrap();
        assert_eq!((sale.name.as_str(), &sale.body), ("卖出（番茄）", &json!({"action": "sell", "item": "tomato", "count": "all"})));
    }

    #[test]
    fn lists_only_a_few_locked_animals_and_offers_what_the_club_misses() {
        let mut catalog = catalog();
        catalog["animals"] = (1..=9).map(|level| json!({"id": level, "name": "x", "level": level, "price": 1})).collect();
        let club = json!({"guild": "g", "done": false, "got": 11, "need": 15, "claim_need": 0,
                          "items": [{"id": "tomato", "need": 10, "got": 6}, {"id": "wheat", "need": 5, "got": 5}]});
        let game = json!({"gold": 50, "me": {"level": 4, "barn": {"tomato": 9}, "pens": [null]}, "clubs": [club]});
        let page = sections(&game, &catalog, &tomatoes());
        let rows = |title: &str| &page.iter().find(|s| s.title == title).unwrap().rows;
        assert_eq!(rows("牧场").iter().filter(|r| r.name == "买x").count(), 4 + LOCKED_ANIMALS);
        let gifts: Vec<&Row> = rows("货船和公会").iter().filter(|r| r.name == "公会订单").collect();
        assert_eq!(gifts.len(), 2);
        assert_eq!(gifts[0].detail, "全服交了 11/15 个，交满后发奖，你交的够领奖了");
        assert_eq!((gifts[1].choices[0].label.as_str(), gifts[1].choices[0].kind), ("交 4 个", Kind::Spend));
    }

    #[test]
    fn offers_what_is_enough_for_the_prize_of_the_club() {
        let rows = |barn: Value, got: i64| {
            let (mut game, catalog) = earning_farm(|me| me["barn"] = barn.clone());
            // A twentieth of what is still missing comes on top: 95 and 24.
            game["clubs"] = json!([{"guild": "g", "done": false, "got": got, "need": 100, "claim_need": 100, "items": [{"id": "egg", "need": 100, "got": got}]}]);
            let page = sections(&game, &catalog, &Config { crop: "wheat".into(), ..Default::default() });
            page.into_iter().find(|s| s.title == "货船和公会").unwrap().rows
        };
        let few = rows(json!({"egg": 9}), 60);
        assert_eq!(few[0].detail, "全服交了 60/100 个，交满后发奖。要交够 5% 才有份，你还差约 119 金币的货，交的时候也当场给钱");
        assert_eq!(few[1].detail, "还缺 40 个鸡蛋，你有 9 个");
        assert_eq!((few[1].choices[0].label.as_str(), few[1].choices[0].kind), ("交 9 个", Kind::Spend), "that is not enough for the prize");
        let enough = &rows(json!({"egg": 12}), 60)[1].choices[0];
        assert_eq!((enough.label.as_str(), enough.kind), ("交 10 个", Kind::Todo(Auto::Club)));
        assert_eq!(enough.request.as_ref().unwrap().body, json!({"guild": "g", "op": "give", "item": "egg", "count": 10}));
        let late = rows(json!({"egg": 12}), 99);
        assert_eq!(late[0].detail, "全服交了 99/100 个，交满后发奖。要交够 5% 才有份，剩下要的货不够你凑了，这次没有奖");
        assert_eq!(late[1].choices[0].kind, Kind::Spend);
    }

    #[test]
    fn claims_the_prize_of_the_club_once_the_order_is_full() {
        let claims = |done: bool| rewards(&json!({"clubs": [{"guild": "g", "can_claim": true, "claimed": false, "done": done}]}), &json!({})).len();
        assert_eq!((claims(false), claims(true)), (0, 1), "the game already tells who gave enough before that");
    }

    #[test]
    fn puts_feed_near_the_top_and_folds_what_is_not_possible() {
        let mut catalog = catalog();
        catalog["feed_price"] = json!(1);
        catalog["animals"] = json!([{"id": "hen", "name": "鸡", "level": 1, "price": 5}, {"id": "cow", "name": "牛", "level": 8, "price": 5}]);
        let ranch = |pens: Value| {
            let game = json!({"now": 10.0, "gold": 20, "me": {"level": 4, "barn": {}, "pens": pens}});
            sections(&game, &catalog, &tomatoes()).into_iter().find(|s| s.title == "牧场").unwrap().rows
        };
        let hen = json!({"animal": "hen", "ready_at": 5.0, "fed_at": 1.0, "patted": true});
        let rows = ranch(json!([hen]));
        assert_eq!((rows[0].name.as_str(), rows[1].name.as_str()), ("全部动物", "饲料"));
        let kinds: Vec<Kind> = rows[1].choices.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [Kind::Spend, Kind::Blocked], "20 gold are enough for 10 portions, not for 50");
        let config = Config::default();
        assert!(rows[0].is_todo(&config) && !rows[1].is_todo(&config));
        assert!(!rows[0].is_todo(&Config { tend_animals: true, ..config }), "the app does it with the next check");
        let folded = |rows: &[Row]| rows.iter().filter(|r| r.is_folded()).map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(folded(&rows), ["买鸡", "买牛"], "there is no free pen");
        assert_eq!(folded(&ranch(json!([hen, null]))), ["买牛"]);
    }

    #[test]
    fn lists_what_other_players_ask_for() {
        let want = |name: &str, item: &str, n: i64, price: i64| json!({"pid": name, "name": name, "slot": 1, "item": item, "n": n, "price": price});
        let (mut game, mut catalog) = earning_farm(|me| (me["pid"], me["barn"]) = (json!("me"), json!({"egg": 3, "bread": 2})));
        catalog["items"].as_array_mut().unwrap().iter_mut().for_each(|item| item["kind"] = json!("goods"));
        game["wants_market"] = json!([want("乙", "bread", 9, 5), want("甲", "down", 1, 40), want("丙", "egg", 2, 20), want("me", "egg", 5, 20), want("me", "bread", 5, 24), want("戊", "bread", 200, 14), want("丁", "bread", 143, 20)]);
        let config = Config::default();
        let rows = sections(&game, &catalog, &config).into_iter().find(|s| s.title == "求购和摆摊").unwrap().rows;
        let told: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.detail.as_str(), r.choices[0].label.as_str())).collect();
        assert_eq!(told, [("丙", "要鸡蛋 ×2，每个 20 金币，商店 12，你有 3 个", "卖 2 个 38 金币"), ("丁", "要面包 ×143，每个 20 金币，商店 10，你有 2 个，专门做每分钟 0.63 金币", "卖 2 个 38 金币"),
            ("戊", "要面包 ×200，每个 14 金币，商店 10，你有 2 个，专门做每分钟 0.35 金币", "卖 2 个 27 金币"), ("乙", "要面包 ×9，每个 5 金币，商店 10，你有 2 个", "卖 2 个 9 金币"),
            ("甲", "要鹅绒 ×1，每个 40 金币，商店 24，你有 0 个", "你没有")], "what pays off comes first");
        assert_eq!(rows.iter().map(|r| (r.is_todo(&config), r.is_folded())).collect::<Vec<_>>(), [(true, false), (true, false), (false, false), (false, false), (false, true)]);
        catalog["items"].as_array_mut().unwrap().push(json!({"id": "omelet", "name": "蛋饼", "kind": "goods", "today": 30}));
        catalog["recipes"].as_array_mut().unwrap().push(json!({"id": "omelet", "name": "蛋饼", "level": 3, "minutes": 60, "needs": {"egg": 1}}));
        let recipes = rows_of(&sections(&game, &catalog, &config), "配方");
        assert!(recipes[0].1.ends_with("，每分钟 0.19 金币，卖给求购的人有 0.63"), "{:?}", recipes[0]);
        assert_eq!([recipes[0].0.as_str(), recipes[1].0.as_str()], ["面包", "蛋饼"], "0.30 is less than what somebody pays for bread");
        assert!(!rows[0].is_todo(&Config { sell_wanted: true, ..config }), "the app sells it with the next check");
        assert_eq!(rows[3].choices[0].kind, Kind::Spend, "it asks again before a bad deal");
        let request = rows[3].choices[0].request.as_ref().unwrap();
        assert_eq!((request.route, &request.body), ("/want_sell", &json!({"pid": "乙", "slot": 1, "count": 2})));
        game["me"]["barn"] = json!({});
        let rows = sections(&game, &catalog, &Config::default()).into_iter().find(|s| s.title == "求购和摆摊").unwrap().rows;
        let told: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.is_folded())).collect();
        assert_eq!(told, [("丁", false), ("戊", false), ("乙", true), ("甲", true), ("丙", true)], "what is worth making stays in sight");
    }

    #[test]
    fn helps_everyone_with_one_button() {
        let help = |left: i64| {
            let game = json!({"me": {"help_left": left}, "neighbors": [{"pid": "a", "farm_name": "甲", "level": 3}]});
            sections(&game, &catalog(), &tomatoes()).into_iter().find(|s| s.title == "邻居").unwrap().rows
        };
        let (rows, config) = (help(5), Config::default());
        assert_eq!(rows.iter().map(|r| r.is_todo(&config)).collect::<Vec<_>>(), [true, false]);
        assert_eq!(rows[0].choices[0].request.as_ref().unwrap().body, json!({"pid": null, "what": "water", "left": 5}));
        assert!(help(0).iter().all(|r| !r.is_todo(&config)) && help(0)[1].is_folded() && !help(0)[0].is_folded());
    }

    #[test]
    fn offers_a_poop_for_every_friend_while_some_are_left() {
        let friends = |left: i64| {
            let person = |pid: &str, friend: bool, author: bool| json!({"pid": pid, "name": pid, "farm_name": "", "level": 9, "friend": friend, "author": author});
            let game = json!({"me": {"poop_left": left}, "neighbors": [person("甲", true, false), person("作者", true, true), person("乙", false, false)],
                "friends": {"count": 1, "max": 50, "in": [], "out": []}});
            sections(&game, &catalog(), &tomatoes()).into_iter().find(|s| s.title == FRIENDS).unwrap().rows
        };
        let buttons = |left: i64| -> Vec<(String, String, Option<Value>)> {
            let rows = friends(left);
            let all = rows.iter().flat_map(|row| row.choices.iter().map(move |choice| (row, choice))).filter(|(_, c)| c.label.starts_with('拉'));
            all.map(|(row, c)| (row.name.clone(), c.label.clone(), c.request.as_ref().map(|r| json!([r.route, r.body["pid"]])))).collect()
        };
        assert_eq!(buttons(9), [
            ("拉屎".into(), "拉一圈".into(), Some(json!(["/poop", null]))),
            ("甲".into(), "拉一坨".into(), Some(json!(["/poop", "甲"]))),
        ]);
        assert_eq!(buttons(0).into_iter().map(|b| b.2).collect::<Vec<_>>(), [None, None]);
        let row = &friends(9)[1];
        assert_eq!(row.detail, "今天还能拉 9 坨，每家每天一坨，对方扫掉能得肥料");
        assert!(!row.is_todo(&Config::default()) && !row.is_folded(), "it brings the player nothing, so nobody is asked to do it");
    }

    #[test]
    fn lists_who_is_a_friend_and_who_can_become_one() {
        let person = |pid: &str, friend: bool, author: bool| json!({"pid": pid, "name": pid, "farm_name": "", "level": 9, "friend": friend, "author": author});
        let friends = |count: i64, config: &Config| {
            let game = json!({"me": {}, "neighbors": [person("甲", true, false), person("作者", true, true), person("乙", false, false), person("丙", false, false)],
                "friends": {"count": count, "max": 50, "in": [person("丁", false, false)], "out": [person("丙", false, false), person("戊", false, false)]}});
            sections(&game, &catalog(), config).into_iter().find(|s| s.title == FRIENDS).unwrap().rows
        };
        let config = Config::default();
        let rows = friends(12, &config);
        let told: Vec<_> = rows.iter().map(|r| {
            let buttons: Vec<_> = r.choices.iter().map(|c| (c.label.as_str(), c.request.as_ref().map_or("", |r| text(&r.body["op"])), c.kind)).collect();
            (r.name.as_str(), r.detail.as_str(), buttons, r.is_folded())
        }).collect();
        assert_eq!(told, [
            ("现在", "12/50 个，等 2 个人回应", vec![], false),
            ("丁", "9 级，想加你", vec![("同意", "accept", Kind::Todo(Auto::Friends)), ("拒绝", "decline", Kind::Option)], false),
            ("丙", "9 级，还没回应", vec![("撤回", "cancel", Kind::Option)], true),
            ("戊", "9 级，还没回应", vec![("撤回", "cancel", Kind::Option)], true),
            ("甲", "9 级，是好友", vec![("删好友", "remove", Kind::Spend)], true),
            ("乙", "9 级，是邻居", vec![("加好友", "add", Kind::Option)], true),
        ], "the author stays a friend for good");
        assert!(rows[1].is_todo(&config) && !rows[1].is_todo(&Config { friends: true, ..Default::default() }));

        let full = friends(50, &config);
        assert!(full[1].choices[0].request.is_none() && full[1].choices[1].request.is_some() && full[5].choices[0].request.is_none());
        let detail = |count: i64, on: bool| friends(count, &Config { friends: on, ..Default::default() })[0].detail.clone();
        assert_eq!(detail(43, true), "43/50 个，等 2 个人回应。不再主动加人，剩下的 5 个位子留给你自己用");
        assert_eq!([detail(42, true), detail(43, false)], ["42/50 个，等 2 个人回应", "43/50 个，等 2 个人回应"]);
        let old = sections(&json!({"me": {}, "neighbors": []}), &catalog(), &config);
        assert!(old.iter().find(|s| s.title == FRIENDS).unwrap().rows.is_empty(), "the game told nothing about friends");
    }

    #[test]
    fn tells_what_is_in_the_pens_and_machines() {
        let mut catalog = catalog();
        catalog["animals"] = json!([{"id": "hen", "name": "鸡"}]);
        catalog["recipes"] = json!([{"id": "jam", "name": "果酱"}]);
        let game = json!({"me": {"pens": [{"animal": "hen", "fed_at": 10.0, "ready_at": 90.0}, {"animal": "hen", "baby": true}, null],
                                 "workshop": {"slots": [{"recipe": "jam", "at": 5.0, "ready_at": 65.0}, null]}}});
        let place = |id: &str, name: &str, since: f64, ready_at: Option<f64>, young: bool| Place { id: id.into(), name: name.into(), since, ready_at, young };
        assert_eq!(pens(&game, &catalog), [place("hen", "鸡", 10.0, Some(90.0), false), place("hen", "鸡幼崽", 0.0, None, true), Place::default()]);
        assert_eq!(machines(&game, &catalog), [place("jam", "果酱", 5.0, Some(65.0), false), Place::default()]);
        assert!(machines(&json!({"me": {}}), &catalog).is_empty(), "there is no workshop yet");
    }

    /// With wheat a plot earns a gold in 8.75 minutes, and with bread a machine earns four in 20.75.
    fn earning(change: impl Fn(&mut Value)) -> Vec<Section> {
        let (game, catalog) = earning_farm(change);
        sections(&game, &catalog, &Config { crop: "wheat".into(), deliver_orders: true, ..Default::default() })
    }

    fn earning_farm(change: impl Fn(&mut Value)) -> (Value, Value) {
        let item = |id: &str, name: &str, today: i64| json!({"id": id, "name": name, "today": today});
        let animal = |id: &str, name: &str, price: i64, hours: i64, product: &str, level: i64| {
            json!({"id": id, "name": name, "price": price, "hours": hours, "product": product, "count": 1, "feed": 1, "level": level})
        };
        let catalog = json!({"feed_price": 1, "perks": [{"id": "harvest", "name": "丰收", "desc": "收成更多"}, {"id": "angler", "name": "渔获", "desc": "鱼更贵"}],
            "items": [item("wheat", "小麦", 1), item("carrot", "胡萝卜", 1), item("bread", "面包", 10), item("toast", "吐司", 11), item("egg", "鸡蛋", 12), item("down", "鹅绒", 24)],
            "crops": [{"id": "carrot", "level": 1, "minutes": 30, "yield": 3, "seed": 2}, {"id": "wheat", "level": 1, "minutes": 10, "yield": 2, "seed": 1},
                      {"id": "rose", "level": 9, "minutes": 10, "yield": 20, "seed": 1}],
            "recipes": [{"id": "toast", "name": "吐司", "level": 3, "minutes": 60, "price": 11, "needs": {"wheat": 12}},
                        {"id": "bread", "name": "面包", "level": 3, "minutes": 20, "price": 10, "needs": {"wheat": 6}}],
            "animals": [animal("hen", "鸡", 17, 2, "egg", 1), animal("goose", "大鹅", 50, 3, "down", 2), animal("cow", "牛", 5, 1, "down", 9)]});
        let mut me = json!({"level": 5, "barn": {}, "plots": [null, null, null, null, null], "workshop": {"slots": [null]},
            "pens": [{"animal": "hen", "fed_at": 1000.0, "ready_at": 4600.0}]});
        change(&mut me);
        (json!({"now": 1000.0, "gold": 90_000, "me": me}), catalog)
    }

    fn rows_of(page: &[Section], title: &str) -> Vec<(String, String)> {
        page.iter().find(|s| s.title == title).unwrap().rows.iter().map(|r| (r.name.clone(), r.detail.clone())).collect()
    }

    #[test]
    fn tells_what_every_place_earns_with_an_order() {
        let detail = |gold: i64, barn: Value, items: Value| {
            let page = earning(|me| {
                me["barn"] = barn.clone();
                me["orders"] = json!([{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": gold, "items": items}]);
            });
            rows_of(&page, "订单").remove(0).1
        };
        let nine = json!({"carrot": 9});
        assert_eq!(detail(40, json!({}), nine.clone()), "胡萝卜 0/9\n大约还要 25 分钟，每块地每分钟 0.46 金币");
        assert_eq!(detail(40, json!({"wheat": 6}), json!({"bread": 1})), "面包 0/1\n大约还要 21 分钟，每台机器每分钟 1.64 金币");
        let all = detail(90, json!({"wheat": 6}), json!({"bread": 1, "carrot": 3, "egg": 1}));
        assert_eq!(all, "面包 0/1，胡萝卜 0/3，鸡蛋 0/1\n大约还要 1 小时，每块地每分钟 0.50 金币，每台机器 0.84，每个栏位 0.40");
        assert_eq!(detail(20, json!({}), nine.clone()), "胡萝卜 0/9\n大约还要 25 分钟，赚头小，占 9 点额度只多赚 6 金币");
        assert_eq!(detail(10, json!({}), nine.clone()), "胡萝卜 0/9\n大约还要 25 分钟，不划算，少赚约 4 金币");
        assert_eq!(detail(40, nine.clone(), nine.clone()), "胡萝卜 9/9");
        assert_eq!(detail(8, nine.clone(), nine), "胡萝卜 9/9\n不划算，少赚约 1 金币");
        // Crates take nothing of the day.
        let crates = |gold: i64| {
            let ship = json!({"here": true, "leave_at": 90_000.0, "crates": [{"item": "carrot", "n": 9, "gold": gold}]});
            rows_of(&earning(|me| me["ship"] = ship.clone()), "货船和公会").remove(0).1
        };
        assert_eq!(crates(15), "胡萝卜 0/9\n大约还要 25 分钟，赚头小，只多赚 1 金币");
        assert_eq!(crates(40), "胡萝卜 0/9\n大约还要 25 分钟，每块地每分钟 0.46 金币");
    }

    #[test]
    fn tells_why_a_machine_cannot_make_something_now() {
        let button = |slot: Value, wheat: i64| {
            let page = earning(|me| (me["workshop"]["slots"], me["barn"]) = (json!([slot]), json!({"wheat": wheat})));
            let bread = page.into_iter().find(|s| s.title == "配方").unwrap().rows.into_iter().find(|r| r.name == "面包").unwrap();
            (bread.choices[0].label.clone(), bread.choices[0].request.is_some(), bread.is_folded())
        };
        let busy = json!({"recipe": "toast", "at": 900.0, "ready_at": 4500.0});
        assert_eq!(button(Value::Null, 6), ("做一份".into(), true, false));
        assert_eq!(button(busy.clone(), 6), ("没有空机器".into(), false, true));
        assert_eq!(button(Value::Null, 5), ("材料不够".into(), false, true));
        assert_eq!(button(busy, 5), ("材料不够".into(), false, true), "waiting for a machine would not help");
    }

    #[test]
    fn tells_which_orders_have_to_wait_for_the_next_day() {
        let detail = |barn: Value, day_end: Value| {
            let (mut game, catalog) = earning_farm(|me| {
                (me["barn"], me["day_value_left"]) = (barn.clone(), json!(0));
                me["orders"] = json!([{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": 40, "items": {"carrot": 9}}]);
            });
            game["day_end"] = day_end;
            rows_of(&sections(&game, &catalog, &Config { crop: "wheat".into(), ..Default::default() }), "订单").remove(0).1
        };
        let clock = thefts::local(4600).1;
        assert_eq!(detail(json!({}), json!(4600.0)), format!("胡萝卜 0/9\n大约 25 分钟做好，今天的额度用完了，{clock} 恢复后交，每块地每分钟 0.46 金币"));
        assert_eq!(detail(json!({"carrot": 9}), json!(4600.0)), format!("胡萝卜 9/9\n今天的额度用完了，{clock} 恢复后交"));
        assert_eq!(detail(json!({}), Value::Null), "胡萝卜 0/9\n大约 25 分钟做好，今天的额度用完了，明天恢复后交，每块地每分钟 0.46 金币");
    }

    #[test]
    fn tells_why_an_order_waits_for_others() {
        let order = |slot: i64, value: i64, gold: i64, items: Value| json!({"slot": slot, "id": slot, "ready": true, "value": value, "gold": gold, "items": items});
        let second = |left: i64, orders: Value| {
            let page = earning(|me| (me["barn"], me["day_value_left"], me["orders"]) = (json!({"egg": 1}), json!(left), orders.clone()));
            let gold = number(&orders[1]["gold"]);
            rows_of(&page, "订单").into_iter().find(|(name, _)| *name == format!("{gold} 金币")).unwrap().1
        };
        let nine = json!({"carrot": 9});
        let two = |gold: i64| json!([order(0, 9, 80, nine.clone()), order(1, 9, gold, nine.clone())]);
        assert_eq!(second(5, two(40)), "胡萝卜 0/9\n大约 50 分钟做好，今天的额度先给更赚的单，明天恢复后交，每块地每分钟 0.46 金币");
        assert_eq!(second(5, two(25)), "胡萝卜 0/9\n大约 50 分钟做好，今天的额度先给更赚的单，明天恢复后交，赚头一般，占 9 点额度只多赚 11 金币");
        let egg = json!({"egg": 1});
        assert_eq!(second(15, json!([order(0, 9, 80, nine), order(1, 20, 60, egg.clone())])), "鸡蛋 1/1\n占的额度最多，等别的单先交，今天最后交");
        // Nothing else is to come today. The app hands it over at once, so it only stays on the list if the game refuses it.
        let alone = json!([order(0, 9, 80, json!({"golden_egg": 1})), order(1, 20, 60, egg)]);
        assert_eq!(second(19, alone.clone()), "鸡蛋 1/1\n超出今天剩下的额度，游戏不收的话，明天恢复后交");
        assert_eq!(second(20, alone), "鸡蛋 1/1");
    }

    #[test]
    fn the_order_that_comes_first_is_on_top() {
        let order = |slot: i64, gold: i64| json!({"slot": slot, "id": slot, "ready": true, "value": 9, "gold": gold, "items": {"carrot": 9}});
        let page = earning(|me| {
            me["orders"] = json!([{"slot": 0, "ready": false, "at": 1600.0}, order(1, 40), order(2, 90)]);
            me["daily"] = json!([order(0, 60)]);
        });
        let names: Vec<String> = rows_of(&page, "订单").into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["90 金币", "60 金币", "40 金币", "空着"]);
    }

    #[test]
    fn tells_what_is_left_of_the_daily_limit() {
        let limit = |left: Value, end: Value| day_limit(&json!({"day_end": end, "me": {"day_value_left": left, "day_value_max": 729}}));
        let clock = thefts::local(4600).1;
        assert_eq!(limit(json!(591), json!(4600.0)), format!("还剩 591/729 点，{clock} 恢复"));
        assert_eq!(limit(json!(0), json!(4600.0)), format!("用完了，{clock} 恢复"));
        assert_eq!(limit(json!(-3), Value::Null), "用完了，明天恢复");
        assert_eq!(limit(Value::Null, json!(4600.0)), "", "unknown");
    }

    #[test]
    fn shows_the_stars_and_what_can_be_done_with_pairs_and_young_ones() {
        let (game, mut catalog) = earning_farm(|me| {
            me["barn"] = json!({"gold_egg": 1});
            me["pens"] = json!([{"animal": "hen", "sex": "f", "star": 2, "fed_at": 1000.0, "ready_at": 4600.0}, {"animal": "hen", "sex": "m", "star": 1, "fed_at": null},
                {"animal": "goose", "sex": "f", "star": 1, "rest_until": 8200.0, "fed_at": null}, {"animal": "goose", "sex": "m", "star": 1, "fed_at": null},
                {"animal": "cow", "sex": "f", "star": 3, "baby": true, "grow": 1, "grow_need": 3, "fed_at": 1000.0, "ready_at": 4600.0}]);
            me["nursery"] = json!([{"kind": "goose", "star": 2, "sex": "f", "hatch_at": 900.0}, {"kind": "hen", "star": null, "hatch_at": 8200.0}]);
        });
        catalog["ranch"] = json!({"breed_cost": 0.2, "breed_hours_x": 2, "baby_refund": 0.2, "rare_of": {"hen": "gold_egg", "goose": "yarn"}});
        catalog["items"].as_array_mut().unwrap().push(json!({"id": "gold_egg", "name": "金蛋", "today": 150}));
        let page = sections(&game, &catalog, &Config::default());
        let ranch = &page.iter().find(|s| s.title == "牧场").unwrap().rows;
        let row = |name: &str| {
            let row = ranch.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}"));
            let choices = row.choices.iter().map(|c| format!("{}{}", c.label, if c.request.is_some() { "" } else { " (not now)" }));
            (row.detail.clone(), choices.collect::<Vec<_>>())
        };
        assert!(row("鸡").0.starts_with("2 星，1 小时后能收，每分钟 "), "{}", row("鸡").0);
        assert_eq!(row("牛幼崽").0, "3 星，长大 1/3，1 小时后再喂");
        assert_eq!(row("大鹅幼崽"), ("2 星，在产房里".into(), vec!["放进牧场 (not now)".into(), "送走，得 10 金币".into()]));
        assert_eq!(row("鸡幼崽"), ("2 小时后出生".into(), vec![]));
        assert_eq!(row("一对鸡"), ("能配种，4 小时后生".into(), vec!["配种 3 金币".into(), "放金蛋配 3 金币".into()]));
        assert_eq!(row("一对大鹅"), ("配过了，再歇 2 小时".into(), vec!["配种 10 金币 (not now)".into()]));
        let bodies: Vec<_> = ranch.iter().filter(|r| r.name == "一对鸡").flat_map(|r| &r.choices).map(|c| c.request.as_ref().unwrap().body.clone()).collect();
        assert_eq!(bodies, [json!({"action": "breed", "a": 0, "b": 1, "boost": false}), json!({"action": "breed", "a": 0, "b": 1, "boost": true})]);
    }

    #[test]
    fn lists_first_what_earns_most_in_a_minute() {
        let page = earning(|_| ());
        let pair = |name: &str, detail: &str| (name.to_owned(), detail.to_owned());
        assert_eq!(rows_of(&page, CROPS), [pair("小麦", "每分钟 0.11 金币，8 分钟收 2.0 个"), pair("胡萝卜", "每分钟 0.04 金币，24 分钟收 3.0 个")]);
        assert_eq!(rows_of(&page, "配方"), [pair("面包", "小麦 0/6，20 分钟，卖 10 金币，每分钟 0.19 金币"), pair("吐司", "小麦 0/12，1 小时，卖 11 金币，还不如直接卖原料")]);
        let ranch = rows_of(&page, "牧场");
        assert!(ranch.contains(&pair("鸡", "1 小时后能收，每分钟 0.09 金币")), "{ranch:?}");
        let sold: Vec<_> = ranch.into_iter().filter(|(name, _)| name.starts_with('买')).collect();
        assert_eq!(sold, [pair("买大鹅", "3 小时产一次鹅绒，吃 1 份饲料，扣掉买价平均每分钟 0.12 金币"), pair("买鸡", "2 小时产一次鸡蛋，吃 1 份饲料，扣掉买价平均每分钟 0.09 金币"),
            pair("买牛", "1 小时产一次鹅绒，吃 1 份饲料，扣掉买价平均每分钟 0.38 金币")], "what comes at a later level stands last");
    }

    #[test]
    fn lists_the_crops_to_choose_from_with_the_best_one_first() {
        let (game, mut catalog) = earning_farm(|_| ());
        let listed = |catalog: &Value| -> Vec<(String, i64, f64)> {
            crops(&game, catalog, &Config::default()).into_iter().map(|c| (c.id, c.level, (c.rate * 100.0).round())).collect()
        };
        let crop = |id: &str, level: i64, rate: f64| (id.to_owned(), level, rate);
        assert_eq!(listed(&catalog), [crop("wheat", 1, 11.0), crop("carrot", 1, 4.0), crop("rose", 9, 0.0)]);
        catalog["crops"][0]["yield"] = json!(5);
        assert_eq!(listed(&catalog), [crop("wheat", 1, 11.0), crop("carrot", 1, 12.0), crop("rose", 9, 0.0)], "the one that the app plants comes first");
    }

    #[test]
    fn counts_the_cost_and_the_time_of_what_is_missing() {
        let config = Config { crop: "wheat".into(), make_goods: true, ..Default::default() };
        let farm = |barn: Value| {
            let (mut game, mut catalog) = earning_farm(|_| ());
            game["me"]["barn"] = barn;
            let item = |id: &str, name: &str, kind: &str, today: i64| json!({"id": id, "name": name, "kind": kind, "today": today});
            let items = [item("ore", "金矿", "ore", 20), item("ruby", "红宝石", "ore", 100), item("bar", "金锭", "goods", 200), item("ring", "戒指", "goods", 540), item("juice", "胡萝卜汁", "goods", 12)];
            catalog["items"].as_array_mut().unwrap().extend(items);
            let recipe = |id: &str, name: &str, minutes: i64, price: i64, needs: Value| json!({"id": id, "name": name, "level": 3, "minutes": minutes, "price": price, "needs": needs});
            catalog["recipes"] = json!([recipe("juice", "胡萝卜汁", 20, 12, json!({"carrot": 9})), recipe("bar", "金锭", 240, 200, json!({"ore": 5})), recipe("ring", "戒指", 300, 540, json!({"bar": 1, "ruby": 1}))]);
            (game, catalog)
        };
        let told = |barn: Value| {
            let (game, catalog) = farm(barn);
            rows_of(&sections(&game, &catalog, &config), "配方").into_iter().map(|(name, detail)| (name, detail.split_once("卖 ").unwrap().1.to_owned())).collect::<Vec<_>>()
        };
        let pair = |name: &str, detail: &str| (name.to_owned(), detail.to_owned());
        assert_eq!(told(json!({"ore": 5, "carrot": 9})), [pair("戒指", "540 金币，每分钟 0.63 金币"), pair("金锭", "200 金币，每分钟 0.42 金币"), pair("胡萝卜汁", "12 金币，每分钟 0.14 金币")]);
        assert_eq!(told(json!({"ore": 5, "ruby": 1})), [pair("戒指", "540 金币，每分钟 0.63 金币"), pair("金锭", "200 金币，每分钟 0.42 金币，做成戒指合起来有 0.63"), pair("胡萝卜汁", "12 金币，为它现种不划算")]);
        assert_eq!(told(json!({"bar": 1, "ruby": 1}))[0], pair("戒指", "540 金币，每分钟 0.80 金币"), "the bar is there already");
        let (game, catalog) = farm(json!({"ore": 5, "ruby": 1}));
        assert_eq!(usual_income(&game, &catalog, &config), "每块地 0.11 金币（小麦），每台机器 0.63（戒指），每个栏位 0.09");
    }

    #[test]
    fn shows_the_price_that_the_gold_per_minute_is_counted_with() {
        let config = Config { crop: "wheat".into(), make_goods: true, ..Default::default() };
        let told = |today: i64| {
            let (mut game, mut catalog) = earning_farm(|_| ());
            game["me"]["barn"] = json!({"ore": 5});
            let items = [json!({"id": "ore", "name": "金矿", "kind": "ore", "today": 20}), json!({"id": "bar", "name": "金锭", "kind": "goods", "base": 200, "today": today})];
            catalog["items"].as_array_mut().unwrap().extend(items);
            catalog["recipes"] = json!([{"id": "bar", "name": "金锭", "level": 3, "minutes": 240, "price": 200, "needs": {"ore": 5}}]);
            rows_of(&sections(&game, &catalog, &config), "配方").remove(0).1
        };
        assert_eq!(told(260), "金矿 5/5，4 小时，卖 260 金币，每分钟 0.66 金币");
        assert_eq!(told(140), "金矿 5/5，4 小时，卖 200 金币，每分钟 0.42 金币", "it waits for a better day");
    }

    #[test]
    fn tells_what_one_more_place_or_level_adds_in_a_day() {
        let next = json!({"price": 900, "level": 5});
        let perk = |id: &str, level: i64| json!({"id": id, "level": level, "price": 100, "bonus": 0.0, "next_bonus": 0.1});
        let page = earning(|me| {
            (me["next_plot"], me["next_pen"], me["workshop"]["next_slot"]) = (next.clone(), next.clone(), next.clone());
            (me["perk_cap"], me["perks"]) = (json!(9), json!([perk("harvest", 2), perk("angler", 2)]));
        });
        let detail = |title: &str, name: &str| rows_of(&page, title).into_iter().find(|(n, _)| n == name).unwrap().1;
        assert_eq!(detail("菜地", "开地"), "现在 5 块，多一块每天约多赚 165 金币");
        assert_eq!(detail("加工坊", "多一台机器"), "每天约多赚 278 金币");
        assert_eq!(detail("牧场", "多一个栏位"), "现在空着 0 个，每天约多赚 178 金币");
        // A tenth more of two wheat on each of five plots, every 8.75 minutes.
        assert_eq!(detail("升级", "丰收"), "2 级，收成更多，每天约多赚 165 金币，1 天回本");
        assert_eq!(detail("升级", "渔获"), "2 级，鱼更贵");
    }

    #[test]
    fn tells_what_better_diving_gear_adds() {
        let gear = |id: &str, name: &str, val: i64, next: i64, price: i64| {
            json!({"id": id, "name": name, "lv": 1, "val": val, "next": {"val": next, "price": price, "level": 5, "needs": {"egg": 10}}})
        };
        let page = earning(|me| {
            me["dive"] = json!({"level": 5, "left": 2, "daily": 3, "air": 90, "deep": 2, "deep_name": "海草林",
                "gears": [gear("tank", "氧气瓶", 66, 80, 2000), gear("suit", "潜水服", 2, 3, 335)]});
        });
        let told = [("下水", "今天还有 2 次，氧气 90 秒，最深能到海草林，一次约捞 150 金币"), ("氧气瓶", "现在 1 级，升级要 鸡蛋 0/10\n升了也不会多赚"),
                    ("潜水服", "现在 1 级，升级要 鸡蛋 0/10\n每天约多赚 345 金币，2 天回本")];
        assert_eq!(rows_of(&page, "潜水"), told.map(|(name, detail)| (name.to_owned(), detail.to_owned())));
    }

    #[test]
    fn tells_what_the_places_usually_earn() {
        let config = Config { crop: "wheat".into(), ..Default::default() };
        let told = |change: fn(&mut Value)| {
            let (game, catalog) = earning_farm(change);
            usual_income(&game, &catalog, &config)
        };
        assert_eq!(told(|_| ()), "每块地 0.11 金币（小麦），每台机器 0.19（面包），每个栏位 0.09");
        assert_eq!(told(|me| (me["pens"], me["workshop"]) = (json!([null]), Value::Null)), "每块地 0.11 金币（小麦）");
    }

    /// Prints the page for a saved game state, to compare with the real game.
    #[test]
    #[ignore]
    fn prints_the_page_for_a_saved_state() {
        let saved = std::fs::read_to_string(std::env::var("FARM_TEST_STATE").unwrap()).unwrap();
        let game: Value = serde_json::from_str(&saved).unwrap();
        // With the switches of a real farm, if FARM_TEST_CONFIG names its file.
        let config = std::env::var("FARM_TEST_CONFIG").map_or_else(|_| tomatoes(), |file| serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap());
        for section in sections(&game, &game["catalog"], &config) {
            println!("## {} ({} rows)", section.title, section.rows.len());
            for row in section.rows {
                let choices = row.choices.iter().map(|c| format!("[{} {:?}]", c.label, c.kind));
                let place = if row.is_folded() { "folded" } else if row.is_todo(&Config::default()) { "TODO" } else { "" };
                println!("- {place} {} | {} | {}", row.name, row.detail.replace('\n', " / "), choices.collect::<Vec<_>>().join(" "));
            }
        }
    }
}

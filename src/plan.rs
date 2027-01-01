//! Decides what the automatic jobs do next, from the current game state.

use crate::bot::{Config, AUTO_CROP, MAX_UPGRADE_COST, UPGRADE_RESERVE};
use crate::club;
use crate::dive;
use crate::eta::{self, Load, Served, Time};
use crate::folk::{self, Errand};
use crate::friends;
use crate::market;
use crate::menu::{act, is_true, item_info, list, needs, number, ready_animals, ready_crafts, rewards, text, waiting_animals, Request};
use crate::worth::{Worth, ANIMAL_DAYS, DAY};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const ORDER_CROPS: i64 = 60; // The most of one crop that any order has asked for
const ORDER_GOODS: i64 = 2; // The same for goods from the machines
const KEEP_FINDS: i64 = 20; // Ore and finds that tools, goods or the museum need. Orders never ask for any
pub const SELL_VALUE: i64 = 10; // Sell only when the spare ones bring this much gold
const SEED_MONEY: i64 = 500; // The most gold for the seeds of one planting, ...
const SEED_MONEY_GROWTH: i64 = 4; // ... or this many times the square of the level, by which orders pay more too
/// About how much gold a day one more level brings: three energy whenever the bar was full, and one cast.
const GYM_GAINS: [(&str, f64); 2] = [("stam", 10.0), ("arm", 3.0)];
const LUNG: f64 = 2.0; // Seconds of air that one more level of the lungs brings
pub const SAME_KIND: usize = 2; // Orders ask for all kinds of products, so not every pen gets the same animal
const SWAP_GAIN: f64 = 25.0; // Gold a day that a new animal must bring more. It starts without any love, which costs some of it
const SWAP_DAYS: f64 = 4.0; // And how soon it must have earned its price
const LUCK: f64 = 0.1; // A guess: how often a young animal has a star more than its parents
const MAX_ANIMAL_COST: i64 = 1000; // For one animal or pen. Dearer ones take over a week to pay off.
const MAX_PICK_COST: i64 = 5000;
pub const QUICK_DAYS: f64 = 10.0; // A perk that takes longer to pay off waits for everything that pays off sooner
const SLOWEST_DAYS: f64 = 90.0; // And one that takes longer than this is not bought at all
const LONG_TERM_LEVEL: i64 = 9; // From here on, nothing else is left that does
const LONG_TERM_PENS: usize = 6;
pub const OWN_CROP_PLOTS: usize = 2; // Orders never take these plots, so the machines keep getting wheat
const OVEN_ROUNDS: i64 = 2; // Wheat for so many loaves is kept growing for each machine
/// The parts of other goods keep, but a request may be gone tomorrow. So it comes first when it earns nearly as much.
const CANNOT_WAIT: f64 = 1.1;
const TASK_MARGIN: f64 = 120.0; // A task has to be done this many seconds before the day ends
pub const BREAD: &str = "bread"; // Made whenever no order needs something else
const MAP: &str = "treasure_map";
/// A pet that finds more ore.
pub const MOLE: &str = "gold_mole";

#[derive(Clone, Copy)]
pub struct Want<'a> {
    item: &'a str,
    count: i64,
    /// When the ship leaves. Orders have none.
    deadline: Option<f64>,
}

/// The barn after everything that can be delivered now, and what is still wanted, in order of importance.
pub struct Outlook<'a> {
    pub stock: HashMap<&'a str, i64>,
    wanted: Vec<Want<'a>>,
    pub deliveries: Vec<Request>,
    pub served: Vec<Served>,
    /// What the people of the towns ask for and the farm can do now.
    pub errands: Vec<Errand<'a>>,
    /// The crates that the next ship may ask for.
    ships: BTreeMap<String, Load>,
}

impl Outlook<'_> {
    /// How many of an item wait for the next ship and are not for anybody who pays clearly less.
    pub fn for_ship(&self, item: &str) -> i64 {
        self.ships.get(item).filter(|load| load.pays).map_or(0, |load| load.count)
    }
}

pub fn stock_of(stock: &HashMap<&str, i64>, item: &str) -> i64 {
    stock.get(item).copied().unwrap_or(0)
}

fn time(game: &Value) -> f64 {
    game["now"].as_f64().unwrap_or(0.0)
}

/// Why an open order is swapped for a new one, if it is.
fn swap_reason(slot: i64, served: &[Served]) -> Option<String> {
    let order = eta::find(served, "deliver", slot)?;
    match order.time {
        Time::Never(_) => Some("换掉做不了的订单".into()),
        _ if order.worthwhile => None,
        _ if order.gain < 0.0 => Some(format!("换掉亏本的订单（少赚约 {:.0} 金币）", -order.gain)),
        _ if order.gain < order.share * eta::SHARE_WORTH => Some(format!("换掉赚头小的订单（占 {:.0} 点额度，只多赚 {:.0} 金币）", order.share, order.gain)),
        _ => Some(format!("换掉赚头一般的订单（今天交不了，占 {:.0} 点额度只多赚 {:.0} 金币）", order.share, order.gain)),
    }
}

/// The crate that finishes today's ship task, if it can be filled in time and the reward makes up for its cost.
fn task_crate(game: &Value, catalog: &Value, config: &Config) -> Option<usize> {
    let (me, tasks) = (&game["me"], &game["me"]["tasks"]);
    let open = |t: &Value| t["id"] == "ship" && t["done"] == false && number(&t["have"]) < number(&t["need"]);
    if !config.tasks || !is_true(&me["ship"]["here"]) || !list(&tasks["list"]).any(open) {
        return None;
    }
    let chest = if tasks["bonus"] == false { number(&tasks["bonus_gold"]) } else { 0 };
    let reward = (number(&tasks["gold"]) + chest) as f64;
    let end = |value: &Value| value.as_f64().unwrap_or(f64::INFINITY);
    let time_left = end(&me["ship"]["leave_at"]).min(end(&game["day_end"]) - TASK_MARGIN) - time(game);
    let crates = list(&me["ship"]["crates"]).enumerate().filter(|(_, c)| !is_true(&c["done"]));
    let possible = crates.filter_map(|(i, load)| {
        let (seconds, cost) = eta::alone(game, catalog, config, text(&load["item"]), number(&load["n"]))?;
        let profit = reward + number(&load["gold"]) as f64 - cost;
        (seconds <= time_left && profit > 0.0).then_some((i, profit))
    });
    possible.max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

pub fn outlook<'a>(game: &'a Value, catalog: &Value, config: &Config) -> Outlook<'a> {
    let me = &game["me"];
    let (served, ships) = eta::serve_and_load(game, catalog, config);
    let mut stock: HashMap<&str, i64> = needs(&me["barn"]).map(|(item, count)| (item.as_str(), count)).collect();
    let (mut wanted, mut deliveries) = (Vec::new(), Vec::new());
    let mut errands = if config.towns { folk::errands(game, catalog, config) } else { vec![] };
    errands.retain(|errand| {
        let Some((item, count)) = errand.goods() else { return true };
        let there = stock_of(&stock, item).min(count);
        *stock.entry(item).or_default() -= there; // Neither an order nor the shop gets these
        if there < count {
            wanted.push(Want { item, count: count - there, deadline: game["day_end"].as_f64() });
        }
        there == count
    });
    let ship = &me["ship"];
    let task_crate = task_crate(game, catalog, config);
    if let Some(i) = task_crate {
        let load = &ship["crates"][i];
        let (item, count) = (text(&load["item"]), number(&load["n"]));
        let there = stock_of(&stock, item).min(count);
        *stock.entry(item).or_default() -= there; // Orders must not take these
        if there < count {
            wanted.push(Want { item, count: count - there, deadline: ship["leave_at"].as_f64() });
        } else if config.deliver_orders {
            deliveries.push(act("装船", json!({"action": "ship_load", "crate": i})));
        }
    }
    let daily = list(&me["daily"]).filter(|o| !is_true(&o["done"])).map(|o| (o, "deliver_daily"));
    let normal = list(&me["orders"]).filter(|o| is_true(&o["ready"])).map(|o| (o, "deliver"));
    // Goods, plots and machines go to the order in which they earn most.
    let mut orders: Vec<(&Value, &'static str)> = daily.chain(normal).collect();
    orders.sort_by_key(|(order, action)| eta::position(&served, action, number(&order["slot"])));
    let mut complete = Vec::new();
    for (order, action) in orders {
        let slot = number(&order["slot"]);
        if action == "deliver" && config.skip_orders && swap_reason(slot, &served).is_some() {
            continue;
        }
        let judged = eta::find(&served, action, slot);
        let waits = judged.is_some_and(|s| s.tomorrow || s.last) || action == "deliver" && eta::used_up(me);
        let enough = needs(&order["items"]).all(|(item, count)| stock_of(&stock, item) >= count);
        if enough && config.deliver_orders && !waits {
            for (item, count) in needs(&order["items"]) {
                *stock.entry(item).or_default() -= count;
            }
            let request = act("交订单", json!({"action": action, "slot": order["slot"], "id": order["id"]}));
            complete.push((judged.map_or(0.0, |s| s.share), request));
        } else if action == "deliver" || judged.is_none_or(|s| s.worthwhile) {
            wanted.extend(needs(&order["items"]).map(|(item, count)| Want { item, count, deadline: None }));
        }
    }
    // The last one may go over the daily limit, so that is the largest.
    complete.sort_by(|a, b| a.0.total_cmp(&b.0));
    deliveries.extend(complete.into_iter().map(|(_, request)| request));
    if is_true(&ship["here"]) {
        let open = |(i, load): &(usize, &Value)| !is_true(&load["done"]) && Some(*i) != task_crate;
        for (i, load) in list(&ship["crates"]).enumerate().filter(open) {
            let (item, count) = (text(&load["item"]), number(&load["n"]));
            if config.deliver_orders && stock_of(&stock, item) >= count {
                *stock.entry(item).or_default() -= count;
                deliveries.push(act("装船", json!({"action": "ship_load", "crate": i})));
            } else if eta::find(&served, "ship_load", i as i64).is_none_or(|s| s.worthwhile) {
                wanted.push(Want { item, count, deadline: ship["leave_at"].as_f64() });
            }
        }
        let mut crates = list(&ship["crates"]).peekable();
        if config.deliver_orders && crates.peek().is_some() && crates.all(|c| is_true(&c["done"])) {
            deliveries.push(act("开船", json!({"action": "ship_send"})));
        }
    }
    Outlook { stock, wanted, deliveries, served, errands, ships }
}

/// The crates that are worth filling ahead.
fn to_fill(ships: &BTreeMap<String, Load>) -> impl Iterator<Item = (&str, i64)> {
    ships.iter().filter(|(_, load)| load.pays).map(|(item, load)| (item.as_str(), load.count))
}

pub fn recipe<'a>(me: &Value, catalog: &'a Value, item: &str) -> Option<&'a Value> {
    list(&catalog["recipes"]).find(|r| r["id"] == item && number(&r["level"]) <= number(&me["level"]))
}

/// Everything that is wanted, in order of importance, and how many of it are neither in the barn nor in a machine.
fn missing<'a>(me: &Value, outlook: &Outlook<'a>) -> Vec<(Want<'a>, i64)> {
    let mut supply: HashMap<&str, i64> = outlook.stock.clone();
    for slot in list(&me["workshop"]["slots"]).filter(|s| s.is_object()) {
        *supply.entry(text(&slot["recipe"])).or_default() += 1;
    }
    let rest = outlook.wanted.iter().map(|want| {
        let supply = supply.entry(want.item).or_default();
        let used = want.count.min(*supply);
        *supply -= used;
        (*want, want.count - used)
    });
    rest.collect()
}

/// What this many of an item are made of, if a machine can make it.
fn parts<'a>(me: &Value, catalog: &'a Value, item: &str, count: i64) -> impl Iterator<Item = (&'a str, i64)> {
    let recipe = recipe(me, catalog, item);
    recipe.into_iter().flat_map(|r| needs(&r["needs"])).map(move |(part, each)| (part.as_str(), each * count))
}

/// How much of each item is spoken for, including what the missing goods are made of.
pub fn reserved<'a>(me: &Value, catalog: &'a Value, outlook: &Outlook<'a>) -> HashMap<&'a str, i64> {
    let mut reserved = HashMap::new();
    for want in &outlook.wanted {
        *reserved.entry(want.item).or_default() += want.count;
    }
    for (want, count) in missing(me, outlook) {
        for (part, count) in parts(me, catalog, want.item, count) {
            *reserved.entry(part).or_default() += count;
        }
    }
    reserved
}

/// How many loaves of bread were eaten today, and how many the game allows. It counts either meals or their energy.
pub fn meals_today(mine: &Value, energy: i64) -> (i64, i64) {
    match mine["meals_max"].as_i64() {
        Some(most) => (number(&mine["meals"]), most),
        None => ((number(&mine["food_day"]) + energy - 1) / energy.max(1), number(&mine["food_max"]) / energy.max(1)),
    }
}

/// How many loaves of bread can be eaten in the mine now: no more than the game allows today, and none that is spoken for.
/// Bread is the cheapest food for its energy, and one machine bakes as much as the game allows.
pub fn meals(game: &Value, catalog: &Value, config: &Config) -> i64 {
    let (me, mine) = (&game["me"], &game["me"]["mine"]);
    let energy = number(&catalog["mine_food"][BREAD]);
    if !config.mine_food || energy < 1 {
        return 0;
    }
    let outlook = outlook(game, catalog, config);
    let spare = stock_of(&outlook.stock, BREAD) - stock_of(&reserved(me, catalog, &outlook), BREAD);
    let (eaten, most) = meals_today(mine, energy);
    let today = most - eaten;
    let room = (number(&mine["food_max"]) - number(&mine["fen"])) / energy;
    spare.min(today).min(room).max(0)
}

/// The pet that makes this action pay more. Only the one that follows the player counts.
pub fn best_pet(action: &str) -> Option<&'static str> {
    match action {
        "cast" => Some("cat"),
        "harvest" => Some("corgi"),
        "poop_clean" => Some("dung_beetle"),
        "collect" => Some("dragon"),
        "mine_enter" | "mine_hit" => Some(MOLE),
        _ => None,
    }
}

/// Takes one of everything the museum still needs out of the barn.
fn take_donations(me: &mut Value) {
    let sets = me["museum"]["sets"].take();
    for part in list(&sets).flat_map(|set| list(&set["items"])).filter(|part| is_true(&part["can"])) {
        let item = text(&part["item"]); // Fish have none, they are not kept in the barn
        let left = number(&me["barn"][item]) - 1;
        if left >= 0 {
            me["barn"][item] = json!(left);
        }
    }
    me["museum"]["sets"] = sets;
}

/// The gym lesson that pays for itself soonest, with its price.
fn training(me: &Value) -> Option<(i64, Request)> {
    let gain = |stat: &Value| match text(&stat["id"]) {
        "lung" => dive::more_air(&me["dive"], LUNG),
        other => GYM_GAINS.iter().find(|(id, _)| other == *id).map_or(0.0, |(_, gold)| *gold),
    };
    let days = |stat: &Value| number(&stat["price"]) as f64 / gain(stat);
    let open = |s: &&Value| gain(s) > 0.0 && number(&s["level"]) < number(&s["max"]) && number(&s["need"]) <= number(&me["level"]);
    let stat = list(&me["gym"]["stats"]).filter(open).min_by(|a, b| days(a).total_cmp(&days(b)))?;
    Some((number(&stat["price"]), act("健身", json!({"action": "gym_train", "stat": stat["id"]}))))
}

/// Trades something that the contests give for these goods.
pub fn at_the_stall(coin: &str, goods: &str, id: &str) -> Request {
    act(format!("{coin}换（{goods}）"), json!({"action": "swap", "id": id, "count": 1}))
}

/// Something that the farm gets for marks or pirate coins.
pub struct Trade {
    /// What it takes, how many of them, and how many the farm has.
    pub token: &'static str,
    pub price: i64,
    pub owned: i64,
    /// The rift has only so many a week.
    pub sold_out: bool,
    /// This brings the mole. The others bring a map.
    pub is_mole: bool,
    request: Request,
}

/// What marks and pirate coins are for. The rift has only one map a week, so it comes first.
pub fn treasure_trades(me: &Value, catalog: &Value, config: &Config) -> Vec<Trade> {
    let (rift, items) = (&catalog["wild"], &me["items"]);
    let marks = list(&rift["shop"]).find(|goods| goods["id"] == MAP && number(&me["level"]) >= number(&rift["level"])).map(|goods| Trade {
        token: "徽记",
        price: number(&goods["cost"]),
        owned: number(&items[text(&rift["token"])]),
        sold_out: goods["week"].as_i64().is_some_and(|week| number(&me["wild"]["buys"][MAP]) >= week),
        is_mole: false,
        request: act("徽记换（藏宝图）", json!({"action": "wild_shop", "id": MAP})),
    });
    // The mole costs as much as four maps and finds more ore from then on, which soon brings more than they would.
    let has_mole = list(&me["pets"]).any(|pet| pet["id"] == MOLE && number(&pet["level"]) > 0);
    let is_mole = config.mine && config.pets && !has_mole && list(&catalog["swap"]["list"]).any(|goods| goods["id"] == MOLE);
    let (id, goods) = if is_mole { (MOLE, "寻宝鼹鼠") } else { (MAP, "藏宝图") };
    let price = list(&catalog["swap"]["list"]).find(|goods| goods["id"] == id).and_then(|goods| needs(&goods["need"]).next());
    let coins = price.map(|(coin, price)| Trade {
        token: "海盗金币",
        price,
        owned: number(&items[coin]),
        sold_out: false,
        is_mole,
        request: at_the_stall("海盗金币", goods, id),
    });
    marks.into_iter().chain(coins).collect()
}

/// The next step to the gold of a treasure map: digs at the red cross, opens a map, or trades something for one or for the mole.
pub fn treasure_step(me: &Value, catalog: &Value, config: &Config) -> Option<Request> {
    if !me["dig_x"].is_null() {
        return Some(act("藏宝图", json!({"action": "map_dig"})));
    }
    if number(&me["items"][MAP]) > 0 {
        return Some(act("藏宝图", json!({"action": "map_open"})));
    }
    treasure_trades(me, catalog, config).into_iter().find(|trade| !trade.sold_out && trade.owned >= trade.price).map(|trade| trade.request)
}

/// Everything except planting, in the order it should happen.
pub fn automatic(game: &Value, catalog: &Value, config: &Config) -> Vec<Request> {
    let mut game = game.clone();
    let mut todo = Vec::new();
    // The museum comes before orders and sales, because it needs only one of each kind.
    if config.donate && number(&game["me"]["museum"]["can"]) > 0 {
        take_donations(&mut game["me"]);
        todo.push(act("捐博物馆", json!({"action": "museum_give", "key": "all"})));
    }
    let (game, me) = (&game, &game["me"]);
    if config.claim_rewards {
        todo.extend(rewards(game, catalog));
    }
    if config.friends {
        todo.extend(friends::answers(game, config));
    }
    let mut outlook = outlook(game, catalog, config);
    let swapped = |slot: i64| config.skip_orders && swap_reason(slot, &outlook.served).is_some();
    let mut trade = market::trade(game, catalog, config, &outlook, swapped);
    todo.append(&mut outlook.deliveries);
    todo.append(&mut trade.requests);
    for (bar, count) in &trade.bars {
        *outlook.stock.entry(bar).or_default() += count; // So the machines do not make them too
    }
    if config.skip_orders {
        // A new order takes half an hour to come, so slow orders stay as long as they add enough.
        for order in list(&me["orders"]).filter(|o| !trade.completed.contains(&number(&o["slot"]))) {
            let Some(name) = swap_reason(number(&order["slot"]), &outlook.served) else { continue };
            todo.push(act(name, json!({"action": "skip_order", "slot": order["slot"]})));
        }
    }
    let mut gold = number(&game["gold"]) - trade.cost;
    let mut pay = |price: i64| {
        let fine = (1..=MAX_UPGRADE_COST).contains(&price) && gold - price >= UPGRADE_RESERVE;
        if fine {
            gold -= price;
        }
        fine
    };
    if config.upgrade {
        for (price, name, action) in tools(me, catalog, config) {
            if pay(price) {
                todo.push(act(name, json!({"action": action})));
            }
        }
    }
    for gear in diving_gear(me, catalog, &Worth::new(me, catalog, config), config) {
        let next = &gear["next"];
        let keep = reserved(me, catalog, &outlook);
        let ready = |(item, count): (&String, i64)| stock_of(&outlook.stock, item) - stock_of(&keep, item) >= count;
        if needs(&next["needs"]).all(ready) && pay(number(&next["price"])) {
            for (item, count) in needs(&next["needs"]) {
                *outlook.stock.entry(item).or_default() -= count;
            }
            todo.push(better_gear(gear));
        } else {
            // Its parts are kept, and the machines make those that are missing.
            outlook.wanted.extend(needs(&next["needs"]).map(|(item, count)| Want { item, count, deadline: None }));
        }
    }
    if config.heroes {
        todo.extend(next_hero(me, catalog, config));
    }
    if config.pets {
        let trainable = |p: &&Value| (1..number(&me["pet_cap"])).contains(&number(&p["level"]));
        for pet in list(&me["pets"]).filter(trainable) {
            if pay(number(&pet["train"])) {
                todo.push(act("训练宠物", json!({"action": "train_pet", "pet": pet["id"]})));
            }
        }
    }
    if config.sell_wanted {
        // Before the machines turn the goods into something for the shop.
        todo.extend(market::sales(game, catalog, config, &mut outlook));
    }
    crafting(game, catalog, config, &mut outlook, &mut todo);
    if config.club {
        todo.extend(club::give(game, catalog, config, &mut outlook));
    }
    if config.stall {
        todo.extend(market::stall(me, catalog, time(game), &mut outlook, |item| may_sell(catalog, config, item)));
    }
    if config.sell_spare {
        selling(me, catalog, config, &outlook, &mut todo);
    }
    animals(game, catalog, config, &mut todo);
    let pick = &me["mine"]["next_pick"];
    let affordable = || {
        let price = number(&pick["price"]);
        price <= MAX_PICK_COST && number(&game["gold"]) - price >= UPGRADE_RESERVE
    };
    let ready = |(item, count): (&String, i64)| number(&me["barn"][item]) >= count;
    if config.mine && pick.is_object() && number(&pick["level"]) <= number(&me["level"]) {
        if needs(&pick["needs"]).all(ready) && affordable() {
            todo.push(act("升级镐子", json!({"action": "upgrade_pick"})));
        }
    }
    if config.gather {
        for spawn in list(&me["forage"]["spawns"]).filter(|s| s["kind"] == "forage") {
            todo.push(act("采集", json!({"action": "forage", "slot": spawn["slot"]})));
        }
        if list(&me["poops"]).count() > 0 {
            todo.push(act("打扫", json!({"action": "poop_clean", "id": "all"})));
        }
    }
    if config.maps {
        todo.extend(treasure_step(me, catalog, config));
    }
    // Everything else pays off sooner.
    if config.gym && todo.is_empty() {
        todo.extend(training(me).filter(|(price, _)| pay(*price)).map(|(_, request)| request));
    }
    todo
}

/// The workshop or its next machine, and the next fishing rod, as far as the player's level allows them, with their prices.
fn tools(me: &Value, catalog: &Value, config: &Config) -> Vec<(i64, &'static str, &'static str)> {
    let mut found = Vec::new();
    let mut add = |part: &Value, name, action| {
        let price = number(&part["price"]);
        if (1..=MAX_UPGRADE_COST).contains(&price) && number(&part["level"]) <= number(&me["level"]) {
            found.push((price, name, action));
        }
    };
    if config.make_goods && me.get("workshop").is_some_and(Value::is_null) {
        add(&catalog["workshop"], "盖加工坊", "buy_workshop");
    } else if config.make_goods {
        add(&me["workshop"]["next_slot"], "加机器", "buy_bench");
    }
    if config.fish {
        add(&me["next_rod"], "升鱼竿", "upgrade_rod");
    }
    found
}

/// How many days a perk or diving gear may take to pay for itself. The slow ones wait until nothing else is left that pays off
/// sooner.
fn patience(me: &Value, catalog: &Value, config: &Config) -> f64 {
    let something_sooner = number(&me["level"]) < LONG_TERM_LEVEL
        || !tools(me, catalog, config).is_empty()
        || config.mine && number(&me["mine"]["pick"]) < 2
        || config.buy_animals && list(&me["pens"]).count() < LONG_TERM_PENS;
    if something_sooner { QUICK_DAYS } else { SLOWEST_DAYS }
}

/// The perk that pays for itself soonest, with its price.
pub fn next_perk<'a>(me: &'a Value, catalog: &Value, config: &Config) -> Option<(i64, &'a str)> {
    let worth = Worth::new(me, catalog, config);
    let days = |perk: &Value| number(&perk["price"]) as f64 / worth.perk(perk);
    let open = list(&me["perks"]).filter(|p| number(&p["level"]) < number(&me["perk_cap"]) && worth.perk(p) > 0.0);
    let best = open.min_by(|a, b| days(a).total_cmp(&days(b)))?;
    (days(best) <= patience(me, catalog, config)).then(|| (number(&best["price"]), text(&best["id"])))
}

/// After how many days the next step of a piece of diving gear has paid for itself and its parts.
pub fn gear_days(me: &Value, gear: &Value, worth: &Worth) -> f64 {
    let parts: f64 = needs(&gear["next"]["needs"]).map(|(item, count)| worth.price(item) * count as f64).sum();
    (number(&gear["next"]["price"]) as f64 + parts) / dive::gear_gain(&me["dive"], gear)
}

/// The diving gear whose next step is worth its price. What pays for itself soonest comes first.
pub fn diving_gear<'a>(me: &'a Value, catalog: &Value, worth: &Worth, config: &Config) -> Vec<&'a Value> {
    if !(config.upgrade && config.dive) {
        return Vec::new();
    }
    let patience = patience(me, catalog, config);
    let open = |g: &&Value| g["next"].is_object() && number(&g["next"]["level"]) <= number(&me["level"]);
    let days = |gear: &Value| gear_days(me, gear, worth);
    let mut gear: Vec<&Value> = list(&me["dive"]["gears"]).filter(open).filter(|g| days(g) <= patience).collect();
    gear.sort_by(|a, b| days(a).total_cmp(&days(b)));
    gear
}

/// Buys the next step of a piece of diving gear.
pub fn better_gear(gear: &Value) -> Request {
    act(format!("升级{}", text(&gear["name"])), json!({"action": "dive_gear", "gear": gear["id"]}))
}

/// Unlocks as many heroes as possible, because each one adds the same bonus until that is full. Universal shards are kept for that.
fn next_hero(me: &Value, catalog: &Value, config: &Config) -> Option<Request> {
    let (hero, rules) = (&me["hero"], &catalog["hero"]);
    let level = |id: &str| number(&hero["have"][id]);
    let shards = |id: &str| number(&hero["sh"][id]);
    let name = |id: &str| catalog["champs"][id]["name"].as_str().unwrap_or(id).to_owned();
    let owned = list_keys(&hero["have"]).count();
    let claimed = |i: usize| list(&hero["got"]).any(|got| number(got) == i as i64);
    let goal = list(&rules["milestones"]).enumerate().find(|(i, _)| !claimed(*i));
    if let Some((i, _)) = goal.filter(|(_, goal)| owned >= 1 && owned as i64 >= number(&goal["need"])) {
        return Some(act("领奖励（英雄）", json!({"action": "hero_claim", "i": i})));
    }
    let costs: Vec<i64> = list(&rules["up"]).map(number).collect();
    let better = list_keys(&hero["have"]).find(|id| {
        let cost = costs.get((level(id) - 1).max(0) as usize);
        level(id) < number(&rules["max_lv"]) && cost.is_some_and(|cost| shards(id) >= *cost)
    });
    if let Some(id) = better {
        return Some(act(format!("升级英雄（{}）", name(id)), json!({"action": "hero_up", "hero": id})));
    }
    let worth = Worth::new(me, catalog, config);
    let locked = list_keys(&rules["role"]).filter(|id| level(id) == 0);
    let best = if number(&hero["free"]) > 0 {
        // A free pick saves the most with a hero that has no shards yet.
        let step = |id: &str| worth.hero_level(id).map_or((0.0, 0), |(gold, missing)| (gold, missing));
        locked.min_by(|a, b| step(b).0.total_cmp(&step(a).0).then(step(b).1.cmp(&step(a).1)))
    } else {
        best_hero(locked, &worth).filter(|id| worth.hero_level(id).is_some_and(|(_, missing)| missing <= number(&hero["shard"])))
    }?;
    Some(act(format!("解锁英雄（{}）", name(best)), json!({"action": "hero_unlock", "hero": best})))
}

/// The hero whose next level brings most gold for the shards that it still takes.
pub fn best_hero<'a>(heroes: impl Iterator<Item = &'a str>, worth: &Worth) -> Option<&'a str> {
    let gain = |id: &'a str| worth.hero_level(id).map(|(gold, missing)| (gold / missing.max(1) as f64, id));
    heroes.filter_map(gain).min_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1))).map(|(_, id)| id)
}

fn list_keys(map: &Value) -> impl Iterator<Item = &str> {
    map.as_object().into_iter().flat_map(|m| m.keys()).map(String::as_str)
}

/// Where to cast next, and whether that is for a bounty. Otherwise it is the best spot that is open.
pub fn fishing_spot<'a>(game: &Value, spots: &'a Value) -> Option<(&'a str, bool)> {
    let (me, env) = (&game["me"], &game["fish_env"]);
    let open = || list(spots).filter(|s| number(&s["level"]) <= number(&me["level"]));
    let bites = |fish: &Value| {
        let season = fish["season"].is_null() || fish["season"] == me["season"]["id"];
        let when = &fish["when"];
        season && (when.is_null() || *when == env["time"] || when == "rain" && is_true(&env["rain"]))
    };
    let possible = |bounty: &&Value| {
        let spot = open().find(|s| s["id"] == bounty["spot"]);
        let any = text(&bounty["fish"]).is_empty();
        !is_true(&bounty["done"]) && spot.is_some_and(|s| any || list(&s["fish"]).any(|f| f["id"] == bounty["fish"] && bites(f)))
    };
    // Any fish counts for some bounties, so those are certain and come first.
    let sure = |bounty: &Value| bounty["kind"] == "count";
    let bounty = list(&me["fishing"]["bounty"]).filter(possible).max_by_key(|b| (sure(b), number(&b["gold"])));
    if let Some(spot) = bounty.and_then(|b| open().find(|s| s["id"] == b["spot"])) {
        return Some((text(&spot["id"]), true));
    }
    open().max_by_key(|s| number(&s["level"])).map(|s| (text(&s["id"]), false))
}

/// The plots where a bag of fertilizer saves enough time to be worth its price.
pub fn slow_plots(game: &Value, catalog: &Value, config: &Config) -> Vec<usize> {
    let worth = Worth::new(&game["me"], catalog, config);
    let share = catalog["fertilizer_cut"].as_f64().unwrap_or(0.0);
    let most = catalog["fert_save_max"].as_f64().unwrap_or(0.0);
    let saved = |plot: &Value| {
        let minutes = (plot["ready_at"].as_f64()? - time(game)) / 60.0;
        Some((minutes * share).min(plot["fert_left"].as_f64().unwrap_or(most)))
    };
    let useful = |plot: &Value| {
        let open = plot["crop"].is_string() && !is_true(&plot["fertilized"]) && !is_true(&plot["fert_full"]);
        open && saved(plot).is_some_and(|minutes| worth.fertilizer_pays(minutes))
    };
    list(&game["me"]["plots"]).enumerate().filter(|(_, plot)| useful(plot)).map(|(i, _)| i).collect()
}

/// Crops that only grow and are only used at a higher level. They come from stealing.
fn out_of_reach(me: &Value, catalog: &Value, item: &str) -> bool {
    let level = number(&me["level"]);
    let locked = list(&catalog["crops"]).any(|c| c["id"] == item && number(&c["level"]) > level);
    let used = |r: &Value| number(&r["level"]) <= level && number(&r["needs"][item]) > 0;
    locked && !list(&catalog["recipes"]).any(used)
}

fn crafting<'a>(
    game: &'a Value,
    catalog: &'a Value,
    config: &Config,
    outlook: &mut Outlook<'a>,
    todo: &mut Vec<Request>,
) {
    let me = &game["me"];
    // Collecting comes first, so the machines it frees are used again at once.
    let ready = ready_crafts(me, time(game));
    if (config.collect_crafts || config.make_goods) && ready > 0 {
        todo.push(act("收加工品", json!({"action": "collect_craft", "slot": "all"})));
    }
    if !config.make_goods {
        return;
    }
    let mut asked = if config.sell_wanted { market::asked(game, catalog, config, outlook, todo) } else { Vec::new() };
    let mut idle = (list(&me["workshop"]["slots"]).filter(|s| s.is_null()).count() + ready) as i64;
    let mut make = |item: &str, most: i64, why: &str, keep: &HashMap<&str, i64>, stock: &mut HashMap<&'a str, i64>| {
        let Some(recipe) = recipe(me, catalog, item) else { return 0 };
        let left = |part: &String| stock_of(stock, part) - stock_of(keep, part);
        let enough_for = needs(&recipe["needs"]).map(|(part, each)| left(part) / each.max(1)).min().unwrap_or(0);
        let count = enough_for.min(most).min(idle);
        if count <= 0 {
            return 0;
        }
        idle -= count;
        for (part, each) in needs(&recipe["needs"]) {
            *stock.entry(part).or_default() -= each * count;
        }
        // The game's own page leaves the count out for a single machine.
        let mut body = json!({"action": "craft", "recipe": item});
        if count > 1 {
            body["count"] = json!(count);
        }
        todo.push(act(format!("做{}{why}", text(&recipe["name"])), body));
        count
    };
    let unready = |s: &&Value| s["recipe"] == BREAD && s["ready_at"].as_f64().is_none_or(|at| at > time(game));
    let mut baking = list(&me["workshop"]["slots"]).filter(unready).count();
    let energy = number(&catalog["mine_food"][BREAD]);
    // A loaf brings about 80 gold from the mine with a good pickaxe, more per minute than most orders pay. So one machine always
    // bakes for the mine.
    if config.mine && config.mine_food && energy > 0 && baking == 0 {
        let (eaten, most) = meals_today(&me["mine"], energy);
        if stock_of(&outlook.stock, BREAD) < most - eaten {
            baking += make(BREAD, 1, "", &HashMap::new(), &mut outlook.stock) as usize;
        }
    }
    // What the better orders still need is not used up for the others.
    let mut keep: HashMap<&str, i64> = HashMap::new();
    for (want, count) in missing(me, outlook) {
        let made = make(want.item, count, "", &keep, &mut outlook.stock);
        for (part, count) in parts(me, catalog, want.item, count - made).chain([(want.item, want.count)]) {
            *keep.entry(part).or_default() += count;
        }
    }
    let mut keep = reserved(me, catalog, outlook);
    for item in outlook.stock.keys() {
        *keep.entry(item).or_default() += for_stars(me, catalog, config, item);
    }
    for (item, count) in to_fill(&outlook.ships) {
        *keep.entry(item).or_default() += count;
    }
    // A better pick pays off within a day, so its bars come before everything that is only sold, and nothing else gets them.
    if config.mine {
        for (bar, count) in pick_parts(me) {
            let missing = count - stock_of(&outlook.stock, bar) - making(me, bar);
            make(bar, missing, "", &keep, &mut outlook.stock);
        }
        for (bar, count) in needs(&me["mine"]["next_pick"]["needs"]) {
            *keep.entry(bar).or_default() += count;
        }
    }
    // A ship pays more for these goods than the shop does for anything.
    let worth = Worth::new(me, catalog, config);
    for recipe in list(&catalog["recipes"]).filter(|recipe| outlook.for_ship(text(&recipe["id"])) > 0) {
        let item = text(&recipe["id"]);
        let count = stock_of(&keep, item) - stock_of(&outlook.stock, item) - making(me, item);
        asked.push(Chance { item, rate: worth.recipe_for(recipe, eta::SHIP_PAYS * worth.usual(item)), count, asked: false });
    }
    let ranked = ranked_recipes(&worth, me, catalog, asked, |item| stock_of(&outlook.stock, item) - stock_of(&keep, item));
    let bread = ranked.iter().rfind(|chance| chance.item == BREAD).map(|chance| chance.rate); // Behind what it could become
    let owed = |part: &str| stock_of(&outlook.stock, part) < stock_of(&keep, part);
    let bread_waits = recipe(me, catalog, BREAD).is_some_and(|r| needs(&r["needs"]).any(|(part, _)| owed(part)));
    for Chance { item, rate, count, asked } in ranked {
        // The plots kept for wheat feed about as many ovens. Until those are busy, a machine rather waits for bread.
        if bread.is_some_and(|bread| rate < bread) && baking < OWN_CROP_PLOTS && !bread_waits {
            break;
        }
        let made = make(item, count, if asked { "（有人求购）" } else { "" }, &keep, &mut outlook.stock);
        if item == BREAD {
            baking += made as usize;
        }
    }
}

/// How many machines make this item now.
pub fn making(me: &Value, item: &str) -> i64 {
    list(&me["workshop"]["slots"]).filter(|s| s["recipe"] == item).count() as i64
}

/// What the next pick is made of, if the player's level allows it.
pub fn pick_parts(me: &Value) -> impl Iterator<Item = (&String, i64)> {
    let pick = &me["mine"]["next_pick"];
    let allowed = pick.is_object() && number(&pick["level"]) <= number(&me["level"]) && number(&pick["price"]) <= MAX_PICK_COST;
    needs(if allowed { &pick["needs"] } else { &Value::Null })
}

/// Something that a machine can make at a profit.
pub struct Chance<'a> {
    pub item: &'a str,
    /// Gold that it adds per minute.
    pub rate: f64,
    /// How many are wanted at that rate.
    pub count: i64,
    /// Whether they are for other players who ask for them.
    pub asked: bool,
}

/// Everything a machine can make at a profit, together with what other players ask for. The best comes first. A part of
/// something better counts together with that, as long as the other parts are there.
fn ranked_recipes<'a>(worth: &Worth, me: &Value, catalog: &'a Value, asked: Vec<Chance<'a>>, spare: impl Fn(&str) -> i64) -> Vec<Chance<'a>> {
    let mut ranked = asked;
    for recipe in list(&catalog["recipes"]).filter(|r| number(&r["level"]) <= number(&me["level"])) {
        let item = text(&recipe["id"]);
        let (rate, there) = (worth.recipe(recipe), spare(item) + making(me, item));
        let steps = worth.steps(item, &spare).into_iter().filter(|step| step.rate > rate);
        ranked.extend(steps.map(|step| Chance { item, rate: step.rate, count: step.count - there, asked: false }));
        ranked.push(Chance { item, rate, count: i64::MAX, asked: false });
    }
    ranked.retain(|chance| chance.rate > 0.0 && chance.count > 0);
    let place = |chance: &Chance| if chance.asked { chance.rate * CANNOT_WAIT } else { chance.rate };
    ranked.sort_by(|a, b| place(b).total_cmp(&place(a)));
    ranked
}

/// What a day of the animals' products, and those in the barn, need to become something better.
fn parts_for_products<'a>(me: &'a Value, catalog: &'a Value, config: &'a Config) -> Vec<(&'a str, i64)> {
    let (worth, mut parts) = (Worth::new(me, catalog, config), Vec::new());
    for info in list(&catalog["animals"]) {
        let harvest: f64 = list(&me["pens"]).filter(|p| p["animal"] == info["id"]).map(|p| worth.harvest_of(p)).sum();
        let product = text(&info["product"]);
        let Some(recipe) = worth.product(product).1.filter(|_| harvest > 0.0) else { continue };
        let daily = (harvest * 24.0 / info["hours"].as_f64().unwrap_or(24.0).max(1.0)) as i64;
        let batches = (number(&me["barn"][product]) + daily) / number(&recipe["needs"][product]).max(1);
        parts.extend(needs(&recipe["needs"]).filter(|(part, _)| *part != product).map(|(part, each)| (part.as_str(), each * batches)));
    }
    parts
}

/// What the next loaves of bread and a day of better goods are made of, and then the crates for the next ship with the parts
/// of their goods. The app grows these crops ahead, so it must not sell them: it would sow them again at once, and what earns
/// more would never get a plot.
fn grown_ahead<'a>(me: &'a Value, catalog: &'a Value, config: &'a Config, outlook: &'a Outlook) -> Vec<(&'a str, i64)> {
    let mut ahead = if config.plant_for_orders { parts_for_products(me, catalog, config) } else { Vec::new() };
    if config.make_goods && config.crop == AUTO_CROP {
        // Bread is worth more than its wheat, even while something else earns more on the plots.
        let loaves = list(&me["workshop"]["slots"]).count() as i64 * OVEN_ROUNDS;
        let bread = recipe(me, catalog, BREAD).into_iter().flat_map(|b| needs(&b["needs"]));
        ahead.extend(bread.map(|(part, each)| (part.as_str(), each * loaves)));
    }
    for (item, count) in to_fill(&outlook.ships).filter(|_| config.plant_for_orders) {
        let missing = (count - stock_of(&outlook.stock, item) - making(me, item)).max(0);
        ahead.push((item, count));
        ahead.extend(parts(me, catalog, item, missing));
    }
    ahead
}

/// The most gold for the seeds of one planting. The best crops of the higher levels have dear seeds.
pub fn seed_money(me: &Value) -> i64 {
    SEED_MONEY.max(SEED_MONEY_GROWTH * number(&me["level"]).pow(2))
}

/// An animal that could move into a pen.
struct Newcomer {
    kind: String,
    sex: String,
    /// Gold that it brings in a day.
    daily: f64,
    price: i64,
    /// Gold that the pen does not earn until it is grown up.
    growing: f64,
    /// Its place in the nursery, unless it is bought.
    young: Option<usize>,
}

impl Newcomer {
    fn lifetime(&self) -> f64 {
        self.daily * ANIMAL_DAYS - self.price as f64 - self.growing
    }

    fn request(&self) -> Request {
        match self.young {
            Some(i) => act("幼崽进牧场", json!({"action": "nursery_move", "i": i})),
            None => act("买动物", json!({"action": "buy_animal", "animal": self.kind, "sex": self.sex})),
        }
    }
}

/// An animal in the place of the one that a pen has now.
struct Swap {
    /// Gold that this brings in the life of the new one.
    score: f64,
    gold: i64,
    pen: usize,
    new: Newcomer,
    /// Whether the pen can be cleared at once.
    now: bool,
}

fn is_grown(animal: &Value) -> bool {
    animal.is_object() && !is_true(&animal["baby"]) && !is_true(&animal["old"])
}

fn are_mates(a: &Value, b: &Value) -> bool {
    is_grown(a) && is_grown(b) && a["animal"] == b["animal"] && a["sex"] != b["sex"]
}

fn stars(animal: &Value) -> i64 {
    animal["star"].as_i64().unwrap_or(1)
}

fn is_born(young: &Value, now: f64) -> bool {
    young["hatch_at"].as_f64().is_none_or(|t| t <= now)
}

/// Everything that can be bought or was born here, for an empty pen or for the one of an animal that leaves.
fn newcomers(game: &Value, catalog: &Value, config: &Config, leaving: Option<usize>) -> Vec<Newcomer> {
    let (me, now) = (&game["me"], time(game));
    let worth = Worth::new(me, catalog, config);
    let of_kind = |kind: &Value| list(&me["pens"]).enumerate().filter(|(i, p)| Some(*i) != leaving && p["animal"] == *kind).map(|(_, p)| p).collect();
    let bought = list(&catalog["animals"]).filter(|a| number(&a["level"]) <= number(&me["level"])).filter_map(|a| {
        let others: Vec<&Value> = of_kind(&a["id"]);
        // One of each sex can have young.
        let sex = if others.iter().any(|p| p["sex"] == "f") { "m" } else { "f" };
        let daily = worth.animal_for_life(&json!({"kind": a["id"]})) * DAY;
        let new = Newcomer { kind: text(&a["id"]).into(), sex: sex.into(), daily, price: number(&a["price"]), growing: 0.0, young: None };
        (others.len() < SAME_KIND).then_some(new)
    });
    let born = list(&me["nursery"]).enumerate().filter(|(_, b)| is_born(b, now)).filter_map(|(i, b)| {
        let others: Vec<&Value> = of_kind(&b["kind"]);
        let (kind, sex, daily) = (text(&b["kind"]).into(), text(&b["sex"]).into(), worth.animal_for_life(b) * DAY);
        // In an empty pen, a third one of a kind is better than nothing.
        (leaving.is_none() || others.len() < SAME_KIND).then(|| Newcomer { kind, sex, daily, price: 0, growing: worth.growing_up(b), young: Some(i) })
    });
    bought.chain(born).collect()
}

/// All swaps of an animal for a much better one that soon pay for themselves.
fn swaps(game: &Value, catalog: &Value, config: &Config) -> Vec<Swap> {
    let me = &game["me"];
    let pens: Vec<&Value> = list(&me["pens"]).collect();
    let worth = Worth::new(me, catalog, config);
    let orders = || list(&me["orders"]).filter(|o| is_true(&o["ready"])).chain(list(&me["daily"]));
    let needed = |product: &str| {
        orders().flat_map(|o| needs(&o["items"])).filter(|(item, n)| number(&me["barn"][*item]) < *n).any(|(item, _)| {
            item == product || list(&catalog["recipes"]).any(|r| r["id"] == *item && number(&r["needs"][product]) > 0)
        })
    };
    let mut found = Vec::new();
    for (i, pen) in pens.iter().enumerate().filter(|(_, p)| p.is_object() && !is_true(&p["baby"])) {
        let Some(old) = list(&catalog["animals"]).find(|a| a["id"] == pen["animal"]) else { continue };
        let aged = is_true(&pen["old"]);
        // Right after the harvest and before the next meal, so nothing is lost.
        let idle = pen["fed_at"].is_null() && !is_true(&pen["ready"]);
        let now = idle && (aged || !needed(text(&old["product"])));
        let mate = pens.iter().find(|p| config.breed && are_mates(pen, p));
        // Nobody sells animals with stars. They go on only in their young, so such a pair stays together.
        let line = mate.is_some_and(|m| stars(m).max(stars(pen)) > 1);
        let share = if is_true(&pen["bred"]) { catalog["ranch"]["baby_refund"].as_f64().unwrap_or(0.2) } else { 0.5 };
        let back = (number(&old["price"]) as f64 * share) as i64;
        // An old one soon leaves its place anyway, so everything counts that takes it.
        let now_daily = if aged { 0.0 } else { worth.animal_for_life(pen) * DAY };
        for new in newcomers(game, catalog, config, Some(i)) {
            let parts_pair = if pen["animal"] == new.kind { mate.is_some() && pen["sex"] != new.sex } else { line };
            let (gain, cost) = (new.daily - now_daily, new.price as f64 + new.growing - back as f64);
            if !parts_pair && gain >= SWAP_GAIN && cost <= gain * SWAP_DAYS {
                found.push(Swap { score: gain * ANIMAL_DAYS - cost, gold: new.price - back, pen: i, new, now });
            }
        }
    }
    found
}

/// Two animals that can have young together.
pub struct Pair<'a> {
    pub a: usize,
    pub b: usize,
    pub kind: &'a str,
    pub price: i64,
    pub rested: bool,
    /// What makes sure that the young one has a star more, and the gold that this brings after all it costs.
    pub rare: &'a str,
    sure: f64,
    /// How good it is to let them try without that.
    luck: f64,
}

/// One pair of each kind.
pub fn pairs<'a>(me: &'a Value, catalog: &'a Value, config: &Config, now: f64) -> Vec<Pair<'a>> {
    let (worth, rules) = (Worth::new(me, catalog, config), &catalog["ranch"]);
    let pens: Vec<&Value> = list(&me["pens"]).collect();
    let is_rested = |p: &Value| p["rest_until"].as_f64().is_none_or(|t| t <= now);
    let mut found: Vec<Pair> = Vec::new();
    for animal in list(&catalog["animals"]) {
        let kind = text(&animal["id"]);
        let best = |sex: &str| {
            let of_sex = pens.iter().enumerate().filter(|(_, p)| is_grown(p) && p["animal"] == kind && p["sex"] == sex);
            of_sex.max_by_key(|(_, p)| (is_rested(p), stars(p)))
        };
        let (Some((a, mother)), Some((b, father))) = (best("f"), best("m")) else { continue };
        let star = stars(mother).min(stars(father));
        let with = |star: i64| json!({"kind": kind, "star": star});
        let daily = |star: i64| worth.animal_for_life(&with(star)) * DAY;
        let more = (daily(star + 1) - daily(star)).max(0.0);
        let price = (number(&animal["price"]) as f64 * rules["breed_cost"].as_f64().unwrap_or(0.2)).round().max(1.0) as i64;
        let rare = text(&rules["rare_of"][kind]);
        // They rest afterwards. Those that do so for days would miss a rare product.
        let quick = [mother, father].iter().all(|p| p["trait"] == "prolific");
        let days = if quick { 1.0 } else { rules["breed_rest_days"].as_f64().unwrap_or(3.0) };
        found.push(Pair {
            a,
            b,
            kind,
            price,
            rested: is_rested(mother) && is_rested(father),
            rare,
            sure: more * ANIMAL_DAYS - worth.growing_up(&with(star + 1)) - price as f64 - worth.price(rare),
            // The young of a pair with stars take over from it. Those cannot be bought.
            luck: (daily(star) - daily(1) + LUCK * more) / days,
        });
    }
    found
}

/// Whether an animal brings this product only now and then.
pub fn is_rare(catalog: &Value, item: &str) -> bool {
    catalog["ranch"]["rare_of"].as_object().is_some_and(|all| all.values().any(|r| r == item))
}

/// Whether an item only turns up while mining, diving, searching or fishing.
pub fn is_find(catalog: &Value, item: &str) -> bool {
    !matches!(text(&item_info(catalog, item)["kind"]), "crop" | "product" | "goods")
}

/// How many of a rare product wait for the next young ones.
fn for_stars(me: &Value, catalog: &Value, config: &Config, item: &str) -> i64 {
    if !config.breed || !is_rare(catalog, item) {
        return 0;
    }
    pairs(me, catalog, config, 0.0).iter().filter(|p| p.rare == item && p.sure > 0.0).count() as i64
}

/// How many of an item the farm uses up itself: bread for the mine, parts of the next pick and of better goods, and finds
/// that tools, goods or the museum need. A rare product gives a young animal a star. The bread is for a whole day, or for
/// what is left of `today`.
pub fn needed(me: &Value, catalog: &Value, config: &Config, item: &str, today: bool) -> i64 {
    let eats = item == BREAD && config.mine && config.mine_food;
    let (eaten, most) = if eats { meals_today(&me["mine"], number(&catalog["mine_food"][BREAD])) } else { (0, 0) };
    let bread = if today { most - eaten } else { most };
    let pick = if config.mine { number(&me["mine"]["next_pick"]["needs"][item]) } else { 0 };
    let finds = if is_find(catalog, item) && market::is_useful(me, catalog, item) { KEEP_FINDS } else { 0 };
    let parts = if config.make_goods && recipe(me, catalog, item).is_some() { parts_kept(me, catalog, config, item) } else { 0 };
    bread.max(pick + parts).max(finds).max(for_stars(me, catalog, config, item))
}

/// How many pieces from the machines wait to become something better, if that is as good as anything else a machine can do.
fn parts_kept(me: &Value, catalog: &Value, config: &Config, item: &str) -> i64 {
    let worth = Worth::new(me, catalog, config);
    let spare = |other: &str| number(&me["barn"][other]) - for_stars(me, catalog, config, other);
    worth.steps(item, spare).iter().filter(|step| step.last >= worth.machine).map(|step| step.count).sum()
}

/// What the shop usually pays for an item.
fn usual_price(catalog: &Value, item: &str) -> i64 {
    let info = item_info(catalog, item);
    [&info["base"], &info["today"]].map(number).into_iter().find(|p| *p > 0).unwrap_or(1)
}

/// How many of an item an order takes: about the square of the level in gold, going by those seen so far. None of them
/// has asked for finds, for rare products, for goods made of these, or for anything of a higher level.
fn order_size(me: &Value, catalog: &Value, item: &str) -> i64 {
    let (level, price) = (number(&me["level"]), usual_price(catalog, item));
    let size = (level * level + price - 1) / price;
    let gives = |a: &Value| a["product"] == item && number(&a["level"]) <= level;
    let made_of_ordered = |r: &Value| needs(&r["needs"]).all(|(part, _)| order_size(me, catalog, part) > 0);
    match text(&item_info(catalog, item)["kind"]) {
        "crop" => size.min(ORDER_CROPS),
        "product" if list(&catalog["animals"]).any(gives) => size,
        "goods" if recipe(me, catalog, item).is_some_and(made_of_ordered) => size.min(ORDER_GOODS),
        _ => 0,
    }
}

/// How many of the dear goods wait for orders, enough for two of them. A machine needs hours for each piece, and no
/// player or shop pays as much for it as an order.
pub fn hoarded(me: &Value, catalog: &Value, item: &str) -> i64 {
    let dear = 2 * usual_price(catalog, item) >= number(&me["level"]).pow(2);
    let made = item_info(catalog, item)["kind"] == "goods";
    if dear && made { 2 * order_size(me, catalog, item) } else { 0 }
}

/// How many of an item stay in the barn. An order pays more than twice the shop's price, so there should be enough for
/// one. Some ask for more products than usual, and those take the animals hours. Of rare products and of what the museum
/// lacks, one stays.
fn kept(me: &Value, catalog: &Value, config: &Config, item: &str) -> i64 {
    let size = order_size(me, catalog, item);
    let product = item_info(catalog, item)["kind"] == "product";
    let stock = if product { size * 3 / 2 } else { size.max(hoarded(me, catalog, item)) };
    let one = is_rare(catalog, item) || market::is_missing_in_museum(me, item);
    stock.max(one.into()).max(needed(me, catalog, config, item, false))
}

/// The shop's prices change every day. Selling below the usual price, or goods for less than what is in them, loses gold.
fn at_a_loss(catalog: &Value, item: &str) -> bool {
    let info = item_info(catalog, item);
    let made = list(&catalog["recipes"]).find(|r| r["id"] == item);
    let parts = made.and_then(|r| r["needs"].as_object()).into_iter().flatten();
    let worth: i64 = parts.map(|(part, count)| number(&item_info(catalog, part)["today"]) * number(count)).sum();
    number(&info["today"]) < number(&info["base"]).max(worth)
}

/// Goods that the player collects without the app are left alone.
pub fn may_sell(catalog: &Value, config: &Config, item: &str) -> bool {
    let info = item_info(catalog, item);
    let sold = match text(&info["kind"]) {
        "crop" | "product" | "goods" => true,
        "ore" => config.mine,
        "sea" => config.dive,
        "bug" => config.bugs,
        "forage" => config.gather,
        _ => false,
    };
    sold && number(&info["today"]) > 0
}

fn selling(me: &Value, catalog: &Value, config: &Config, outlook: &Outlook, todo: &mut Vec<Request>) {
    let keep = reserved(me, catalog, outlook);
    let mut ahead: HashMap<&str, i64> = HashMap::new();
    for (part, count) in grown_ahead(me, catalog, config, outlook) {
        *ahead.entry(part).or_default() += count;
    }
    let mut spare: Vec<(&str, i64)> = outlook
        .stock
        .iter()
        .map(|(item, count)| {
            // What the farm cannot use goes at any price, all the rest waits for a good day.
            let useless = out_of_reach(me, catalog, item);
            if !useless && at_a_loss(catalog, item) {
                return (*item, 0, 0);
            }
            let load = outlook.ships.get(*item).map_or(0, |load| load.count);
            let own = || kept(me, catalog, config, item).max(stock_of(&ahead, item)).max(load);
            let (stock, least) = if useless { (0, 1) } else { (own(), SELL_VALUE) };
            (*item, count - stock_of(&keep, item) - stock, least)
        })
        .filter(|(item, count, least)| {
            let price = number(&item_info(catalog, item)["today"]);
            *count > 0 && count * price >= *least && may_sell(catalog, config, item)
        })
        .map(|(item, count, _)| (item, count))
        .collect();
    spare.sort();
    for (item, count) in spare {
        todo.push(market::to_shop(catalog, item, json!(count)));
    }
}

fn animals(game: &Value, catalog: &Value, config: &Config, todo: &mut Vec<Request>) {
    let (me, now) = (&game["me"], time(game));
    let all = |name: &str, action: &str| act(name, json!({"action": action, "pen": "all"}));
    let info = |id: &Value| list(&catalog["animals"]).find(|a| a["id"] == *id);
    // The same measure as for a swap. Otherwise it would sell what it has just bought.
    let worth = Worth::new(me, catalog, config);
    let income = |a: &Value| worth.animal_for_life(&json!({"kind": a["id"]})) * DAY;
    let mut gold = number(&game["gold"]);
    let mut pay = |price: i64| {
        let fine = (1..=MAX_ANIMAL_COST).contains(&price) && gold - price >= UPGRADE_RESERVE;
        if fine {
            gold -= price;
        }
        fine
    };
    let swap = |pay: &mut dyn FnMut(i64) -> bool, todo: &mut Vec<Request>| {
        let all = if config.swap_animals { swaps(game, catalog, config) } else { vec![] };
        let best = all.into_iter().filter(|s| s.now).min_by(|a, b| b.score.total_cmp(&a.score));
        let best = best.filter(|s| s.gold < 1 || pay(s.gold));
        todo.extend(best.iter().flat_map(|s| [act("卖动物", json!({"action": "sell_animal", "pen": s.pen})), s.new.request()]));
        best.is_some()
    };
    let mut swapped = !config.tend_animals && swap(&mut pay, todo);
    if config.tend_animals {
        if ready_animals(me, now) > 0 {
            todo.push(all("收牧场", "collect"));
        }
        swapped = swap(&mut pay, todo);
        let hungry = waiting_animals(me, now, "fed_at") as i64;
        if hungry > 0 {
            let meal = list(&me["pens"]).filter_map(|p| info(&p["animal"])).map(|a| number(&a["feed"])).max().unwrap_or(1);
            // One more each, because some animals eat more than usual.
            let missing = hungry * (meal + 1) - number(&me["barn"]["feed"]);
            let packs = (missing + 9) / 10;
            if missing <= 0 || pay(packs * 10 * number(&catalog["feed_price"])) {
                if missing > 0 {
                    todo.push(act("买饲料", json!({"action": "buy_feed", "count": packs * 10})));
                }
                todo.push(all("喂动物", "feed"));
            }
        }
        if waiting_animals(me, now, "patted") > 0 {
            todo.push(all("摸动物", "pat"));
        }
    }
    if config.treats {
        let love = |key: &str| number(&catalog["love"][key]);
        let fond = |p: &Value| number(&p["love"]) + if is_true(&p["patted"]) { 0 } else { love("pat") };
        let wants = |p: &Value| p.is_object() && !is_true(&p["treated"]) && !is_true(&p["old"]) && fond(p) + love("treat") <= love("max");
        let pens: Vec<usize> = list(&me["pens"]).enumerate().filter(|(_, p)| wants(p)).map(|(i, _)| i).collect();
        let mut treats = number(&me["items"]["treat"]);
        let missing = pens.len() as i64 - treats;
        let sold = list(&catalog["supplies"]).find(|s| s["id"] == "treat" && number(&s["level"]) <= number(&me["level"]));
        if let Some(sold) = sold.filter(|_| missing > 0) {
            let pack = number(&sold["pack"]).max(1);
            let count = (missing + pack - 1) / pack * pack;
            if pay(count * number(&sold["price"])) {
                todo.push(act("买零食", json!({"action": "buy_supply", "item": "treat", "count": count})));
                treats += count;
            }
        }
        for pen in pens.into_iter().take(treats.max(0) as usize) {
            todo.push(act("喂零食", json!({"action": "treat", "pen": pen})));
        }
    }
    if swapped {
        return; // The pens and the nursery are different now. The next look at the farm goes on with them.
    }
    let free = list(&me["pens"]).filter(|p| p.is_null()).count();
    if free > 0 {
        let rich = |price: i64| price <= MAX_ANIMAL_COST && number(&game["gold"]) - price >= UPGRADE_RESERVE;
        let possible = |n: &Newcomer| if n.young.is_some() { config.breed } else { config.buy_animals && rich(n.price) };
        let best = newcomers(game, catalog, config, None).into_iter().filter(|n| possible(n) && n.lifetime() > 0.0);
        let pens: Vec<&Value> = list(&me["pens"]).filter(|p| is_grown(p)).collect();
        if let Some(best) = best.min_by(|a, b| b.lifetime().total_cmp(&a.lifetime())) {
            if best.young.is_some() || pay(best.price) {
                todo.push(best.request());
            }
        } else if config.breed && !config.buy_animals && !pens.iter().any(|p| pens.iter().any(|q| are_mates(p, q))) {
            // The best one gets a mate.
            let single = pens.iter().filter_map(|p| Some((p, info(&p["animal"])?)));
            let best = single.max_by(|(_, a), (_, b)| income(a).total_cmp(&income(b)));
            if let Some((pen, animal)) = best.filter(|(_, a)| pay(number(&a["price"]))) {
                let sex = if pen["sex"] == "f" { "m" } else { "f" };
                todo.push(act("买动物", json!({"action": "buy_animal", "animal": animal["id"], "sex": sex})));
            }
        }
    } else if config.buy_animals
        && me["next_pen"].is_object()
        && number(&me["next_pen"]["level"]) <= number(&me["level"])
        && pay(number(&me["next_pen"]["price"]))
    {
        todo.push(act("扩栏位", json!({"action": "buy_pen"})));
    }
    if config.breed {
        breeding(game, catalog, config, free, &mut pay, todo);
    }
}

/// Lets pairs have young, and gives away those that help nowhere.
fn breeding(game: &Value, catalog: &Value, config: &Config, free: usize, pay: &mut dyn FnMut(i64) -> bool, todo: &mut Vec<Request>) {
    let (me, now) = (&game["me"], time(game));
    let nursery = || list(&me["nursery"]);
    if config.swap_animals && free == 0 {
        // That brings back what the pairing cost. One with stars follows an old animal later.
        let swaps = swaps(game, catalog, config);
        let useless = |i: usize, b: &Value| is_born(b, now) && stars(b) < 2 && !swaps.iter().any(|s| s.new.young == Some(i));
        if let Some((i, _)) = nursery().enumerate().find(|(i, b)| useless(*i, b)) {
            todo.push(act("送走幼崽", json!({"action": "nursery_sell", "i": i})));
        }
    }
    let mut pairs = pairs(me, catalog, config, now);
    pairs.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    let mut used: HashMap<&str, i64> = HashMap::new();
    let waiting = |kind: &str| nursery().filter(|b| b["kind"] == kind).count();
    for pair in pairs.iter().filter(|p| p.rested && p.sure > 0.0 && waiting(p.kind) < SAME_KIND) {
        let used = used.entry(pair.rare).or_default();
        if number(&me["barn"][pair.rare]) > *used && pay(pair.price) {
            *used += 1;
            let name = format!("配种（放{}，幼崽多一星）", text(&item_info(catalog, pair.rare)["name"]));
            todo.push(act(name, json!({"action": "breed", "a": pair.a, "b": pair.b, "boost": true})));
        }
    }
    // Without a rare product it takes luck, one at a time. The best pair for that may have to rest first.
    let luckiest = pairs.iter().filter(|p| waiting(p.kind) == 0).min_by(|a, b| b.luck.total_cmp(&a.luck));
    let waits = used.values().any(|n| *n > 0) || nursery().any(|b| !is_born(b, now) || !config.swap_animals);
    if let Some(pair) = luckiest.filter(|p| p.rested && !waits) {
        if pay(pair.price) {
            todo.push(act("配种", json!({"action": "breed", "a": pair.a, "b": pair.b, "boost": false})));
        }
    }
}

/// The planting requests for all empty plots.
pub fn planting(game: &Value, catalog: &Value, config: &Config) -> Result<Vec<Value>, String> {
    let me = &game["me"];
    let worth = Worth::new(me, catalog, config);
    let mut own = worth.filler().ok_or("选的作物还没解锁")?;
    let bread = recipe(me, catalog, BREAD);
    let baked = |crop: &Value| bread.is_some_and(|b| number(&b["needs"][text(crop)]) > 0);
    let plots: Vec<&Value> = list(&me["plots"]).collect();
    let mut empty = plots.iter().enumerate().filter(|(_, p)| !p["crop"].is_string()).map(|(i, _)| i).peekable();
    let (mut bodies, mut cost) = (Vec::new(), 0);
    let paid = |crop: &Value| number(&crop["seed"]) * plots.len() as i64 <= number(&game["gold"]);
    if config.crop == AUTO_CROP && !paid(own) {
        own = worth.crops().into_iter().map(|(crop, _)| crop).find(|crop| paid(crop)).unwrap_or(own);
    }

    let outlook = outlook(game, catalog, config);
    let mut supply = outlook.stock.clone();
    let mut growing: HashMap<&str, f64> = HashMap::new();
    for plot in plots.iter().filter(|p| p["crop"].is_string()) {
        *growing.entry(text(&plot["crop"])).or_default() += number(&plot["left"]) as f64 * worth.harvest();
    }
    for (crop, count) in growing {
        *supply.entry(crop).or_default() += (count + 1e-6) as i64;
    }
    let mut wants: Vec<(&str, i64, Option<f64>)> = Vec::new();
    if config.plant_for_orders {
        for (want, count) in missing(me, &outlook) {
            wants.push((want.item, want.count, want.deadline));
            wants.extend(parts(me, catalog, want.item, count).map(|(part, count)| (part, count, None)));
        }
    }
    wants.extend(grown_ahead(me, catalog, config, &outlook).into_iter().map(|(item, count)| (item, count, None)));
    let others = plots.iter().filter(|p| p["crop"].is_string() && p["crop"] != own["id"] && !baked(&p["crop"])).count();
    let shared = plots.len().saturating_sub(OWN_CROP_PLOTS);
    let (mut room, crops) = (shared.saturating_sub(others), worth.crops());
    for (item, count, deadline) in wants {
        let Some((crop, _)) = crops.iter().find(|(c, _)| c["id"] == item && c["id"] != own["id"]) else { continue };
        let supply = supply.entry(item).or_default();
        let used = count.min(*supply);
        *supply -= used;
        let (mut missing, round) = ((count - used) as f64, worth.round(crop));
        if let Some(deadline) = deadline {
            let rounds = (missing / round.goods / shared.max(1) as f64).ceil();
            if time(game) + rounds * round.minutes * 60.0 > deadline {
                continue; // It would not be ready before the ship leaves
            }
        }
        while missing > 1e-6 && (room > 0 || baked(&crop["id"])) {
            let Some(plot) = empty.next() else { break };
            bodies.push(json!({"action": "plant", "plot": plot, "crop": crop["id"]}));
            cost += number(&crop["seed"]);
            missing -= round.goods;
            room = room.saturating_sub(usize::from(!baked(&crop["id"])));
        }
    }
    if empty.peek().is_some() {
        cost += empty.count() as i64 * number(&own["seed"]);
        bodies.push(json!({"action": "plant", "plot": "all", "crop": own["id"]}));
    }
    if cost > seed_money(me) {
        return Err("这次播种超出花费上限".into());
    }
    Ok(bodies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::AUTO_CROP;

    fn catalog() -> Value {
        json!({"feed_price": 1,
            "items": [{"id": "wheat", "today": 1, "kind": "crop"}, {"id": "carrot", "today": 1, "kind": "crop"},
                      {"id": "tomato", "today": 1, "kind": "crop"}, {"id": "bread", "today": 10, "kind": "goods"},
                      {"id": "egg", "today": 10, "kind": "product"}, {"id": "soil", "today": 14, "kind": "product"},
                      {"id": "melon", "today": 16, "kind": "crop"}, {"id": "stone", "today": 2, "kind": "ore"}],
            "crops": [{"id": "wheat", "seed": 1, "minutes": 10, "yield": 2, "level": 1},
                      {"id": "carrot", "seed": 2, "minutes": 30, "yield": 3, "level": 1},
                      {"id": "tomato", "seed": 2, "minutes": 60, "yield": 3, "level": 2},
                      {"id": "melon", "seed": 2, "minutes": 60, "yield": 3, "level": 9}],
            "ranch": {"breed_cost": 0.2},
            "recipes": [{"id": "bread", "name": "面包", "level": 3, "needs": {"wheat": 6}},
                        {"id": "copper_bar", "name": "铜锭", "level": 5, "needs": {"copper_ore": 5, "coal": 1}},
                        {"id": "iron_bar", "name": "铁锭", "level": 9, "needs": {"iron_ore": 5, "coal": 2}},
                        {"id": "ketchup", "name": "番茄酱", "level": 3, "needs": {"tomato": 5}}],
            "animals": [{"id": "hen", "price": 17, "hours": 2, "product": "egg", "count": 1, "feed": 1, "level": 1},
                        {"id": "worm", "price": 27, "hours": 2, "product": "soil", "count": 1, "feed": 1, "level": 2},
                        {"id": "dragon", "price": 27, "hours": 1, "product": "soil", "count": 9, "feed": 1, "level": 9}]})
    }

    fn game(gold: i64, me: Value) -> Value {
        let mut me = me;
        me["level"] = json!(5);
        json!({"now": 1000, "gold": gold, "me": me})
    }

    fn config(change: impl Fn(&mut Config)) -> Config {
        let mut config = Config { crop: "wheat".into(), ..Default::default() };
        change(&mut config);
        config
    }

    fn sent(game: &Value, config: &Config) -> Vec<String> {
        let part = |body: &Value| {
            let detail = ["recipe", "item", "animal", "pet", "gear", "id", "crate"].iter().map(|k| &body[*k]).find(|v| !v.is_null());
            let count = body["count"].as_i64().map(|n| format!(" x{n}")).unwrap_or_default();
            let detail = detail.map(|d| format!(" {}", d.to_string().replace('"', ""))).unwrap_or_default();
            format!("{}{detail}{count}", text(&body["action"]))
        };
        automatic(game, &catalog(), config).iter().map(|r| part(&r.body)).collect()
    }

    fn planted(game: &Value, config: &Config) -> Vec<String> {
        let bodies = planting(game, &catalog(), config).unwrap();
        bodies.iter().map(|b| format!("{} {}", b["plot"], text(&b["crop"])).replace('"', "")).collect()
    }

    #[test]
    fn does_nothing_until_switched_on() {
        let me = json!({"barn": {"wheat": 99}, "pens": [null], "workshop": {"slots": [null]}, "poops": [{}],
                        "orders": [{"slot": 0, "id": "a", "ready": true, "items": {"wheat": 5}}]});
        assert!(sent(&game(90_000, me), &config(|_| ())).is_empty());
    }

    #[test]
    fn delivers_what_fits_and_sells_only_what_nobody_needs() {
        let orders = json!([{"slot": 0, "id": "a", "ready": true, "value": 25, "items": {"carrot": 25}},
                            {"slot": 1, "id": "b", "ready": true, "value": 40, "items": {"carrot": 40}},
                            {"slot": 2, "id": "c", "ready": false}]);
        let me = |carrots: i64, left: i64| {
            json!({"barn": {"carrot": carrots, "stone": 90}, "day_value_left": left, "orders": orders})
        };
        let both = config(|c| (c.deliver_orders, c.sell_spare) = (true, true));
        assert_eq!(sent(&game(0, me(60, 300)), &both), ["deliver a"]);
        assert_eq!(sent(&game(0, me(64, 300)), &both), ["deliver a"]);
        // Both orders take 65, and 25 are kept for the next one.
        assert_eq!(sent(&game(0, me(100, 300)), &both), ["deliver a", "deliver b", "sell carrot x10"]);
        let only_sell = config(|c| c.sell_spare = true);
        assert_eq!(sent(&game(0, me(100, 300)), &only_sell), ["sell carrot x10"]);
        assert_eq!(automatic(&game(0, me(100, 300)), &catalog(), &only_sell)[0].name, "卖出（carrot）");
        assert_eq!(sent(&game(0, me(100, 0)), &both), ["sell carrot x10"], "no more orders today, so they stay for tomorrow");
    }

    #[test]
    fn gives_to_the_museum_before_anything_else() {
        let part = |item: Value, can: bool| json!({"item": item, "can": can, "have": false});
        let me = |can: i64| json!({"barn": {"carrot": 25, "stone": 1}, "museum": {"can": can, "sets": [
                {"id": "a", "items": [part(json!("carrot"), can > 0), part(json!("tomato"), false)]},
                {"id": "b", "done": true, "claimed": false, "items": [part(Value::Null, can > 0), part(json!("stone"), can > 0)]}]},
            "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "items": {"carrot": 25}}]});
        let on = config(|c| (c.donate, c.deliver_orders, c.claim_rewards) = (true, true, true));
        assert_eq!(sent(&game(0, me(3)), &on), ["museum_give", "museum_claim"], "24 carrots are left, too few for the order");
        assert_eq!(sent(&game(0, me(0)), &on), ["museum_claim", "deliver a"]);
        assert_eq!(sent(&game(0, me(3)), &config(|c| c.deliver_orders = true)), ["deliver a"], "only when switched on");
    }

    #[test]
    fn keeps_more_of_what_orders_pay_much_for() {
        let on = config(|c| c.sell_spare = true);
        let mut catalog = catalog();
        let item = |id: &str, price: i64, kind: &str| json!({"id": id, "base": price, "today": price, "kind": kind});
        catalog["items"] = json!([item("carrot", 1, "crop"), item("berry", 2, "crop"), item("egg", 12, "product"), item("wool", 36, "product"),
            item("bread", 10, "goods"), item("cake", 78, "goods"), item("sweater", 187, "goods"), item("bar", 93, "goods"),
            item("ring", 400, "goods"), item("rainbow", 564, "goods"), item("yarn", 200, "product"), item("pearl", 47, "product"), item("ore", 10, "ore")]);
        let animal = |id: &str, product: &str, level: i64| json!({"id": id, "product": product, "level": level});
        catalog["animals"] = json!([animal("chicken", "egg", 1), animal("sheep", "wool", 6), animal("mussel", "pearl", 20)]);
        let made = |id: &str, parts: Value| json!({"id": id, "level": 1, "minutes": 60, "needs": parts});
        catalog["recipes"] = json!([made("bread", json!({"carrot": 6})), made("cake", json!({"egg": 3})), made("sweater", json!({"wool": 3})),
            made("bar", json!({"ore": 5})), made("ring", json!({"bar": 1})), made("rainbow", json!({"yarn": 1, "sweater": 1}))]);
        catalog["ranch"] = json!({"rare_of": {"sheep": "yarn"}});
        let known = catalog.clone();
        let sold = |level: i64, me: Value, config: &Config| -> Vec<String> {
            let mut game = game(0, me);
            game["me"]["level"] = json!(level);
            let all = automatic(&game, &known, config);
            all.iter().map(|r| format!("{} {}", text(&r.body["item"]), r.body["count"])).collect()
        };
        let barn = json!({"carrot": 90, "berry": 90, "egg": 20, "bread": 12, "cake": 6, "sweater": 6, "bar": 6, "ring": 1,
            "rainbow": 1, "yarn": 2, "pearl": 3});
        let me = json!({"barn": barn});
        // For the cheap goods enough for one order, for the dear ones for two. No order asks for bars, for rare things or for
        // what the animals of a higher level give.
        let left = ["bar 6", "berry 40", "bread 10", "cake 2", "carrot 30", "egg 7", "pearl 3", "rainbow 1", "ring 1", "sweater 4", "yarn 1"];
        assert_eq!(sold(10, me.clone(), &on), left);
        let left = ["bar 6", "berry 65", "bread 10", "cake 4", "carrot 41", "egg 13", "pearl 3", "rainbow 1", "ring 1", "sweater 4", "yarn 1"];
        assert_eq!(sold(7, me, &on), left, "smaller orders");
        let little = json!({"barn": {"carrot": 69, "sweater": 2, "bread": 2, "cake": 4, "egg": 13}});
        assert!(sold(10, little, &on).is_empty(), "nine carrots are not worth a sale");
        let museum = |have: bool| json!({"barn": {"pearl": 3}, "museum": {"can": 0, "sets": [{"items": [{"item": "pearl", "have": have}]}]}});
        assert_eq!((sold(10, museum(false), &on), sold(10, museum(true), &on)), (vec!["pearl 2".to_owned()], vec!["pearl 3".to_owned()]));
        // Bread for the mine and bars for the next pick are kept, even when the pick needs a higher level.
        let me = json!({"barn": {"bread": 12, "bar": 6}, "mine": {"meals_max": 10, "next_pick": {"price": 1000, "level": 12, "needs": {"bar": 5}}}});
        let eats = config(|c| (c.sell_spare, c.mine, c.mine_food) = (true, true, true));
        assert_eq!(sold(10, me, &eats), ["bar 1", "bread 2"]);
        catalog["mine_food"] = json!({"bread": 5});
        let game = game(0, json!({"barn": {"bread": 45}, "mine": {"food_day": 30, "food_max": 200}}));
        let all = automatic(&game, &catalog, &eats);
        assert_eq!(all.iter().map(|r| number(&r.body["count"])).collect::<Vec<_>>(), [5], "40 loaves can be eaten in a day");
    }

    #[test]
    fn keeps_the_bread_for_the_mine_when_others_ask_for_it() {
        let mut farm = game(0, json!({"barn": {"bread": 12}, "mine": {"meals": 7, "meals_max": 10}}));
        farm["wants_market"] = json!([{"pid": "a", "name": "a", "slot": 0, "item": "bread", "n": 20, "price": 18}]);
        let sold = |mine: bool| {
            let config = config(|c| (c.sell_wanted, c.mine, c.mine_food) = (true, mine, true));
            automatic(&farm, &catalog(), &config).iter().map(|r| number(&r.body["count"])).collect::<Vec<_>>()
        };
        assert_eq!((sold(true), sold(false)), (vec![9], vec![12]), "three more can be eaten today, and those of tomorrow are baked tomorrow");
    }

    #[test]
    fn never_sells_at_a_loss() {
        let on = config(|c| c.sell_spare = true);
        let sold = |item: &str, base: i64, today: i64, wheat: i64| {
            let mut catalog = catalog();
            let info = json!([{"id": "wheat", "base": 1, "today": wheat, "kind": "crop"}, {"id": "bread", "base": 10, "today": 10, "kind": "goods"},
                {"id": "egg", "base": 12, "today": 12, "kind": "product"}, {"id": "melon", "base": 16, "today": 16, "kind": "crop"}]);
            catalog["items"] = info;
            let known = catalog["items"].as_array_mut().unwrap().iter_mut().find(|i| i["id"] == item).unwrap();
            (known["base"], known["today"]) = (json!(base), json!(today));
            let mut barn = json!({});
            barn[item] = json!(90);
            !automatic(&game(0, json!({"barn": barn})), &catalog, &on).is_empty()
        };
        assert!(sold("egg", 12, 12, 1) && sold("egg", 12, 15, 1));
        assert!(!sold("egg", 12, 11, 1), "the price is low today, so it waits");
        assert!(sold("bread", 10, 11, 1));
        assert!(!sold("bread", 10, 11, 2), "the wheat in it is worth 12");
        assert!(sold("melon", 16, 12, 1), "of no use for the farm, so there is nothing to wait for");
    }

    #[test]
    fn sells_stolen_crops_that_are_out_of_reach() {
        let on = config(|c| (c.sell_spare, c.deliver_orders) = (true, true));
        let mut farm = game(0, json!({"barn": {"melon": 3, "tomato": 3}}));
        assert_eq!(sent(&farm, &on), ["sell melon x3"], "tomatoes can be grown and used");
        farm["me"]["orders"] = json!([{"slot": 0, "id": "a", "ready": true, "value": 9, "items": {"melon": 2, "carrot": 9}}]);
        assert_eq!(sent(&farm, &on), ["sell melon x1"], "an order wants two of them");
        farm["me"] = json!({"level": 9, "barn": {"melon": 3}});
        assert!(sent(&farm, &on).is_empty(), "now it is a crop like any other");
    }

    #[test]
    fn buys_machines_and_rods_within_the_limits() {
        let on = config(|c| (c.upgrade, c.fish, c.make_goods) = (true, true, true));
        let me = |bench: i64, rod: i64| {
            json!({"next_rod": {"price": rod, "level": 3}, "workshop": {"next_slot": {"price": bench, "level": 5}, "slots": []}})
        };
        assert_eq!(sent(&game(90_000, me(1330, 500)), &on), ["buy_bench", "upgrade_rod"]);
        assert_eq!(sent(&game(21_500, me(1330, 500)), &on), ["buy_bench"], "both would go below the reserve");
        assert_eq!(sent(&game(90_000, me(5001, 5000)), &on), ["upgrade_rod"], "a single upgrade has a limit");
        assert!(sent(&game(90_000, me(1330, 500)), &config(|c| c.upgrade = true)).is_empty(), "nothing uses them");
        let mut locked = me(1330, 500);
        locked["workshop"]["next_slot"]["level"] = json!(10);
        assert_eq!(sent(&game(90_000, locked), &on), ["upgrade_rod"]);
        assert!(sent(&game(90_000, json!({"next_rod": null, "workshop": {"next_slot": null}})), &on).is_empty());
    }

    #[test]
    fn builds_the_workshop_when_there_is_none() {
        let on = config(|c| (c.upgrade, c.make_goods) = (true, true));
        let built = |gold: i64, level: i64, me: Value, config: &Config| {
            let mut catalog = catalog();
            catalog["workshop"] = json!({"price": 265, "level": level});
            let todo = automatic(&game(gold, me), &catalog, config);
            todo.iter().map(|r| format!("{} {}", r.name, r.body)).collect::<Vec<_>>()
        };
        let none = || json!({"workshop": null});
        assert_eq!(built(20_265, 5, none(), &on), [r#"盖加工坊 {"action":"buy_workshop"}"#]);
        assert!(built(20_264, 5, none(), &on).is_empty(), "it would go below the reserve");
        assert!(built(90_000, 6, none(), &on).is_empty(), "the player's level is too low");
        assert!(built(90_000, 5, json!({}), &on).is_empty(), "the game has to say so");
        assert!(built(90_000, 5, json!({"workshop": {"slots": [], "next_slot": null}}), &on).is_empty());
        assert!(built(90_000, 5, none(), &config(|c| c.upgrade = true)).is_empty(), "nobody uses the machines");
        assert!(built(90_000, 5, none(), &config(|c| c.make_goods = true)).is_empty());
    }

    #[test]
    fn trains_owned_pets_up_to_the_cap() {
        let pet = |id: &str, level: i64, train: Value| json!({"id": id, "level": level, "train": train});
        let me = json!({"pet_cap": 3, "pets": [pet("cat", 2, json!(120)), pet("corgi", 3, json!(300)),
            pet("dung_beetle", 1, json!(201)), pet("duck", 0, Value::Null)]});
        let on = config(|c| c.pets = true);
        assert_eq!(sent(&game(90_000, me.clone()), &on), ["train_pet cat", "train_pet dung_beetle"]);
        assert_eq!(sent(&game(20_300, me.clone()), &on), ["train_pet cat"], "both would go below the reserve");
        assert!(sent(&game(90_000, me), &config(|_| ())).is_empty());
    }

    #[test]
    fn buys_the_perk_that_pays_for_itself_soonest() {
        let perk = |id: &str, level: i64, step: f64, price: i64| json!({"id": id, "level": level, "bonus": 0.1, "next_bonus": 0.1 + step, "price": price});
        let with = |level: i64, soil: i64, harvest: i64| {
            json!({"level": level, "perk_cap": 9, "day_value_max": 900, "plots": vec![Value::Null; 9], "pens": vec![Value::Null; 6], "mine": {"pick": 2},
                "perks": [perk("angler", 1, 0.5, 10), perk("trade", 7, 0.02, 720), perk("soil", 7, 0.02, soil), perk("harvest", 9, 0.02, harvest)]})
        };
        let on = config(|c| (c.mine, c.buy_animals, c.fish, c.make_goods, c.deliver_orders) = (true, true, true, true, true));
        let next = |me: &Value, on: &Config| next_perk(me, &catalog(), on).map(|(price, id)| format!("{id} {price}"));
        // Faster soil adds about 40 gold a day here, better pay for orders 36.
        assert_eq!(next(&with(9, 500, 20), &on).unwrap(), "soil 500", "never fish, whose use nobody can tell, and nothing above the cap");
        assert_eq!(next(&with(9, 3000, 20), &on).unwrap(), "trade 720");
        assert_eq!(next(&with(9, 3000, 20), &config(|_| ())).unwrap(), "soil 3000", "without orders the trade perk is useless");
        assert_eq!(next(&with(9, 4000, 20), &config(|_| ())), None, "a hundred days are too long");
        // What takes long waits for everything that pays off sooner.
        let slow = with(9, 3000, 20);
        for change in [|me: &mut Value| me["mine"]["pick"] = json!(1), |me: &mut Value| me["pens"] = json!([null, null, null, null, null]),
            |me: &mut Value| me["workshop"] = json!({"next_slot": {"price": 500, "level": 6}}), |me: &mut Value| me["level"] = json!(8)] {
            let (mut slow, mut quick) = (slow.clone(), with(9, 100, 20));
            (change(&mut slow), change(&mut quick));
            assert_eq!(next(&slow, &on), None, "{slow}");
            assert_eq!(next(&quick, &on).unwrap(), "soil 100", "three days are soon enough");
        }
        let mut later = slow.clone();
        later["workshop"] = json!({"next_slot": {"price": 1500, "level": 12}});
        assert!(next(&later, &on).is_some());
    }

    #[test]
    fn swaps_orders_that_cannot_be_made_or_lose_gold() {
        let paid = |slot: i64, gold: i64, items: Value| json!({"slot": slot, "id": "x", "ready": true, "value": 9, "gold": gold, "items": items});
        let order = |slot: i64, items: Value| paid(slot, 9000, items);
        let me = json!({"barn": {}, "plots": [null, null, null], "orders": [order(0, json!({"carrot": 500})),
            order(1, json!({"carrot": 1, "melon": 1})), order(2, json!({"stone": 1})),
            {"slot": 3, "ready": false, "items": {"melon": 1}}, paid(4, 20, json!({"carrot": 90}))]});
        let swapped = automatic(&game(0, me.clone()), &catalog(), &config(|c| c.skip_orders = true));
        let bodies: Vec<&Value> = swapped.iter().map(|r| &r.body).collect();
        assert_eq!(bodies, [&json!({"action": "skip_order", "slot": 1}), &json!({"action": "skip_order", "slot": 4})]);
        assert!(sent(&game(0, me), &config(|c| c.deliver_orders = true)).is_empty(), "only when switched on");
        // Nothing is planted for an order that is about to be swapped.
        let me = json!({"barn": {}, "plots": [null, null, null], "orders": [paid(4, 20, json!({"carrot": 90}))]});
        assert_eq!(planted(&game(0, me.clone()), &config(|c| (c.plant_for_orders, c.skip_orders) = (true, true))), ["all wheat"]);
        assert_eq!(planted(&game(0, me), &config(|c| c.plant_for_orders = true)), ["0 carrot", "all wheat"]);
    }

    #[test]
    fn swaps_orders_that_add_too_little_for_their_share_of_the_day() {
        let on = config(|c| (c.skip_orders, c.deliver_orders, c.plant_for_orders) = (true, true, true));
        // A plot with carrots takes 24.75 minutes, in which wheat brings 2.83 gold. Nine carrots cost 14.5 gold in all.
        let farm = |gold: i64, carrots: i64| {
            let mut farm = game(0, json!({"barn": {"carrot": carrots}, "plots": vec![Value::Null; 5],
                "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": gold, "items": {"carrot": 9}}]}));
            farm["me"]["day_value_left"] = json!(300);
            farm
        };
        let names = |farm: &Value| automatic(farm, &catalog(), &on).into_iter().map(|r| r.name).collect::<Vec<_>>();
        assert!(names(&farm(24, 0)).is_empty());
        assert_eq!(planted(&farm(24, 0), &on), ["0 carrot", "1 carrot", "2 carrot", "all wheat"]);
        assert_eq!(names(&farm(20, 0)), ["换掉赚头小的订单（占 9 点额度，只多赚 6 金币）"]);
        assert_eq!(planted(&farm(20, 0), &on), ["all wheat"]);
        assert_eq!(names(&farm(10, 0)), ["换掉亏本的订单（少赚约 4 金币）"]);
        assert_eq!(names(&farm(10, 9)), ["交订单"], "what is complete is handed over for any gain");
        assert_eq!(names(&farm(8, 9)), ["换掉亏本的订单（少赚约 1 金币）"], "the shop pays more, so nothing is handed over");
        assert_eq!(sent(&farm(8, 9), &config(|c| c.deliver_orders = true)), ["deliver a"], "the player wants to keep every order");
    }

    #[test]
    fn hands_over_the_largest_order_last() {
        let on = config(|c| (c.deliver_orders, c.sell_spare) = (true, true));
        let order = |slot: i64, value: i64, gold: i64, items: Value| json!({"slot": slot, "id": slot, "ready": true, "value": value, "gold": gold, "items": items});
        let orders = json!([order(0, 40, 990, json!({"egg": 4})), order(1, 9, 900, json!({"carrot": 9}))]);
        let farm = |carrots: i64, left: i64, day: i64| {
            let mut farm = game(0, json!({"barn": {"egg": 4, "carrot": carrots}, "plots": vec![Value::Null; 5], "day_value_left": left, "orders": orders}));
            farm["day_end"] = json!(1000 + day);
            farm
        };
        assert_eq!(sent(&farm(9, 300, 90_000), &on), ["deliver 1", "deliver 0"]);
        assert_eq!(sent(&farm(9, 10, 90_000), &on), ["deliver 1", "deliver 0"], "the game takes orders as long as anything is left");
        assert!(sent(&farm(0, 40, 90_000), &on).is_empty(), "nothing would be left for the carrots, which come soon");
        assert_eq!(sent(&farm(0, 41, 90_000), &on), ["deliver 0"]);
        assert_eq!(sent(&farm(0, 40, 1500), &on), ["deliver 0"], "the carrots come too late today");
        assert_eq!(sent(&farm(9, 9, 90_000), &on), ["deliver 1"], "the eggs are kept for tomorrow");
    }

    #[test]
    fn hands_over_nothing_once_the_daily_limit_is_used_up() {
        // The better order is complete and waits for tomorrow with its eggs. There are enough for the other one instead.
        let orders = json!([{"slot": 0, "id": "a", "ready": true, "value": 100, "gold": 900, "items": {"egg": 10}},
                            {"slot": 1, "id": "b", "ready": true, "value": 80, "gold": 300, "items": {"egg": 8}}]);
        let on = config(|c| c.deliver_orders = true);
        let farm = |left: i64| {
            let mut farm = game(0, json!({"barn": {"egg": 12}, "pens": [{"animal": "hen"}], "orders": orders, "day_value_left": left}));
            farm["day_end"] = json!(1000 + 6 * 3600);
            farm
        };
        assert_eq!(sent(&farm(500), &on), ["deliver a"]);
        assert!(sent(&farm(0), &on).is_empty(), "the game would refuse it at every look");
    }

    #[test]
    fn makes_the_goods_for_tomorrow_after_those_for_today() {
        let on = config(|c| (c.deliver_orders, c.plant_for_orders) = (true, true));
        let order = |slot: i64, gold: i64, items: Value| json!({"slot": slot, "id": slot, "ready": true, "value": 9, "gold": gold, "items": items});
        let orders = json!([order(0, 80, json!({"tomato": 9})), order(1, 90, json!({"carrot": 9}))]);
        let farm = |plots: usize, left: i64| game(0, json!({"barn": {}, "plots": vec![Value::Null; plots], "day_value_left": left, "orders": orders}));
        let carrots = ["0 carrot", "1 carrot", "2 carrot"];
        assert_eq!(planted(&farm(5, 5), &on), [&carrots[..], &["all wheat"]].concat(), "there is only room for the better one");
        let both = [&carrots[..], &["3 tomato", "4 tomato", "5 tomato", "all wheat"]].concat();
        assert_eq!(planted(&farm(8, 5), &on), both);
        assert_eq!(planted(&farm(8, 0), &on), both, "nothing is left of today, so both are for tomorrow");
    }

    #[test]
    fn swaps_mediocre_orders_while_the_game_takes_none() {
        let on = config(|c| (c.skip_orders, c.deliver_orders, c.plant_for_orders) = (true, true, true));
        // Nine carrots cost 14.5 gold in all.
        let farm = |gold: i64, left: i64| game(0, json!({"barn": {}, "plots": vec![Value::Null; 5], "day_value_left": left,
            "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": gold, "items": {"carrot": 9}}]}));
        let names = |farm: &Value| automatic(farm, &catalog(), &on).into_iter().map(|r| r.name).collect::<Vec<_>>();
        assert!(names(&farm(25, 1)).is_empty(), "good enough for today");
        assert_eq!(names(&farm(25, 0)), ["换掉赚头一般的订单（今天交不了，占 9 点额度只多赚 11 金币）"]);
        assert_eq!(planted(&farm(25, 0), &on), ["all wheat"]);
        assert_eq!(names(&farm(20, 0)), ["换掉赚头小的订单（占 9 点额度，只多赚 6 金币）"]);
        assert!(names(&farm(27, 0)).is_empty(), "a good one stays");
        assert_eq!(planted(&farm(27, 0), &on), ["0 carrot", "1 carrot", "2 carrot", "all wheat"]);
    }

    #[test]
    fn the_best_order_gets_plots_and_machines_first() {
        let on = config(|c| (c.make_goods, c.plant_for_orders) = (true, true));
        let order = |slot: i64, gold: i64, items: Value| json!({"slot": slot, "id": slot, "ready": true, "value": 9, "gold": gold, "items": items});
        let farm = |barn: Value, orders: Value| game(0, json!({"barn": barn, "orders": orders, "plots": [null, null, null], "workshop": {"slots": [null]}}));
        // Ketchup is made of five tomatoes.
        let orders = json!([order(0, 40, json!({"carrot": 9})), order(1, 900, json!({"ketchup": 1}))]);
        assert_eq!(planted(&farm(json!({}), orders), &on), ["0 tomato", "all wheat"], "only one plot is for orders");
        let orders = json!([order(0, 60, json!({"ketchup": 1})), order(1, 900, json!({"tomato": 5, "carrot": 9}))]);
        assert!(sent(&farm(json!({"tomato": 5}), orders.clone()), &on).is_empty(), "the better order needs the tomatoes itself");
        assert_eq!(sent(&farm(json!({"tomato": 10}), orders), &on), ["craft ketchup"]);
    }

    #[test]
    fn work_orders_that_lose_gold_get_no_plots() {
        let on = config(|c| (c.deliver_orders, c.plant_for_orders) = (true, true));
        let farm = |gold: i64| game(0, json!({"barn": {}, "plots": vec![Value::Null; 5], "daily": [{"slot": 0, "id": "a", "gold": gold, "items": {"carrot": 9}}]}));
        assert_eq!(planted(&farm(17), &on), ["0 carrot", "1 carrot", "2 carrot", "all wheat"]);
        assert_eq!(planted(&farm(14), &on), ["all wheat"]);
    }

    #[test]
    fn loads_the_ship_and_sends_it_when_full() {
        let ship = |done: bool| json!({"here": true, "leave_at": 9000, "crates": [
            {"item": "bread", "n": 4, "done": done}, {"item": "carrot", "n": 9, "done": true}]});
        let on = config(|c| c.deliver_orders = true);
        assert_eq!(sent(&game(0, json!({"barn": {"bread": 4}, "ship": ship(false)})), &on), ["ship_load 0"]);
        assert!(sent(&game(0, json!({"barn": {"bread": 3}, "ship": ship(false)})), &on).is_empty());
        assert_eq!(sent(&game(0, json!({"barn": {}, "ship": ship(true)})), &on), ["ship_send"]);
    }

    /// Ships pay half as much again as the shop. At this level, a crate takes goods for up to 35 gold.
    fn with_ships(change: impl Fn(&mut Value)) -> Value {
        let mut catalog = catalog();
        catalog["ship"] = json!({"level": 4});
        change(&mut catalog);
        catalog
    }

    #[test]
    fn keeps_a_crate_of_goods_for_the_next_ship() {
        let sold = |deliver: bool| {
            let on = config(|c| (c.sell_spare, c.deliver_orders) = (true, deliver));
            let me = json!({"barn": {"bread": 9}, "plots": [{"crop": null}], "workshop": {"slots": [null]}});
            number(&automatic(&game(0, me), &with_ships(|_| ()), &on)[0].body["count"])
        };
        assert_eq!((sold(false), sold(true)), (7, 6), "no order takes more than two loaves, but a crate takes three");
    }

    #[test]
    fn the_shop_gets_nothing_that_the_plots_grow_for_the_next_ship() {
        let on = config(|c| (c.sell_spare, c.deliver_orders, c.plant_for_orders, c.make_goods) = (true, true, true, false));
        let sold = |crop: &str, count: i64| {
            let me = json!({"barn": {crop: count, "bread": 1}, "plots": [{"crop": null}], "workshop": {"slots": [null]}});
            automatic(&game(0, me), &with_ships(|_| ()), &on).iter().filter_map(|r| r.body["count"].as_i64()).sum::<i64>()
        };
        assert_eq!(sold("wheat", 100), 53, "a crate takes 35, and the two loaves that miss in another one 12");
        assert_eq!(sold("carrot", 100), 65, "the plots grow none for it, but the last crate stays");
    }

    #[test]
    fn machines_leave_a_crate_of_products_for_the_next_ship() {
        let catalog = with_ships(|c| {
            c["items"].as_array_mut().unwrap().push(json!({"id": "cake", "today": 300, "kind": "goods"}));
            c["recipes"].as_array_mut().unwrap().push(json!({"id": "cake", "name": "蛋糕", "level": 3, "needs": {"egg": 1}}));
        });
        let made = |deliver: bool, eggs: i64, orders: Value| {
            let on = config(|c| (c.make_goods, c.deliver_orders) = (true, deliver));
            let me = json!({"barn": {"egg": eggs}, "pens": [{"animal": "hen", "fed_at": 900, "ready_at": 9000}], "workshop": {"slots": [null, null, null, null]}, "orders": orders});
            automatic(&game(0, me), &catalog, &on).iter().map(|r| number(&r.body["count"]).max(1)).sum::<i64>()
        };
        assert_eq!((made(false, 5, json!([])), made(true, 5, json!([]))), (4, 2), "three of the five eggs are for the ship");
        let order = json!([{"slot": 0, "id": "a", "ready": true, "value": 300, "gold": 900, "items": {"cake": 1}}]);
        assert_eq!(made(true, 3, order), 1, "orders pay more, so they get the eggs");
    }

    #[test]
    fn grows_and_makes_a_crate_for_the_next_ship() {
        // A tomato costs the plots 2.5 gold. The shop pays two for it and the ship three.
        let catalog = with_ships(|c| {
            c["items"][2]["today"] = json!(2);
            c["items"].as_array_mut().unwrap().push(json!({"id": "ketchup", "today": 5, "kind": "goods"}));
            c["recipes"][3]["needs"]["tomato"] = json!(1);
        });
        let planted = |deliver: bool, tomatoes: i64| {
            let on = config(|c| (c.plant_for_orders, c.deliver_orders) = (true, deliver));
            let me = json!({"barn": {"tomato": tomatoes}, "plots": vec![json!({"crop": null}); 4]});
            planting(&game(500, me), &catalog, &on).unwrap().iter().map(|b| text(&b["crop"]).to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(planted(true, 0), ["tomato", "tomato", "wheat"], "two plots always stay for the other crop");
        assert_eq!(planted(true, 15), ["tomato", "wheat"], "a crate takes 17");
        assert_eq!((planted(true, 17), planted(false, 0)), (vec!["wheat".into()], vec!["wheat".into()]));
        let made = |deliver: bool, ketchup: i64| {
            let on = config(|c| (c.make_goods, c.deliver_orders) = (true, deliver));
            let me = json!({"barn": {"wheat": 41, "tomato": 18, "bread": 3, "ketchup": ketchup}, "plots": [{"crop": null}], "workshop": {"slots": [null]}});
            text(&automatic(&game(0, me), &catalog, &on)[0].body["recipe"]).to_owned()
        };
        assert_eq!((made(false, 0), made(true, 0), made(true, 7)), ("bread".into(), "ketchup".into(), "bread".into()), "the shop pays more for bread");
    }

    #[test]
    fn makes_ordered_goods_first_and_bread_from_spare_wheat() {
        let on = config(|c| c.make_goods = true);
        let me = |wheat: i64, slots: Value, items: Value| {
            json!({"barn": {"wheat": wheat, "tomato": 26}, "workshop": {"slots": slots},
                   "daily": [{"slot": 0, "id": "a", "done": false, "gold": 90, "items": items}]})
        };
        assert_eq!(sent(&game(0, me(40, json!([null, null]), json!({}))), &on), ["craft bread x2"]);
        assert_eq!(sent(&game(0, me(8, json!([null, null]), json!({}))), &on), ["craft bread"]);
        assert_eq!(sent(&game(0, me(40, json!([null, null, null]), json!({"ketchup": 2}))), &on), ["craft ketchup x2", "craft bread"]);
        // The wheat is kept for the order that asks for it.
        assert!(sent(&game(0, me(28, json!([null]), json!({"wheat": 23}))), &on).is_empty());
        // A finished loaf is collected and its machine is used again. A busy machine is left alone.
        let busy = json!({"recipe": "ketchup", "ready": false, "ready_at": 9000});
        let done = json!({"recipe": "bread", "ready": false, "ready_at": 90});
        let again = sent(&game(0, me(40, json!([busy, done]), json!({"ketchup": 1}))), &on);
        assert_eq!(again, ["collect_craft", "craft bread"]);
    }

    #[test]
    fn plants_what_orders_miss_but_keeps_two_plots() {
        let on = config(|c| c.plant_for_orders = true);
        let empty = json!({"crop": null});
        let growing = |crop: &str| json!({"crop": crop, "left": 3});
        let me = |plots: Vec<Value>, carrots: i64| {
            json!({"barn": {}, "plots": plots, "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9,
                   "items": {"carrot": carrots, "melon": 5, "wheat": 9}}]})
        };
        let seven = vec![empty.clone(); 7];
        assert_eq!(planted(&game(0, me(seven.clone(), 6)), &on), ["0 carrot", "1 carrot", "all wheat"]);
        assert_eq!(planted(&game(0, me(seven.clone(), 90)), &on).len(), 6, "five plots of carrots, then wheat");
        assert_eq!(planted(&game(0, me(seven.clone(), 90)), &config(|_| ())), ["all wheat"]);
        // Six carrots are already growing.
        let some = vec![growing("carrot"), growing("carrot"), empty.clone(), empty.clone()];
        assert_eq!(planted(&game(0, me(some, 6)), &on), ["all wheat"]);
        assert!(planted(&game(0, me(vec![growing("wheat")], 6)), &on).is_empty());
        assert!(planting(&game(0, me(seven, 6)), &catalog(), &config(|c| c.crop = "melon".into())).is_err());
    }

    #[test]
    fn plants_only_as_much_as_the_real_harvest_leaves_open() {
        let on = config(|c| c.plant_for_orders = true);
        let farm = |plots: Vec<Value>, carrots: i64| {
            game(0, json!({"barn": {}, "plots": plots, "perks": [{"id": "harvest", "bonus": 0.5}],
                "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": 900, "items": {"carrot": carrots}}]}))
        };
        let (empty, growing) = (Value::Null, json!({"crop": "carrot", "left": 3}));
        assert_eq!(planted(&farm(vec![empty.clone(); 7], 9), &on), ["0 carrot", "1 carrot", "all wheat"], "two plots give nine");
        assert_eq!(planted(&farm(vec![empty.clone(); 7], 10), &on).len(), 4);
        let some = vec![growing.clone(), growing, empty.clone(), empty.clone(), empty];
        assert_eq!(planted(&farm(some.clone(), 9), &on), ["all wheat"], "nine are growing already");
        assert_eq!(planted(&farm(some, 10), &on), ["2 carrot", "all wheat"]);
    }

    #[test]
    fn the_app_picks_the_crop_that_earns_most_and_keeps_the_ovens_busy() {
        let mut catalog = catalog();
        for (i, season) in [json!([0, 0, 0, -50]), json!([0, 0, 0, 100])].into_iter().enumerate() {
            catalog["crops"][i]["season"] = season;
        }
        let plant = |season: i64, wheat: i64, growing: i64, on: &Config| -> Vec<String> {
            let mut plots = vec![Value::Null; 8];
            (0..growing as usize).for_each(|i| plots[i] = json!({"crop": "wheat", "left": 1}));
            let farm = game(0, json!({"season": {"index": season}, "barn": {"wheat": wheat}, "plots": plots, "workshop": {"slots": [null]}}));
            let all = planting(&farm, &catalog, on).unwrap();
            all.iter().map(|b| format!("{} {}", b["plot"], text(&b["crop"])).replace('"', "")).collect()
        };
        let on = config(|c| { c.crop = AUTO_CROP.into(); c.make_goods = true });
        assert_eq!(plant(0, 0, 0, &on), ["all wheat"]);
        // In winter carrots earn more, but a loaf is still worth more than its wheat. One oven gets enough for two loaves.
        assert_eq!(plant(3, 12, 0, &on), ["all carrot"]);
        assert_eq!(plant(3, 9, 0, &on), ["0 wheat", "1 wheat", "2 wheat", "all carrot"]);
        assert_eq!(plant(3, 9, 2, &on), ["2 wheat", "all carrot"], "two are growing already");
        assert_eq!(plant(3, 0, 0, &config(|c| c.crop = AUTO_CROP.into())), ["all carrot"], "nobody bakes");
    }

    #[test]
    fn does_not_sell_the_crops_that_it_grows_for_the_machines() {
        // Otherwise it sows them again at once, and other crops that earn more never get a plot.
        let mut catalog = catalog();
        catalog["crops"][1]["yield"] = json!(20); // Carrots earn most
        catalog["items"].as_array_mut().unwrap().push(json!({"id": "omelet", "today": 90, "kind": "goods"}));
        catalog["recipes"].as_array_mut().unwrap().push(json!({"id": "omelet", "level": 3, "minutes": 20, "needs": {"egg": 1, "tomato": 3}}));
        let on = config(|c| (c.crop, c.make_goods, c.plant_for_orders, c.sell_spare) = (AUTO_CROP.into(), true, true, true));
        let busy = json!({"recipe": "copper_bar", "ready_at": 90_000});
        let farm = |wheat: i64, tomato: i64| {
            game(0, json!({"barn": {"wheat": wheat, "tomato": tomato}, "plots": vec![Value::Null; 4], "pens": [{"animal": "hen"}], "workshop": {"slots": vec![busy.clone(); 4]}}))
        };
        let grown = |crop: &str| (0..200).find(|n| {
            let (wheat, tomato) = if crop == "wheat" { (*n, 200) } else { (200, *n) };
            !planting(&farm(wheat, tomato), &catalog, &on).unwrap().iter().any(|b| b["crop"] == crop && b["plot"] != "all")
        });
        let kept = |crop: &str| {
            let all = automatic(&farm(200, 200), &catalog, &on);
            200 - all.iter().filter(|r| r.body["action"] == "sell" && r.body["item"] == crop).map(|r| number(&r.body["count"])).sum::<i64>()
        };
        assert_eq!((grown("wheat"), grown("tomato")), (Some(48), Some(36)), "two loaves for each oven, and what a day of eggs needs");
        assert_eq!((kept("wheat"), kept("tomato")), (48, 36));
        assert_eq!(kept("carrot"), 200, "there are none");
    }

    #[test]
    fn sows_what_its_gold_pays_for() {
        let mut catalog = catalog();
        catalog["crops"][2]["yield"] = json!(90); // Tomatoes earn most
        catalog["crops"][1]["yield"] = json!(9);
        let sown = |gold: i64, crop: &str| {
            let farm = game(gold, json!({"barn": {}, "plots": vec![Value::Null; 6]}));
            text(&planting(&farm, &catalog, &config(|c| c.crop = crop.into())).unwrap()[0]["crop"]).to_owned()
        };
        assert_eq!(sown(12, AUTO_CROP), "tomato");
        assert_eq!(sown(11, AUTO_CROP), "wheat", "six tomatoes or carrots cost twelve");
        assert_eq!((sown(5, AUTO_CROP), sown(5, "tomato")), ("tomato".into(), "tomato".into()), "nothing fits, and the player's choice stays");
    }

    #[test]
    fn plants_for_the_ship_only_when_it_ripens_in_time() {
        let on = config(|c| c.plant_for_orders = true);
        let me = |leave_at: i64, gold: i64| {
            json!({"barn": {}, "plots": vec![json!({"crop": null}); 4],
                   "ship": {"here": true, "leave_at": leave_at, "crates": [{"item": "carrot", "n": 3, "gold": gold, "done": false}]}})
        };
        assert_eq!(planted(&game(0, me(1000 + 1800, 90)), &on), ["0 carrot", "all wheat"]);
        assert_eq!(planted(&game(0, me(1000 + 1200, 90)), &on), ["all wheat"]);
        assert_eq!(planted(&game(0, me(1000 + 1800, 1)), &on), ["all wheat"], "it would lose gold");
    }

    #[test]
    fn idle_machines_make_what_earns_most_per_minute() {
        let mut catalog = catalog();
        catalog["items"].as_array_mut().unwrap().extend([json!({"id": "cake", "today": 62}), json!({"id": "ketchup", "today": 9})]);
        catalog["recipes"] = json!([{"id": "ketchup", "level": 3, "minutes": 45, "needs": {"tomato": 5}},
            {"id": "bread", "level": 3, "minutes": 20, "needs": {"wheat": 6}}, {"id": "cake", "level": 3, "minutes": 180, "needs": {"egg": 2}},
            {"id": "pie", "level": 9, "minutes": 1, "needs": {"egg": 1}}]);
        let on = config(|c| c.make_goods = true);
        let made = |catalog: &Value, barn: Value, slots: Value, orders: Value| -> Vec<String> {
            let game = game(0, json!({"barn": barn, "workshop": {"slots": slots}, "orders": orders}));
            let all = automatic(&game, catalog, &on);
            all.iter().map(|r| format!("{} {}", text(&r.body["recipe"]), number(&r.body["count"]).max(1))).collect()
        };
        let barn = json!({"egg": 2, "wheat": 6, "tomato": 10});
        let free = json!([null, null, null]);
        assert_eq!(made(&catalog, barn.clone(), free.clone(), json!([])), ["cake 1", "bread 1"], "the wheat for more bread comes soon");
        let bread = json!({"recipe": "bread", "ready_at": 9000});
        assert_eq!(made(&catalog, json!({"tomato": 10}), json!([bread, bread, null]), json!([])), ["ketchup 1"], "two plots feed two ovens");
        let order = json!([{"slot": 0, "ready": true, "gold": 900, "items": {"wheat": 50}}]);
        assert_eq!(made(&catalog, barn.clone(), free.clone(), order), ["cake 1", "ketchup 2"], "the wheat is spoken for");
        catalog["items"][4]["today"] = json!(40);
        assert_eq!(made(&catalog, barn, free, json!([])), ["bread 1"], "the eggs are worth more than the cake");
    }

    /// Gold bars become rings, which need a ruby each. A gold bar alone brings 0.42 gold a minute, an iron bar 0.50, a ring
    /// with its bar 0.63, and cloth 0.16.
    fn jeweller() -> Value {
        let mut catalog = catalog();
        let item = |id: &str, kind: &str, price: i64| json!({"id": id, "kind": kind, "base": price, "today": price});
        let items = [item("gold_ore", "ore", 20), item("iron_ore", "ore", 10), item("ruby", "ore", 100), item("gold_bar", "goods", 200),
            item("iron_bar", "goods", 110), item("ring", "goods", 540), item("cloth", "goods", 53)];
        catalog["items"].as_array_mut().unwrap().extend(items);
        catalog["recipes"] = json!([{"id": "gold_bar", "level": 5, "minutes": 240, "needs": {"gold_ore": 5}}, {"id": "iron_bar", "level": 5, "minutes": 120, "needs": {"iron_ore": 5}},
            {"id": "ring", "level": 5, "minutes": 300, "needs": {"gold_bar": 1, "ruby": 1}}, {"id": "cloth", "level": 3, "minutes": 300, "needs": {"wheat": 4}}]);
        catalog
    }

    fn made(catalog: &Value, on: &Config, me: Value) -> Vec<String> {
        let todo = automatic(&game(0, me), catalog, on);
        let crafts = todo.iter().map(|r| &r.body).filter(|b| b["action"] == "craft");
        crafts.map(|b| format!("{} {}", text(&b["recipe"]), number(&b["count"]).max(1))).collect()
    }

    #[test]
    fn machines_make_the_parts_of_better_goods_first() {
        let (catalog, on) = (jeweller(), config(|c| c.make_goods = true));
        let made = |bars: i64, rubies: i64, slots: Value| {
            let barn = json!({"gold_ore": 20, "iron_ore": 20, "gold_bar": bars, "ruby": rubies});
            made(&catalog, &on, json!({"barn": barn, "workshop": {"slots": slots}}))
        };
        let melting = json!({"recipe": "gold_bar", "ready_at": 9000});
        assert_eq!(made(0, 0, json!([null])), ["iron_bar 1"], "a gold bar alone brings less");
        assert_eq!(made(0, 1, json!([null])), ["gold_bar 1"], "with the ring that it becomes it brings more");
        assert_eq!(made(0, 1, json!([null, null])), ["gold_bar 1", "iron_bar 1"], "one bar is enough for one ruby");
        assert_eq!(made(0, 1, json!([melting, null])), ["iron_bar 1"], "that one is in a machine already");
        assert_eq!(made(0, 2, json!([melting, null])), ["gold_bar 1"]);
        assert_eq!(made(1, 2, json!([null, null, null])), ["ring 1", "gold_bar 1", "iron_bar 1"]);
    }

    #[test]
    fn machines_make_what_other_players_pay_well_for() {
        // In the shop, bread brings 0.19 gold a minute.
        let mut catalog = jeweller();
        catalog["recipes"].as_array_mut().unwrap().push(json!({"id": "bread", "name": "面包", "level": 3, "minutes": 20, "needs": {"wheat": 6}}));
        catalog["mine_food"] = json!({"bread": 5});
        let both = config(|c| (c.make_goods, c.sell_wanted) = (true, true));
        let want = |pid: &str, n: i64, price: i64| json!({"pid": pid, "name": pid, "slot": 1, "item": "bread", "n": n, "price": price});
        let made = |on: &Config, bread: i64, slots: Value, wants: Value, more: Value| {
            let mut farm = game(0, json!({"pid": "me", "barn": {"wheat": 60, "iron_ore": 15, "bread": bread}, "workshop": {"slots": slots}}));
            farm["wants_market"] = wants;
            more.as_object().into_iter().flatten().for_each(|(key, value)| farm["me"][key] = value.clone());
            let todo = automatic(&farm, &catalog, on);
            let crafts = todo.iter().map(|r| &r.body).filter(|b| b["action"] == "craft");
            crafts.map(|b| format!("{} {}", text(&b["recipe"]), number(&b["count"]).max(1))).collect::<Vec<_>>()
        };
        let (free, none) = (json!([null, null, null]), json!({}));
        assert_eq!(made(&both, 0, free.clone(), json!([want("a", 2, 20)]), none.clone()), ["bread 2", "iron_bar 1"], "0.63 gold a minute after the fee");
        let mut farm = game(0, json!({"pid": "me", "barn": {"wheat": 6}, "workshop": {"slots": [null]}}));
        farm["wants_market"] = json!([want("a", 2, 20)]);
        assert_eq!(automatic(&farm, &catalog, &both)[0].name, "做面包（有人求购）", "the log tells why");
        let alone = config(|c| c.make_goods = true);
        assert_eq!(made(&alone, 0, free.clone(), json!([want("a", 2, 20)]), none.clone()), ["iron_bar 3"], "only when switched on");
        assert_eq!(made(&both, 0, free.clone(), json!([want("a", 2, 14), want("me", 9, 30)]), none.clone()), ["iron_bar 3"], "an iron bar brings more than bread for 14");
        assert_eq!(made(&both, 0, free.clone(), json!([want("a", 2, 17)]), none.clone()), ["bread 2", "iron_bar 1"], "0.48 instead of 0.50, but the ore can wait");
        assert_eq!(made(&both, 0, free.clone(), json!([want("a", 2, 16)]), none.clone()), ["iron_bar 3"], "0.43 is too little");
        // One loaf is sold now and one is in the oven.
        let oven = json!([{"recipe": "bread", "ready_at": 9000}, null, null, null]);
        assert_eq!(made(&both, 1, oven.clone(), json!([want("a", 3, 20)]), none.clone()), ["bread 1", "iron_bar 2"], "no more than somebody asks for");
        assert_eq!(made(&both, 0, oven, json!([want("a", 1, 19), want("b", 1, 20)]), none.clone()), ["bread 1", "iron_bar 2"], "one of them gets that from the oven");
        assert_eq!(made(&both, 2, free.clone(), json!([want("a", 2, 20)]), none.clone()), ["iron_bar 3"], "both are sold now");
        assert_eq!(made(&both, 0, free.clone(), json!([want("a", 1, 19), want("b", 1, 20)]), none.clone()), ["bread 1", "bread 1", "iron_bar 1"], "one for each of them");
        let order = json!({"orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": 90, "items": {"bread": 1}}]});
        assert_eq!(made(&both, 0, free.clone(), json!([want("a", 1, 20)]), order), ["bread 1", "bread 1", "iron_bar 1"], "the first one is for the order");
        let hungry = config(|c| (c.make_goods, c.sell_wanted, c.mine, c.mine_food) = (true, true, true, true));
        let mine = json!({"mine": {"meals": 9, "meals_max": 10}});
        assert_eq!(made(&hungry, 0, free, json!([want("a", 1, 20)]), mine), ["bread 1", "bread 1", "iron_bar 1"], "the first one is for the mine");
    }

    #[test]
    fn makes_nothing_for_others_that_the_shop_would_not_take_either() {
        // An iron bar is worth less than its ore, and whoever asks for it may be gone when it is ready.
        let made = |ore: i64| {
            let mut catalog = jeweller();
            catalog["recipes"][1]["needs"] = json!({"iron_ore": ore});
            let on = config(|c| (c.make_goods, c.sell_wanted) = (true, true));
            let mut farm = game(0, json!({"pid": "me", "barn": {"iron_ore": 15}, "workshop": {"slots": [null]}}));
            farm["wants_market"] = json!([{"pid": "a", "name": "a", "slot": 1, "item": "iron_bar", "n": 1, "price": 900}]);
            automatic(&farm, &catalog, &on).into_iter().map(|r| r.name).collect::<Vec<_>>()
        };
        assert!(made(12).is_empty(), "120 gold of ore for 110");
        assert_eq!(made(10), ["做（有人求购）"]);
    }

    #[test]
    fn makes_goods_for_an_order_and_for_a_request_at_once() {
        let on = config(|c| (c.make_goods, c.sell_wanted) = (true, true));
        let order = json!([{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": 900, "items": {"iron_bar": 1}}]);
        let mut farm = game(0, json!({"pid": "me", "barn": {"iron_ore": 20}, "workshop": {"slots": [null, null, null]}, "orders": order}));
        farm["wants_market"] = json!([{"pid": "a", "name": "a", "slot": 1, "item": "iron_bar", "n": 1, "price": 200}]);
        let made: Vec<String> = automatic(&farm, &jeweller(), &on).into_iter().map(|r| r.name).collect();
        assert_eq!(made, ["做", "做（有人求购）", "做"], "one for each of them, and one for the shop");
    }

    #[test]
    fn waits_for_bread_only_at_its_own_worth() {
        let (mut catalog, on) = (jeweller(), config(|c| c.make_goods = true));
        let items = [json!({"id": "bread", "kind": "goods", "base": 10, "today": 10}), json!({"id": "toast", "kind": "goods", "base": 200, "today": 200})];
        catalog["items"].as_array_mut().unwrap().extend(items);
        let recipes = [json!({"id": "bread", "level": 3, "minutes": 20, "needs": {"wheat": 3}}), json!({"id": "toast", "level": 5, "minutes": 10, "needs": {"bread": 1, "ruby": 1}})];
        catalog["recipes"].as_array_mut().unwrap().extend(recipes);
        // Toast is worth a lot. But there is no wheat for its bread, and other bread earns less than an iron bar.
        assert_eq!(made(&catalog, &on, json!({"barn": {"iron_ore": 5, "ruby": 1}, "workshop": {"slots": [null]}})), ["iron_bar 1"]);
    }

    #[test]
    fn keeps_the_bars_that_become_better_goods() {
        let catalog = jeweller();
        let sold = |rubies: i64, make: bool| -> Vec<String> {
            let on = config(|c| (c.sell_spare, c.make_goods) = (true, make));
            let busy = json!({"recipe": "cloth", "ready_at": 9000});
            let me = json!({"barn": {"gold_bar": 5, "ruby": rubies}, "workshop": {"slots": [busy]}});
            automatic(&game(0, me), &catalog, &on).iter().map(|r| format!("{} {}", text(&r.body["item"]), r.body["count"])).collect()
        };
        assert_eq!(sold(0, true), ["gold_bar 5"]);
        assert_eq!(sold(2, true), ["gold_bar 3"], "two of them become rings");
        assert_eq!(sold(2, false), ["gold_bar 5"], "nobody makes rings");
    }

    #[test]
    fn nothing_uses_up_the_bars_for_the_next_pick() {
        let (catalog, on) = (jeweller(), config(|c| (c.mine, c.make_goods) = (true, true)));
        let made = |bars: i64, level: i64| {
            let mine = json!({"next_pick": {"price": 3000, "level": level, "needs": {"gold_bar": 2}}});
            made(&catalog, &on, json!({"barn": {"gold_bar": bars, "ruby": 3}, "workshop": {"slots": [null]}, "mine": mine}))
        };
        assert!(made(2, 5).is_empty());
        assert!(made(2, 9).is_empty(), "nor while the player's level is too low for it");
        assert_eq!(made(3, 5), ["ring 1"]);
    }

    #[test]
    fn swaps_an_order_that_keeps_the_machines_from_better_goods() {
        let (catalog, on) = (jeweller(), config(|c| (c.skip_orders, c.make_goods) = (true, true)));
        let names = |ore: i64| -> Vec<String> {
            let order = json!({"slot": 0, "id": "a", "ready": true, "value": 106, "gold": 300, "items": {"cloth": 2}});
            let me = json!({"barn": {"wheat": 8, "gold_ore": ore, "ruby": 1}, "workshop": {"slots": [null, null]}, "orders": [order]});
            automatic(&game(0, me), &catalog, &on).into_iter().map(|r| format!("{} {}", r.name, text(&r.body["recipe"]))).collect()
        };
        assert_eq!(names(0), ["做 cloth"], "there is nothing better to make");
        // Two pieces of cloth take the machines ten hours, and rings bring 378 gold in that time.
        assert_eq!(names(5), ["换掉亏本的订单（少赚约 86 金币） ", "做 gold_bar", "做 cloth"]);
    }

    #[test]
    fn the_order_that_earns_most_per_minute_comes_first() {
        let on = config(|c| (c.deliver_orders, c.plant_for_orders) = (true, true));
        let order = |slot: i64, gold: i64, items: Value| json!({"slot": slot, "id": slot, "ready": true, "value": 10, "gold": gold, "items": items});
        let two = json!([order(0, 20, json!({"egg": 1})), order(1, 90, json!({"egg": 1}))]);
        let game_with = |barn: Value, orders: Value| game(0, json!({"barn": barn, "orders": orders, "plots": [{"crop": null}, {"crop": "wheat", "left": 2}, {"crop": "wheat", "left": 2}]}));
        assert_eq!(sent(&game_with(json!({"egg": 1}), two), &on), ["deliver 1"], "both are complete, but there is one egg");
        let two = json!([order(0, 40, json!({"tomato": 9})), order(1, 90, json!({"carrot": 3}))]);
        let planted = planting(&game_with(json!({}), two), &catalog(), &on).unwrap();
        assert_eq!(planted[0]["crop"], "carrot", "the only plot goes to the better order");
    }

    #[test]
    fn melts_the_bars_for_the_next_pick_and_buys_it() {
        let on = config(|c| (c.mine, c.make_goods, c.sell_spare) = (true, true, true));
        let me = |barn: Value, slots: Value| {
            json!({"barn": barn, "workshop": {"slots": slots},
                   "mine": {"next_pick": {"price": 265, "level": 5, "needs": {"copper_bar": 5}}}})
        };
        let ore = json!({"copper_ore": 12, "coal": 4, "iron_ore": 9, "wheat": 12});
        assert_eq!(sent(&game(0, me(ore.clone(), json!([null, null]))), &on), ["craft copper_bar x2"], "a better pick pays off within a day");
        let melting = json!([{"recipe": "copper_bar", "ready_at": 9000}, null]);
        assert_eq!(sent(&game(0, me(ore.clone(), melting.clone())), &on), ["craft copper_bar"]);
        let mut almost = ore.clone();
        almost["copper_bar"] = json!(4);
        assert_eq!(sent(&game(0, me(almost, melting)), &on), ["craft bread"], "the fifth bar is in the machine");
        let off = config(|c| c.make_goods = true);
        assert_eq!(sent(&game(0, me(ore, json!([null, null]))), &off), ["craft bread x2"], "only when mining is on");
        let bars = json!({"copper_bar": 5, "stone": 35});
        assert_eq!(sent(&game(90_000, me(bars.clone(), json!([]))), &on), ["sell stone x35", "upgrade_pick"]);
        assert_eq!(sent(&game(20_100, me(bars, json!([]))), &on), ["sell stone x35"], "keeps 20,000 gold");
    }

    #[test]
    fn one_machine_always_bakes_for_the_mine() {
        let mut catalog = catalog();
        catalog["mine_food"] = json!({"bread": 5});
        let made = |bread: i64, food_day: i64, slots: Value, eat: bool| -> Vec<String> {
            let on = config(|c| (c.make_goods, c.mine, c.mine_food) = (true, true, eat));
            let me = json!({"barn": {"wheat": 24, "tomato": 25, "bread": bread}, "mine": {"food_day": food_day, "food_max": 200}, "workshop": {"slots": slots},
                "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "items": {"ketchup": 4}}]});
            let all = automatic(&game(0, me), &catalog, &on);
            all.iter().filter(|r| r.body["action"] == "craft").map(|r| format!("{} x{}", text(&r.body["recipe"]), r.body["count"].as_i64().unwrap_or(1))).collect()
        };
        let free = json!([null, null]);
        assert_eq!(made(0, 0, free.clone(), true), ["bread x1", "ketchup x1"], "bread first, and the order gets the rest");
        assert_eq!(made(0, 0, free.clone(), false), ["ketchup x2"]);
        assert_eq!(made(0, 200, free.clone(), true), ["ketchup x2"], "nothing more can be eaten today");
        assert_eq!(made(10, 150, free, true), ["ketchup x2"], "the bread in the barn is enough for today");
        let oven = json!([{"recipe": "bread", "ready_at": 2000}, null]);
        assert_eq!(made(0, 0, oven, true), ["ketchup x1"], "one machine bakes already");
    }

    #[test]
    fn sells_finds_that_nothing_needs() {
        let mut catalog = catalog();
        let item = |id: &str, kind: &str, base: i64| json!({"id": id, "kind": kind, "base": base, "today": base});
        catalog["items"] = json!([item("amethyst", "ore", 30), item("copper_ore", "ore", 5), item("shell", "sea", 2), item("conch", "sea", 10),
            item("ant", "bug", 8), item("leek", "forage", 7), item("ruby", "ore", 100)]);
        catalog["recipes"].as_array_mut().unwrap().push(json!({"id": "crown", "level": 20, "needs": {"ruby": 1}}));
        let barn = json!({"amethyst": 11, "copper_ore": 22, "shell": 30, "conch": 5, "ant": 6, "leek": 7, "ruby": 2});
        let me = json!({"barn": barn, "dive": {"gears": [{"id": "lamp", "next": {"price": 265, "level": 10, "needs": {"shell": 12}}}]}});
        let sold = |all: bool| -> Vec<String> {
            let on = config(|c| (c.sell_spare, c.mine, c.dive, c.bugs, c.gather) = (true, all, all, all, all));
            automatic(&game(0, me.clone()), &catalog, &on).iter().map(|r| format!("{} {}", text(&r.body["item"]), r.body["count"])).collect()
        };
        assert_eq!(sold(true), ["amethyst 11", "ant 6", "conch 5", "copper_ore 2", "leek 7", "shell 10"], "bars need copper, a lamp needs shells, and a later recipe rubies");
        assert!(sold(false).is_empty(), "the player collected these");
    }

    #[test]
    fn eats_only_bread_that_nobody_ordered() {
        let mut catalog = catalog();
        catalog["mine_food"] = json!({"bread": 5, "cake": 15});
        let farm = |bread: i64, ordered: i64, meals: i64, fen: i64| {
            game(0, json!({"barn": {"bread": bread, "cake": 9}, "mine": {"meals": meals, "meals_max": 10, "fen": fen, "food_max": 200},
                "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "items": {"bread": ordered, "carrot": 9}}]}))
        };
        let count = |farm: Value, on: bool| meals(&farm, &catalog, &config(|c| c.mine_food = on));
        assert_eq!(count(farm(4, 0, 0, 0), true), 4);
        assert_eq!(count(farm(4, 3, 0, 0), true), 1, "the order gets its bread");
        assert_eq!(count(farm(4, 9, 0, 0), true), 0);
        assert_eq!(count(farm(25, 0, 0, 0), true), 10, "ten a day");
        assert_eq!(count(farm(25, 0, 8, 0), true), 2);
        assert_eq!(count(farm(25, 0, 10, 0), true), 0);
        assert_eq!(count(farm(25, 0, 0, 189), true), 2, "more would be wasted");
        assert_eq!(count(farm(25, 0, 0, 0), false), 0, "only when switched on");
        // Since 2026-12-22 the game counts the energy eaten in a day, not the meals.
        let farm = |bread: i64, eaten: i64| game(0, json!({"barn": {"bread": bread}, "mine": {"food": eaten, "food_day": eaten, "fen": 0, "food_max": 200}}));
        assert_eq!(count(farm(25, 30), true), 25);
        assert_eq!(count(farm(25, 190), true), 2);
        assert_eq!(count(farm(25, 200), true), 0);
    }

    #[test]
    fn trains_what_pays_off_soonest_once_nothing_else_is_to_do() {
        let on = config(|c| (c.gym, c.gather) = (true, true));
        let stat = |id: &str, level: i64, price: i64, need: i64| json!({"id": id, "level": level, "max": 20, "price": price, "need": need});
        let me = |stats: Value| json!({"barn": {}, "gym": {"stats": stats}, "dive": {"air": 45, "deep": 3, "daily": 3}});
        let act = |gold: i64, me: Value| -> Vec<String> {
            automatic(&game(gold, me), &catalog(), &on).iter().map(|r| text(&r.body["stat"]).to_owned()).collect()
        };
        let new = json!([stat("arm", 0, 300, 5), stat("stam", 0, 300, 5), stat("lung", 0, 300, 5)]);
        assert_eq!(act(90_000, me(new.clone())), ["lung"]);
        let shallow = |air: i64| json!({"barn": {}, "gym": {"stats": new.clone()}, "dive": {"air": air, "deep": 2, "daily": 3}});
        assert_eq!((act(90_000, shallow(45)), act(90_000, shallow(90))), (vec!["stam".to_owned()], vec!["stam".to_owned()]), "more air helps less where there is less to find");
        assert!(act(90_000, json!({"barn": {}, "gym": {"stats": [stat("lung", 0, 300, 5)]}, "dive": {"air": 90, "deep": 2, "daily": 3}})).is_empty(), "or not at all");
        assert_eq!(act(90_000, me(json!([stat("arm", 0, 300, 5), stat("stam", 0, 300, 5), stat("lung", 3, 900, 5)]))), ["stam"]);
        assert_eq!(act(90_000, me(json!([stat("arm", 0, 300, 5), stat("stam", 0, 300, 6), stat("lung", 20, 0, 5)]))), ["arm"], "one is full, one needs a higher level");
        assert_eq!(act(20_300, me(new.clone())), ["lung"]);
        assert!(act(20_299, me(new.clone())).is_empty(), "it would go below the reserve");
        assert!(act(90_000, me(json!([stat("lung", 9, 5001, 5)]))).is_empty(), "too expensive");
        let mut busy = me(new);
        busy["forage"] = json!({"spawns": [{"kind": "forage", "slot": 1}]});
        assert_eq!(act(90_000, busy), [""], "the rest comes first");
    }

    #[test]
    fn gets_a_treasure_map_opens_it_and_digs() {
        let shop = json!([{"id": "hshard", "cost": 4, "week": 10}, {"id": "treasure_map", "cost": 15, "week": 1}]);
        let stall = json!([{"id": "hshard", "any": 3}, {"id": "boss_bait", "need": {"ev_lake": 5}}, {"id": "treasure_map", "need": {"ev_dig": 5}}]);
        let catalog = json!({"wild": {"level": 5, "token": "rift_mark", "shop": shop}, "swap": {"list": stall}});
        let steps = |on: bool, level: i64, bought: i64, items: Value, cross: Value| {
            let me = json!({"level": level, "items": items, "wild": {"buys": {"treasure_map": bought}}, "dig_x": cross});
            let config: Config = serde_json::from_value(json!({"maps": on})).unwrap();
            automatic(&json!({"me": me}), &catalog, &config).into_iter().map(|request| request.body).collect::<Vec<_>>()
        };
        let next = |level: i64, bought: i64, items: Value, cross: Value| steps(true, level, bought, items, cross);
        let (rich, none) = (json!({"rift_mark": 15, "ev_dig": 5}), Value::Null);
        let (marks, coins) = (json!({"action": "wild_shop", "id": "treasure_map"}), json!({"action": "swap", "id": "treasure_map", "count": 1}));
        assert_eq!(next(5, 0, rich.clone(), none.clone()), [marks], "that shop has only one a week, so it comes first");
        assert_eq!(next(5, 1, rich.clone(), none.clone()), [coins.clone()]);
        assert_eq!(next(4, 0, rich.clone(), none.clone()), [coins], "the rift opens at level 5");
        assert!(next(5, 0, json!({"rift_mark": 14, "ev_dig": 4}), none.clone()).is_empty());
        assert_eq!(next(5, 0, json!({"rift_mark": 15, "treasure_map": 1}), none.clone()), [json!({"action": "map_open"})], "one after the other");
        assert_eq!(next(5, 0, json!({"rift_mark": 15, "treasure_map": 1}), json!(0)), [json!({"action": "map_dig"})], "0 is a place, too");
        assert!(steps(false, 5, 0, rich.clone(), json!(0)).is_empty(), "only while the switch is on");
        let config: Config = serde_json::from_value(json!({"maps": true})).unwrap();
        assert!(automatic(&json!({"me": {"level": 9, "items": rich}}), &json!({}), &config).is_empty(), "an older game");
    }

    #[test]
    fn saves_pirate_coins_for_the_pet_that_finds_more_ore() {
        let stall = json!([{"id": "treasure_map", "need": {"ev_dig": 5}}, {"id": "gold_mole", "kind": "pet", "need": {"ev_dig": 20}}]);
        let shop = json!([{"id": "treasure_map", "cost": 15, "week": 1}]);
        let catalog = json!({"wild": {"level": 5, "token": "rift_mark", "shop": shop}, "swap": {"list": stall}});
        let next = |off: &str, coins: i64, marks: i64, mole: i64| {
            let me = json!({"level": 9, "items": {"ev_dig": coins, "rift_mark": marks}, "pets": [{"id": "gold_mole", "level": mole}]});
            let on = |switch: &str| switch != off;
            let config: Config = serde_json::from_value(json!({"maps": true, "mine": on("mine"), "pets": on("pets")})).unwrap();
            automatic(&json!({"me": me}), &catalog, &config).into_iter().map(|request| request.body).collect::<Vec<_>>()
        };
        let trade = |id: &str| json!({"action": "swap", "id": id, "count": 1});
        assert!(next("", 19, 0, 0).is_empty(), "the coins of four maps bring more as this pet");
        assert_eq!(next("", 20, 0, 0), [trade("gold_mole")]);
        assert_eq!(next("", 5, 0, 1), [trade("treasure_map")], "the farm has it");
        assert_eq!(next("mine", 5, 0, 0), [trade("treasure_map")], "nobody digs");
        assert_eq!(next("pets", 5, 0, 0), [trade("treasure_map")], "it would not come along");
        assert_eq!(next("", 19, 15, 0), [json!({"action": "wild_shop", "id": "treasure_map"})], "marks buy no pets");
    }

    /// Geese bring 110 gold a day, raptors 148, or 224 with omelets.
    fn ranch_catalog() -> Value {
        let item = |id: &str, kind: &str, base: i64| json!({"id": id, "kind": kind, "base": base, "today": base});
        json!({"feed_price": 1, "crops": [{"id": "wheat", "seed": 1, "minutes": 10, "yield": 2, "level": 1}, {"id": "potato", "seed": 2, "minutes": 40, "yield": 3, "level": 4}],
            "ranch": {"breed_cost": 0.2, "baby_refund": 0.2, "breed_rest_days": 3, "grow_meals": 3, "star_yield": {"1": 1.0, "2": 1.25, "3": 1.6},
                      "rare_of": {"goose": "gold_egg", "raptor": "gold_egg", "worm": "pudding"}},
            "items": [item("wheat", "crop", 1), item("potato", "crop", 1), item("bread", "goods", 10), item("down", "product", 24), item("soil", "product", 12),
                      item("raptor_egg", "product", 40), item("omelet", "goods", 145), item("gold_egg", "product", 150), item("pudding", "goods", 900)],
            "recipes": [{"id": "bread", "name": "面包", "level": 3, "minutes": 20.0, "needs": {"wheat": 6}},
                        {"id": "omelet", "name": "鸟蛋饼", "level": 9, "minutes": 120.0, "needs": {"raptor_egg": 2, "potato": 3}},
                        {"id": "pudding", "name": "布丁", "level": 1, "minutes": 120.0, "needs": {"gold_egg": 1, "down": 1}}],
            "animals": [{"id": "goose", "price": 100, "hours": 5, "product": "down", "count": 1, "feed": 1, "level": 5},
                        {"id": "worm", "price": 27, "hours": 2, "product": "soil", "count": 1, "feed": 1, "level": 2},
                        {"id": "raptor", "price": 300, "hours": 6, "product": "raptor_egg", "count": 1, "feed": 3, "level": 9}]})
    }

    fn swaps(level: i64, gold: i64, me: Value, change: fn(&mut Config)) -> Vec<String> {
        let on = config(|c| { (c.swap_animals, c.make_goods) = (true, true); change(c) });
        let mut game = game(gold, me);
        game["me"]["level"] = json!(level);
        let ranch = |r: &Request| ["sell_animal", "buy_animal", "nursery_move", "feed"].contains(&text(&r.body["action"]));
        let all = automatic(&game, &ranch_catalog(), &on);
        all.iter().filter(|r| ranch(r)).map(|r| {
            let what = ["pen", "animal", "i"].iter().map(|k| &r.body[*k]).find(|v| !v.is_null()).cloned().unwrap_or_default();
            format!("{} {}", text(&r.body["action"]), what.to_string().trim_matches('"'))
        }).collect()
    }

    fn beast(animal: &str, sex: &str) -> Value {
        json!({"animal": animal, "sex": sex, "fed_at": null, "patted": true, "treated": true, "love": 0})
    }

    #[test]
    fn swaps_an_animal_for_a_much_better_one_right_after_it_was_collected() {
        let me = |pens: Value| json!({"barn": {}, "pens": pens});
        let (goose, worm, raptor) = (beast("goose", "f"), beast("worm", "f"), beast("raptor", "f"));
        assert_eq!(swaps(10, 90_000, me(json!([worm, goose])), |_| ()), ["sell_animal 1", "buy_animal raptor"], "the worst one goes, one at a time");
        assert_eq!(swaps(10, 90_000, me(json!([goose])), |c| c.tend_animals = true), ["sell_animal 0", "buy_animal raptor", "feed all"]);
        assert!(swaps(8, 90_000, me(json!([goose])), |_| ()).is_empty(), "the worm brings only a little more");
        assert!(swaps(10, 90_000, me(json!([goose])), |c| c.make_goods = false).is_empty(), "without omelets it takes over four days");
        assert!(swaps(10, 90_000, me(json!([raptor, raptor, goose])), |_| ()).is_empty(), "two of a kind are enough");
        let mut busy = goose.clone();
        (busy["fed_at"], busy["ready_at"]) = (json!(900), json!(5000));
        assert!(swaps(10, 90_000, me(json!([busy])), |_| ()).is_empty(), "what it is making would be lost");
        assert_eq!(swaps(10, 20_250, me(json!([goose])), |_| ()).len(), 2, "the old one brings 50 back");
        assert!(swaps(10, 20_249, me(json!([goose])), |_| ()).is_empty(), "it would go below the reserve");
        assert!(swaps(10, 90_000, me(json!([goose])), |c| c.swap_animals = false).is_empty());
    }

    #[test]
    fn plants_what_the_goods_from_the_animals_need() {
        let mut catalog = ranch_catalog();
        catalog["crops"] = json!([{"id": "wheat", "seed": 1, "minutes": 10, "yield": 2, "level": 1},
                                  {"id": "potato", "seed": 3, "minutes": 45, "yield": 4, "level": 2}]);
        let plant_for = |pen: Value, potatoes: i64, eggs: i64, goods: bool| -> Vec<String> {
            let on = config(|c| { c.crop = "wheat".into(); c.plant_for_orders = true; c.make_goods = goods; });
            let mut game = game(0, json!({"plots": vec![json!({"crop": null}); 6], "pens": [pen], "barn": {"potato": potatoes, "raptor_egg": eggs}}));
            game["me"]["level"] = json!(10);
            let all = planting(&game, &catalog, &on).unwrap();
            all.iter().map(|b| format!("{} {}", b["plot"], text(&b["crop"]))).collect()
        };
        let plant = |potatoes: i64, eggs: i64, pen: &str, goods: bool| plant_for(beast(pen, "f"), potatoes, eggs, goods);
        let wheat = "\"all\" wheat";
        assert_eq!(plant(0, 0, "raptor", true), ["0 potato", "1 potato", wheat], "four eggs a day make two omelets of three potatoes");
        assert_eq!(plant(0, 4, "raptor", true), ["0 potato", "1 potato", "2 potato", wheat], "the eggs in the barn wait for them too");
        assert_eq!(plant(6, 0, "raptor", true), [wheat]);
        assert_eq!(plant(0, 0, "goose", true), [wheat], "its down is sold as it is");
        assert_eq!(plant(0, 0, "raptor", false), [wheat]);
        let mut starred = beast("raptor", "f");
        starred["star"] = json!(3);
        assert_eq!(plant_for(starred, 0, 0, true), ["0 potato", "1 potato", "2 potato", wheat], "with three stars it gives six eggs a day");
    }

    #[test]
    fn counts_what_the_nature_of_an_animal_changes() {
        let me = |nature: &str| {
            let mut goose = beast("goose", "f");
            goose["trait"] = json!(nature);
            json!({"barn": {}, "pens": [goose]})
        };
        let gold_a_day = |nature: &str, goods: i64| {
            let mut catalog = ranch_catalog();
            catalog["animals"][0]["count"] = json!(goods);
            (Worth::new(&me(nature), &catalog, &config(|_| ())).animal_for_life(&me(nature)["pens"][0]) * 1440.0).round()
        };
        let natures = ["", "frail", "glutton", "frugal", "diligent", "lazy", "hasty"];
        assert_eq!(natures.map(|n| gold_a_day(n, 1)), [110.0, 145.0, 128.0, 115.0, 127.0, 94.0, 143.0]);
        assert_eq!(["", "hasty"].map(|n| gold_a_day(n, 2)), [225.0, 233.0], "only one that gives several goods at once gives fewer");
        assert_eq!(swaps(10, 90_000, me("lazy"), |c| c.make_goods = false), ["sell_animal 0", "buy_animal worm"], "38 more a day");
        assert_eq!(swaps(10, 90_000, me("shy"), |_| ()).len(), 2);
        assert_eq!(swaps(9, 90_000, me("frail"), |_| ()), ["sell_animal 0", "buy_animal raptor"], "79 more a day for 250");
    }

    #[test]
    fn never_swaps_an_animal_it_has_just_bought() {
        let mut catalog = ranch_catalog();
        // Down is dear today, but only today.
        catalog["items"].as_array_mut().unwrap().iter_mut().find(|i| i["id"] == "down").unwrap()["today"] = json!(60);
        let on = config(|c| (c.buy_animals, c.swap_animals, c.make_goods) = (true, true, true));
        let mut pens = vec![Value::Null; 5];
        let mut bought = Vec::new();
        for _ in 0..12 {
            let mut game = game(90_000, json!({"barn": {}, "pens": pens}));
            game["me"]["level"] = json!(10);
            for request in automatic(&game, &catalog, &on) {
                assert_ne!(request.body["action"], "sell_animal", "after {bought:?}");
                if request.body["action"] == "buy_animal" {
                    let free = pens.iter().position(Value::is_null).unwrap();
                    pens[free] = beast(text(&request.body["animal"]), "f");
                    bought.push(text(&request.body["animal"]).to_owned());
                }
            }
        }
        assert_eq!(bought, ["raptor", "raptor", "worm", "worm", "goose"], "the best earner first, at most two of a kind");
    }

    #[test]
    fn keeps_animals_that_are_needed() {
        let goose = beast("goose", "f");
        let order = |down: i64, item: &str| json!({"barn": {"down": down}, "pens": [goose],
            "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "items": {item: 2}}]});
        assert!(swaps(10, 90_000, order(1, "down"), |_| ()).is_empty(), "an order still waits for its down");
        assert_eq!(swaps(10, 90_000, order(2, "down"), |_| ()).len(), 2);
        assert!(swaps(10, 90_000, order(1, "pudding"), |_| ()).is_empty(), "the order needs something made of it");
        let mut baby = goose.clone();
        baby["baby"] = json!(true);
        assert!(swaps(10, 90_000, json!({"barn": {}, "pens": [baby]}), |_| ()).is_empty());
    }

    #[test]
    fn replaces_old_animals_before_they_die() {
        let mut old = beast("raptor", "f");
        old["old"] = json!(true);
        let me = |old: &Value| json!({"barn": {}, "pens": [old, beast("raptor", "m")]});
        assert_eq!(swaps(10, 90_000, me(&old), |_| ()), ["sell_animal 0", "buy_animal raptor"], "half of its price comes back");
        old["bred"] = json!(true);
        assert_eq!(swaps(10, 20_240, me(&old), |_| ()).len(), 2);
        assert!(swaps(10, 20_239, me(&old), |_| ()).is_empty(), "only a fifth for one that had young");
    }

    #[test]
    fn young_animals_take_the_place_of_worse_ones() {
        let me = |star: i64, hatch: i64| json!({"barn": {}, "pens": [beast("goose", "f")], "nursery": [{"kind": "goose", "star": star, "hatch_at": hatch}]});
        assert_eq!(swaps(8, 90_000, me(2, 900), |_| ()), ["sell_animal 0", "nursery_move 0"]);
        assert!(swaps(8, 90_000, me(1, 900), |_| ()).is_empty(), "it is no better");
        assert!(swaps(8, 90_000, me(2, 2000), |_| ()).is_empty(), "not born yet");
    }

    /// An animal between two harvests, so it stays for now.
    fn busy(animal: &str, sex: &str, star: i64) -> Value {
        json!({"animal": animal, "sex": sex, "star": star, "fed_at": 900, "ready_at": 5000, "patted": true, "treated": true, "love": 0})
    }

    /// All that happens in the pens, the nursery and with rare products.
    fn ranch(level: i64, gold: i64, me: Value, change: fn(&mut Config)) -> Vec<String> {
        let on = config(|c| { (c.swap_animals, c.breed) = (true, true); change(c) });
        let mut game = game(gold, me);
        game["me"]["level"] = json!(level);
        let known = ["sell_animal", "buy_animal", "nursery_move", "nursery_sell", "breed", "sell", "craft"];
        let all = automatic(&game, &ranch_catalog(), &on);
        all.iter().filter(|r| known.contains(&text(&r.body["action"]))).map(|r| {
            let parts = ["action", "pen", "animal", "sex", "i", "a", "b", "boost", "item", "recipe", "count"].iter().map(|k| &r.body[*k]);
            parts.filter(|v| !v.is_null()).map(|v| v.to_string().replace('"', "")).collect::<Vec<_>>().join(" ")
        }).collect()
    }

    #[test]
    fn a_pair_gives_way_to_better_animals_unless_it_has_stars() {
        let pair = |star: i64| {
            let mut goose = beast("goose", "f");
            goose["star"] = json!(star);
            json!({"barn": {}, "pens": [goose, beast("goose", "m")], "nursery": [{"kind": "goose", "hatch_at": 2000}]})
        };
        assert_eq!(ranch(10, 90_000, pair(1), |c| c.make_goods = true), ["sell_animal 0", "buy_animal raptor f"], "geese can be bought again");
        assert!(ranch(10, 90_000, pair(2), |c| c.make_goods = true).is_empty(), "stars cannot be bought");
        let mut alone = pair(1);
        alone["nursery"] = json!([]);
        assert_eq!(ranch(10, 90_000, alone, |c| c.make_goods = true).len(), 2, "no young ones with an animal that has just left");
        assert_eq!(ranch(10, 90_000, pair(2), |c| (c.make_goods, c.breed) = (true, false))[0], "sell_animal 1", "without young ones each animal counts for itself");
    }

    #[test]
    fn a_better_young_one_takes_the_place_of_its_parent() {
        let me = |star: i64, sex: &str, father: i64| {
            let mut male = beast("goose", "m");
            male["star"] = json!(father);
            json!({"barn": {}, "pens": [beast("goose", "f"), male], "nursery": [{"kind": "goose", "star": star, "sex": sex, "hatch_at": 900}]})
        };
        assert_eq!(ranch(8, 90_000, me(2, "f", 1), |_| ()), ["sell_animal 0", "nursery_move 0"]);
        assert_eq!(ranch(8, 90_000, me(2, "m", 1), |_| ()), ["sell_animal 1", "nursery_move 0"], "so they stay a pair");
        assert_eq!(ranch(8, 90_000, me(2, "f", 2), |_| ()), ["sell_animal 0", "nursery_move 0"], "then both parents have two stars");
        assert!(ranch(8, 90_000, me(2, "m", 2), |_| ()).is_empty(), "two males have no young");
        let third = json!({"barn": {}, "pens": [busy("goose", "f", 1), busy("goose", "m", 1), beast("worm", "f")],
                           "nursery": [{"kind": "goose", "star": 3, "sex": "f", "hatch_at": 900}]});
        assert!(ranch(8, 90_000, third, |_| ()).is_empty(), "at most two of a kind, so it waits for the goose");
        let slow = json!({"barn": {}, "pens": [beast("worm", "f")], "nursery": [{"kind": "raptor", "star": 2, "sex": "f", "trait": "lazy", "hatch_at": 900}]});
        assert!(ranch(8, 90_000, slow, |_| ()).is_empty(), "27 more a day do not make up for three harvests in four days");
    }

    #[test]
    fn a_young_animal_costs_three_harvests() {
        let me = json!({"barn": {}, "pens": []});
        let cost = |nature: &str, star: i64| {
            let (catalog, config) = (ranch_catalog(), config(|_| ()));
            Worth::new(&me, &catalog, &config).growing_up(&json!({"kind": "raptor", "trait": nature, "star": star}))
        };
        assert_eq!([cost("", 1), cost("", 2), cost("precocious", 1), cost("glutton", 1)], [120.0, 150.0, 80.0, 144.0]);
    }

    #[test]
    fn young_ones_that_help_nowhere_are_given_away() {
        let me = |young: Value, pens: Value| json!({"barn": {}, "pens": pens, "nursery": [young]});
        let young = |star: i64, nature: &str| json!({"kind": "goose", "star": star, "sex": "f", "trait": nature, "hatch_at": 900});
        let geese = |star: i64| json!([busy("goose", "f", star), busy("goose", "m", star)]);
        assert_eq!(ranch(8, 90_000, me(young(1, ""), geese(1)), |_| ()), ["nursery_sell 0"], "for what the pairing cost");
        assert!(ranch(8, 90_000, me(young(1, ""), geese(1)), |c| c.swap_animals = false).is_empty(), "then it waits for an empty pen");
        assert!(ranch(8, 90_000, me(young(2, ""), geese(1)), |_| ()).is_empty(), "its mother gives her down first");
        assert!(ranch(8, 90_000, me(young(1, "frail"), geese(1)), |_| ()).is_empty(), "it gives more as well");
        assert!(ranch(8, 90_000, me(young(2, ""), geese(2)), |_| ()).is_empty(), "it follows its parents when they are old");
        let mut ordered = me(young(1, "frail"), json!([beast("goose", "f"), beast("goose", "m")]));
        ordered["orders"] = json!([{"slot": 0, "id": "a", "ready": true, "value": 9, "items": {"down": 2}}]);
        assert!(ranch(8, 90_000, ordered, |_| ()).is_empty(), "after the order");
        let unborn = json!({"kind": "goose", "hatch_at": 2000});
        assert!(ranch(8, 90_000, me(unborn, geese(1)), |_| ()).is_empty());
    }

    #[test]
    fn a_rare_product_makes_sure_of_one_more_star() {
        let me = |eggs: i64, pens: &[Value], nursery: Value| json!({"barn": {"gold_egg": eggs}, "pens": pens, "nursery": nursery});
        let raptors = |star: i64| vec![busy("raptor", "f", star), busy("raptor", "m", star)];
        let geese = vec![busy("goose", "f", 1), busy("goose", "m", 1)];
        assert_eq!(ranch(10, 90_000, me(1, &raptors(1), json!([])), |_| ()), ["breed 0 1 true"]);
        assert_eq!(ranch(10, 90_000, me(0, &raptors(1), json!([])), |_| ()), ["breed 0 1 false"], "with luck it has one anyway");
        assert_eq!(ranch(10, 90_000, me(1, &raptors(3), json!([])), |_| ()), ["breed 0 1 false"], "there is no fourth star");
        let unborn = json!([{"kind": "raptor", "hatch_at": 2000}]);
        assert_eq!(ranch(10, 90_000, me(1, &raptors(1), unborn.clone()), |_| ()), ["breed 0 1 true"], "a sure star does not wait");
        assert!(ranch(10, 90_000, me(0, &raptors(1), unborn), |_| ()).is_empty());
        let heirs = json!([{"kind": "raptor", "star": 2, "sex": "f", "hatch_at": 900}, {"kind": "raptor", "hatch_at": 2000}]);
        assert!(ranch(10, 90_000, me(1, &raptors(2), heirs), |_| ()).is_empty(), "two that wait are enough for two parents");
        let all = [geese, raptors(1)].concat();
        assert_eq!(ranch(10, 90_000, me(1, &all, json!([])), |_| ()), ["breed 2 3 true"], "raptors gain more from a star");
        assert_eq!(ranch(10, 90_000, me(2, &all, json!([])), |_| ()), ["breed 2 3 true", "breed 0 1 true"]);
        assert!(ranch(10, 20_059, me(1, &raptors(1), json!([])), |_| ()).is_empty(), "keeps 20,000 gold");
        let dear = json!({"barn": {"pudding": 1}, "pens": [busy("worm", "f", 1), busy("worm", "m", 1)]});
        assert_eq!(ranch(10, 90_000, dear, |_| ()), ["breed 0 1 false"], "a pudding is worth more than a star");
        let mut tired = raptors(1);
        tired[1]["rest_until"] = json!(5000);
        assert!(ranch(10, 90_000, me(1, &tired, json!([])), |_| ()).is_empty());
    }

    #[test]
    fn rare_products_wait_for_the_pairs() {
        let tired = |animal: &str, sex: &str| {
            let mut one = busy(animal, sex, 1);
            one["rest_until"] = json!(5000);
            one
        };
        let me = |eggs: i64| json!({"barn": {"gold_egg": eggs, "down": 1}, "workshop": {"slots": [null]},
            "pens": [tired("raptor", "f"), tired("raptor", "m"), tired("goose", "f"), tired("goose", "m")]});
        assert!(ranch(10, 0, me(2), |c| c.make_goods = true).is_empty(), "a star is worth more than a pudding");
        assert_eq!(ranch(10, 0, me(3), |c| c.make_goods = true), ["craft pudding"]);
        assert_eq!(ranch(10, 0, me(2), |c| (c.make_goods, c.breed) = (true, false)), ["craft pudding"]);
        assert_eq!(ranch(10, 0, me(5), |c| c.sell_spare = true), ["sell gold_egg 3"]);
        assert_eq!(ranch(10, 0, me(5), |c| (c.sell_spare, c.breed) = (true, false)), ["sell gold_egg 4"]);
    }

    #[test]
    fn the_pair_with_the_best_outlook_has_the_young() {
        let quick = |sex: &str, star: i64| {
            let mut goose = busy("goose", sex, star);
            goose["trait"] = json!("prolific");
            goose
        };
        let me = |raptor: i64, geese: [Value; 2], nursery: Value| {
            let pens = [vec![busy("raptor", "f", raptor), busy("raptor", "m", raptor)], geese.to_vec()].concat();
            json!({"barn": {}, "pens": pens, "nursery": nursery})
        };
        let geese = || [quick("f", 1), quick("m", 1)];
        assert_eq!(ranch(10, 90_000, me(1, geese(), json!([])), |_| ()), ["breed 2 3 false"], "they rest one day instead of three");
        let mut tired = geese();
        tired[0]["rest_until"] = json!(5000);
        assert!(ranch(10, 90_000, me(1, tired, json!([])), |_| ()).is_empty(), "the raptors stay ready for a gold egg");
        assert_eq!(ranch(10, 90_000, me(2, geese(), json!([])), |_| ()), ["breed 0 1 false"], "nobody sells raptors with two stars");
        let heir = json!([{"kind": "raptor", "star": 2, "sex": "f", "hatch_at": 900}]);
        assert_eq!(ranch(10, 90_000, me(2, geese(), heir), |_| ()), ["breed 2 3 false"], "one of them waits already");
    }

    #[test]
    fn a_free_pen_goes_to_the_best_animal() {
        let me = |young: &str, star: i64| json!({"barn": {}, "pens": [busy("raptor", "f", 1), null],
            "nursery": [{"kind": young, "star": star, "sex": "m", "hatch_at": 900}]});
        let buys = |c: &mut Config| (c.buy_animals, c.make_goods) = (true, true);
        assert_eq!(ranch(10, 90_000, me("goose", 1), buys), ["buy_animal raptor m"], "a mate for the first one");
        assert_eq!(ranch(10, 90_000, me("raptor", 2), buys), ["nursery_move 0"]);
        assert_eq!(ranch(10, 20_000, me("goose", 1), buys), ["nursery_move 0"], "nothing else is to be had");
        assert_eq!(ranch(10, 90_000, me("goose", 1), |_| ()), ["nursery_move 0"]);
        let worm = json!({"barn": {}, "pens": [null], "nursery": [{"kind": "worm", "star": 1, "sex": "m", "hatch_at": 900}]});
        assert_eq!(ranch(8, 90_000, worm, buys), ["buy_animal worm f"], "a grown one costs less than three harvests");
    }

    #[test]
    fn gives_every_animal_one_treat_a_day_until_it_is_fond_enough() {
        let on = config(|c| c.treats = true);
        let mut catalog = catalog();
        catalog["love"] = json!({"max": 100, "pat": 10, "treat": 20});
        catalog["supplies"] = json!([{"id": "treat", "price": 8, "pack": 5, "level": 3}]);
        let pet = |love: i64, patted: bool| json!({"animal": "hen", "sex": "f", "fed_at": 1, "patted": patted, "treated": false, "love": love});
        let act = |gold: i64, level: i64, treats: i64, pens: Value| -> Vec<String> {
            let mut game = game(gold, json!({"barn": {}, "pens": pens, "items": {"treat": treats}}));
            game["me"]["level"] = json!(level);
            let all = automatic(&game, &catalog, &on);
            all.iter().map(|r| format!("{} {}", text(&r.body["action"]), if r.body["pen"].is_null() { &r.body["count"] } else { &r.body["pen"] })).collect()
        };
        assert_eq!(act(90_000, 5, 0, json!([pet(20, true), null, pet(80, true)])), ["buy_supply 5", "treat 0", "treat 2"]);
        assert_eq!(act(90_000, 5, 2, json!([pet(20, true), pet(80, true)])), ["treat 0", "treat 1"], "there are enough");
        assert!(act(90_000, 5, 2, json!([pet(81, true), pet(71, false)])).is_empty(), "a pat a day is enough for the rest");
        let (mut fed, mut old) = (pet(20, true), pet(20, true));
        (fed["treated"], old["old"]) = (json!(true), json!(true));
        assert!(act(90_000, 5, 2, json!([fed, old])).is_empty(), "one a day, and none for an animal that dies soon");
        let six = json!([pet(1, true), pet(1, true), pet(1, true), pet(1, true), pet(1, true), pet(1, true)]);
        assert_eq!(act(90_000, 5, 0, six)[0], "buy_supply 10", "whole packs");
        assert_eq!(act(20_040, 5, 0, json!([pet(20, true)])), ["buy_supply 5", "treat 0"]);
        assert!(act(20_039, 5, 0, json!([pet(20, true)])).is_empty(), "it would go below the reserve");
        assert_eq!(act(20_039, 5, 1, json!([pet(20, true), pet(30, true)])), ["treat 0"], "what is there is used");
        assert!(act(90_000, 2, 0, json!([pet(20, true)])).is_empty(), "the shop has none for this level");
    }

    #[test]
    fn breeds_one_pair_and_finds_room_for_the_baby() {
        let on = config(|c| c.breed = true);
        let pet = |animal: &str, sex: &str| json!({"animal": animal, "sex": sex, "fed_at": 1, "patted": true});
        let me = |pens: Value, nursery: Value| json!({"barn": {}, "pens": pens, "nursery": nursery});
        let act = |gold: i64, pens: Value, nursery: Value| sent(&game(gold, me(pens, nursery)), &on);
        let (hen, cock, worm) = (pet("hen", "f"), pet("hen", "m"), pet("worm", "f"));
        assert_eq!(act(90_000, json!([hen, worm, null]), json!([])), ["buy_animal worm"], "a mate for the best earner");
        let bought = &automatic(&game(90_000, me(json!([worm, null]), json!([]))), &catalog(), &on)[0].body;
        assert_eq!(bought["sex"], "m");
        assert!(act(90_000, json!([hen, worm]), json!([])).is_empty(), "no room for a mate");
        assert_eq!(act(90_000, json!([hen, cock]), json!([])), ["breed"]);
        assert!(act(20_000, json!([hen, cock]), json!([])).is_empty(), "keeps 20,000 gold");
        let baby = |hatch_at: i64| json!([{"kind": "hen", "hatch_at": hatch_at}]);
        assert!(act(90_000, json!([hen, cock]), baby(5000)).is_empty(), "one baby at a time");
        assert_eq!(act(90_000, json!([hen, cock, null]), baby(900)), ["nursery_move"]);
        assert!(act(90_000, json!([hen, cock]), baby(900)).is_empty(), "waits for an empty pen");
        let mut resting = cock.clone();
        resting["rest_until"] = json!(5000);
        assert!(act(90_000, json!([hen, resting, null]), json!([])).is_empty(), "has a mate already");
    }

    #[test]
    fn keeps_animals_within_the_gold_limit() {
        let on = config(|c| (c.tend_animals, c.buy_animals) = (true, true));
        let me = |pens: Value, feed: i64| json!({"barn": {"feed": feed}, "pens": pens, "next_pen": {"price": 67, "level": 2}});
        assert_eq!(sent(&game(90_000, me(json!([null, null]), 0)), &on), ["buy_animal worm"]);
        assert!(sent(&game(20_010, me(json!([null, null]), 0)), &on).is_empty(), "keeps 20,000 gold");
        let worm = json!({"animal": "worm", "fed_at": null, "patted": false});
        assert_eq!(sent(&game(90_000, me(json!([worm, null]), 0)), &on), ["buy_feed x10", "feed", "pat", "buy_animal worm"]);
        assert_eq!(sent(&game(90_000, me(json!([worm, worm, null]), 0)), &on), ["buy_feed x10", "feed", "pat", "buy_animal hen"], "two of a kind are enough");
        let busy = json!({"animal": "worm", "fed_at": 900, "ready_at": 8000, "patted": true});
        assert_eq!(sent(&game(90_000, me(json!([busy]), 5)), &on), ["buy_pen"]);
        let done = json!({"animal": "worm", "fed_at": 900, "ready_at": 990, "patted": true});
        assert_eq!(sent(&game(0, me(json!([done]), 5)), &on), ["collect"]);
    }

    #[test]
    fn fills_a_crate_for_the_daily_task_before_anything_else() {
        let on = config(|c| (c.deliver_orders, c.plant_for_orders, c.tasks) = (true, true, true));
        let farm = |wheat: i64, day_end: i64, gold: i64| {
            let mut game = game(0, json!({"barn": {"wheat": wheat}, "plots": vec![json!({"crop": null}); 4],
                "orders": [{"slot": 0, "id": "a", "ready": true, "value": 9, "gold": 90, "items": {"wheat": 30}}],
                "tasks": {"gold": gold, "bonus": false, "bonus_gold": 0, "list": [{"id": "ship", "need": 1, "have": 0, "done": false}]},
                "ship": {"here": true, "leave_at": 90_000, "crates": [
                    {"item": "melon", "n": 1, "gold": 900, "done": false}, {"item": "wheat", "n": 40, "gold": 1, "done": false}]}}));
            game["day_end"] = json!(day_end);
            game
        };
        assert_eq!(sent(&farm(40, 50_000, 200), &on), ["ship_load 1"], "the order waits for the next harvest");
        assert!(sent(&farm(38, 50_000, 200), &on).is_empty(), "the order must not take the wheat");
        assert_eq!(sent(&farm(38, 1100, 200), &on), ["deliver a"], "too late for today");
        assert_eq!(sent(&farm(38, 50_000, 0), &on), ["deliver a"], "the reward does not pay for the wheat");
        let mut done = farm(38, 50_000, 200);
        done["me"]["tasks"]["list"][0]["have"] = json!(1);
        assert_eq!(sent(&done, &on), ["deliver a"]);
        let off = config(|c| c.deliver_orders = true);
        assert_eq!(sent(&farm(38, 50_000, 200), &off), ["deliver a"]);
    }

    #[test]
    fn grows_what_the_crate_for_the_daily_task_misses() {
        let on = config(|c| (c.plant_for_orders, c.tasks) = (true, true));
        let mut game = game(0, json!({"barn": {"carrot": 6}, "plots": vec![json!({"crop": null}); 4],
            "tasks": {"gold": 200, "bonus": true, "list": [{"id": "ship", "need": 1, "have": 0, "done": false}]},
            "ship": {"here": true, "leave_at": 90_000, "crates": [{"item": "carrot", "n": 9, "gold": 1, "done": false}]}}));
        game["day_end"] = json!(50_000);
        assert_eq!(planted(&game, &on), ["0 carrot", "all wheat"]);
        assert_eq!(planted(&game, &config(|c| c.plant_for_orders = true)), ["all wheat"], "it loses gold without the task");
    }

    #[test]
    fn fishes_where_the_bounties_are() {
        let fish = |id: &str, season: Value, when: Value| json!({"id": id, "season": season, "when": when});
        let spots = json!([
            {"id": "pond", "level": 1, "fish": [fish("pond:a", Value::Null, Value::Null), fish("pond:b", json!("summer"), Value::Null)]},
            {"id": "river", "level": 3, "fish": [fish("river:a", Value::Null, json!("night")), fish("river:b", Value::Null, json!("rain"))]},
            {"id": "lake", "level": 8, "fish": []}]);
        let bounty = |kind: &str, spot: &str, fish: &str, gold: i64, done: bool| {
            json!({"kind": kind, "spot": spot, "fish": fish, "gold": gold, "done": done})
        };
        let game = |bounties: Value| json!({"fish_env": {"time": "day", "rain": true},
            "me": {"level": 5, "season": {"id": "spring"}, "fishing": {"bounty": bounties}}});
        let spot = |bounties: Value| fishing_spot(&game(bounties), &spots).map(|(id, bounty)| format!("{id} {bounty}"));
        assert_eq!(spot(json!([])).unwrap(), "river false", "the best one that is open");
        assert_eq!(spot(json!([bounty("fish", "pond", "pond:a", 75, false)])).unwrap(), "pond true");
        assert_eq!(spot(json!([bounty("fish", "pond", "pond:a", 75, true)])).unwrap(), "river false");
        assert_eq!(spot(json!([bounty("count", "lake", "", 300, false)])).unwrap(), "river false", "not open yet");
        assert_eq!(spot(json!([bounty("kg", "pond", "pond:b", 75, false)])).unwrap(), "river false", "not in this season");
        let both = json!([bounty("fish", "river", "river:a", 300, false), bounty("count", "pond", "", 90, false)]);
        assert_eq!(spot(both).unwrap(), "pond true", "that river fish comes at night");
        let both = json!([bounty("fish", "river", "river:b", 100, false), bounty("count", "pond", "", 90, false)]);
        assert_eq!(spot(both).unwrap(), "pond true", "any fish counts there");
        let both = json!([bounty("fish", "river", "river:b", 100, false), bounty("fish", "pond", "pond:a", 90, false)]);
        assert_eq!(spot(both).unwrap(), "river true", "it rains, and this one pays more");
        assert_eq!(fishing_spot(&json!({"me": {"level": 0}}), &spots), None);
    }

    #[test]
    fn collects_the_heroes_that_bring_most_gold() {
        let catalog = json!({"hero": {"unlock": 3, "up": [3, 5], "max_lv": 3, "cap": 0.2,
            "role": {"annie": "mage", "bard": "sup", "darius": "fighter", "garen": "fighter", "sona": "sup"},
            "roles": {"mage": {"perk": "soil"}, "sup": {"perk": "trade"}, "fighter": {"perk": "harvest"}},
            "per_lv": 0.005, "milestones": [{"need": 1}, {"need": 3}]}});
        // Only orders earn anything here, which supporters make better: 10 gold a day.
        let config = config(|c| c.deliver_orders = true);
        let next = |hero: Value| next_hero(&json!({"hero": hero, "day_value_max": 1000}), &catalog, &config).map(|r| r.body.to_string());
        let body = |body: Value| Some(body.to_string());
        assert_eq!(next(json!({"have": {}, "sh": {"bard": 1}, "shard": 9, "free": 1, "got": []})),
            body(json!({"action": "hero_unlock", "hero": "sona"})), "the free one goes to a hero without shards");
        assert_eq!(next(json!({"have": {"garen": 1}, "sh": {}, "shard": 9, "free": 0, "got": []})),
            body(json!({"action": "hero_claim", "i": 0})));
        assert_eq!(next(json!({"have": {"garen": 1}, "sh": {"sona": 1}, "shard": 9, "free": 0, "got": [0]})),
            body(json!({"action": "hero_unlock", "hero": "sona"})), "the cheaper one of two that are as good");
        assert_eq!(next(json!({"have": {"garen": 1}, "sh": {"darius": 1}, "shard": 3, "free": 0, "got": [0]})),
            body(json!({"action": "hero_unlock", "hero": "bard"})), "worth more than the shard that the other one saves");
        assert_eq!(next(json!({"have": {"garen": 1}, "sh": {"darius": 2}, "shard": 2, "free": 0, "got": [0]})), None, "waits for the better one");
        let bonus = |trade: f64| json!({"have": {"garen": 1}, "sh": {"darius": 1}, "shard": 3, "free": 0, "got": [0], "bonus": {"trade": trade, "soil": 0.015}});
        assert_eq!(next(bonus(0.195)), body(json!({"action": "hero_unlock", "hero": "bard"})));
        assert_eq!(next(bonus(0.2)), body(json!({"action": "hero_unlock", "hero": "darius"})), "more of them would not help with the orders");
        assert_eq!(next(json!({"have": {"garen": 1}, "sh": {"garen": 3}, "shard": 2, "free": 0, "got": [0]})),
            body(json!({"action": "hero_up", "hero": "garen"})), "its own shards are of no other use");
        assert_eq!(next(json!({"have": {"garen": 2}, "sh": {"garen": 4}, "shard": 2, "free": 0, "got": [0]})), None);
        assert_eq!(next(json!({"have": {"garen": 3}, "sh": {"garen": 9}, "shard": 2, "free": 0, "got": [0]})), None, "the highest level");
        assert_eq!(next_hero(&json!({}), &catalog, &config).map(|r| r.body), None);
        let mut named = catalog.clone();
        named["champs"] = json!({"darius": {"name": "德莱厄斯"}});
        let free = json!({"hero": {"have": {}, "sh": {}, "shard": 0, "free": 1, "got": []}});
        assert_eq!(next_hero(&free, &named, &Config::default()).unwrap().body["hero"], "annie", "without orders nobody is better");
        named["hero"]["role"] = json!({"darius": "fighter"});
        assert_eq!(next_hero(&free, &named, &Config::default()).unwrap().name, "解锁英雄（德莱厄斯）");

        // Shards that are bought for one hero go where the next level costs least for what it brings.
        let best = |hero: Value, heroes: &[&str]| {
            let me = json!({"hero": hero, "day_value_max": 1000});
            best_hero(heroes.iter().copied(), &Worth::new(&me, &catalog, &config)).map(str::to_owned)
        };
        let have = json!({"have": {"bard": 1, "garen": 1}, "sh": {"garen": 2}});
        assert_eq!(best(have.clone(), &["annie", "bard", "garen"]).as_deref(), Some("bard"), "three more shards for the second level");
        assert_eq!(best(have.clone(), &["annie", "garen"]).as_deref(), Some("annie"), "a new hero also counts for the rewards");
        assert_eq!(best(json!({"have": {"bard": 2}, "sh": {}}), &["bard", "sona"]).as_deref(), Some("sona"), "five for the third level");
        assert_eq!(best(json!({"have": {"bard": 3}, "sh": {}}), &["bard"]), None, "the highest level");
    }

    /// Somebody with these goods who dives with this much air. The next step of all gear costs 200 gold and these parts.
    fn diver(air: f64, barn: Value, needs: Value) -> Value {
        let gear = |id: &str, val: i64, next: i64| json!({"id": id, "name": id, "val": val, "next": {"val": next, "price": 200, "level": 5, "needs": needs}});
        let gears = [gear("lamp", 46, 72), gear("tank", 45, 55), gear("fins", 48, 56), gear("suit", 2, 3)];
        json!({"barn": barn, "dive": {"air": air, "daily": 3, "deep": 2, "gears": gears}})
    }

    #[test]
    fn buys_the_diving_gear_that_pays_for_itself_soonest() {
        let on = config(|c| (c.upgrade, c.dive, c.sell_spare) = (true, true, true));
        let me = |air: f64, eggs: i64| diver(air, json!({"egg": eggs}), json!({"egg": 10}));
        // Ten eggs are worth another 100 gold.
        assert_eq!(sent(&game(90_000, me(45.0, 30)), &on), ["dive_gear suit", "dive_gear tank", "dive_gear fins"], "a lamp is of no use");
        assert_eq!(sent(&game(90_000, me(45.0, 20)), &on), ["dive_gear suit", "dive_gear tank"]);
        assert_eq!(sent(&game(90_000, me(90.0, 10)), &on), ["dive_gear suit"]);
        assert_eq!(sent(&game(90_000, me(90.0, 45)), &on), ["dive_gear suit", "sell egg x31"], "the air lasts long enough, and four stay for orders");
        assert_eq!(sent(&game(20_200, me(90.0, 10)), &on), ["dive_gear suit"]);
        assert!(sent(&game(20_199, me(90.0, 10)), &on).is_empty(), "it would go below the reserve");
        assert_eq!(sent(&game(0, me(90.0, 45)), &on), ["sell egg x31"], "ten are kept for the suit");
        assert!(sent(&game(90_000, me(90.0, 9)), &on).is_empty());
        let mut later = me(90.0, 10);
        later["dive"]["gears"][3]["next"]["level"] = json!(6);
        assert_eq!(sent(&game(90_000, later), &on), ["sell egg x6"], "the player's level is too low");
        assert!(sent(&game(90_000, me(90.0, 10)), &config(|c| c.dive = true)).is_empty());
        assert!(sent(&game(90_000, me(90.0, 10)), &config(|c| c.upgrade = true)).is_empty());
    }

    #[test]
    fn makes_the_bars_for_better_diving_gear() {
        let on = config(|c| (c.upgrade, c.dive, c.make_goods, c.sell_spare) = (true, true, true, true));
        let needs = json!({"copper_bar": 4});
        let mut me = diver(90.0, json!({"copper_ore": 20, "coal": 4, "wheat": 60}), needs.clone());
        me["workshop"] = json!({"slots": [null, null, null, null, null]});
        assert_eq!(sent(&game(90_000, me.clone()), &on)[0], "craft copper_bar x4");
        me["workshop"]["slots"] = json!([{"recipe": "copper_bar", "ready_at": 9000}, {"recipe": "copper_bar", "ready_at": 9000}, null, null, null]);
        assert_eq!(sent(&game(90_000, me.clone()), &on)[0], "craft copper_bar x2", "two are on their way");
        me["barn"] = json!({"copper_bar": 4});
        assert_eq!(sent(&game(90_000, me), &on)[0], "dive_gear suit");
    }

    #[test]
    fn fertilizes_only_where_the_saved_time_is_worth_a_bag() {
        let plot = |minutes: i64| json!({"crop": "carrot", "ready_at": 1000 + minutes * 60, "fertilized": false});
        let mut plots = vec![plot(9), plot(161), plot(158), json!({"crop": null}), plot(600), plot(600), plot(600)];
        plots[4]["fertilized"] = json!(true);
        plots[5]["fert_full"] = json!(true);
        plots[6]["fert_left"] = json!(47);
        // A plot earns a gold in 9.6 minutes here, so a bag of five has to save 48 of them.
        let mut catalog = catalog();
        (catalog["fertilizer_cut"], catalog["fert_save_max"]) = (json!(0.3), json!(180));
        catalog["supplies"] = json!([{"id": "fertilizer", "price": 5}]);
        catalog["water_cut"] = json!(0.115);
        let on = config(|_| ());
        assert_eq!(slow_plots(&game(0, json!({"plots": plots})), &catalog, &on), [1]);
        // Twice the price for wheat makes the time of a plot three times as valuable.
        catalog["items"][0]["today"] = json!(2);
        assert_eq!(slow_plots(&game(0, json!({"plots": plots})), &catalog, &on), [1, 2, 6]);
    }
}

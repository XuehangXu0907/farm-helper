//! Decides what to buy from other players, what to ask them for, and what to offer them.

use crate::bot::{Config, UPGRADE_RESERVE};
use crate::dive;
use crate::eta::{self, Served};
use crate::menu::{act, is_true, item_info, list, needs, number, text, Request};
use crate::plan::{
    diving_gear, hoarded, making, may_sell, needed, pick_parts, recipe, reserved, stock_of, Chance, Outlook, BREAD, QUICK_DAYS, SELL_VALUE,
};
use crate::worth::Worth;
use serde_json::{json, Value};
use std::collections::HashMap;

const MOST_OF_ORDER: i64 = 2; // Never spend more than one part in this many of what an order pays
const MOST_OVER_BASE: i64 = 2; // Nor more than this many times what an item is usually worth
const TOO_LONG: f64 = 2.0 * 3600.0; // Goods that the farm makes sooner than this, once the game takes the order, are not bought
const STILL_LONG: f64 = 3600.0; // The same for goods that others have already been asked for
const WANT_PRICE: f64 = 1.6; // Offered to other players, compared with the usual price
const MAX_WANT: i64 = 200; // The game allows no more in one request
const PICK_GAIN: f64 = 1.1; // Gold that the next pick adds for each energy, from a simulation of the upper floors
const ORE_WAIT: f64 = 24.0 * 3600.0; // Bars whose ore is still in the mine are taken to need this long
const FEE: f64 = 0.05; // The game's share of what other players pay
const AS_GOOD: f64 = 0.9; // A player who pays this much of the ship's price gets the goods, because nobody knows what ships take
const SELL_TO: &str = "/want_sell";
const STALL_PRICE: f64 = 1.5;
const STALL_MIN_BASE: i64 = 10; // Cheaper goods are not worth a place on the stall
const STALL_MIN_VALUE: i64 = 50; // Nor are so few of them
const STALL_TIME: f64 = 24.0 * 3600.0; // What nobody bought by then goes to the shop

/// Something another player sells.
#[derive(Clone)]
struct Offer<'a> {
    item: &'a str,
    price: i64,
    count: i64,
    bought: i64,
    source: &'a Value,
}

/// What goods are bought for: an order, or better diving gear.
struct Goal<'a> {
    items: &'a Value,
    pays: i64,
    /// The action that hands an order over, and its slot.
    order: Option<(&'static str, i64)>,
    /// How much of the daily limit it takes.
    value: i64,
    /// What it costs besides its parts.
    price: i64,
}

#[derive(Default)]
pub struct Trade<'a> {
    pub requests: Vec<Request>,
    pub cost: i64,
    /// The slots of the orders that need nothing else after these purchases.
    pub completed: Vec<i64>,
    /// Bars bought for the next pick.
    pub bars: Vec<(&'a str, i64)>,
}

fn base(catalog: &Value, item: &str) -> i64 {
    number(&item_info(catalog, item)["base"])
}

fn name(catalog: &Value, item: &str) -> String {
    item_info(catalog, item)["name"].as_str().unwrap_or(item).to_owned()
}

/// Sells something to the shop. The game does not say again what it was, so the name of the request tells it.
pub fn to_shop(catalog: &Value, item: &str, count: Value) -> Request {
    act(format!("卖出（{}）", name(catalog, item)), json!({"action": "sell", "item": item, "count": count}))
}

/// Takes up to `count` out of the stock and returns how many are missing.
fn take<'a>(stock: &mut HashMap<&'a str, i64>, item: &'a str, count: i64) -> i64 {
    let there = stock.entry(item).or_default();
    let used = count.min(*there);
    *there -= used;
    count - used
}

/// Buys up to `count` from the cheapest offers and returns how many are still missing.
fn buy(offers: &mut [Offer], item: &str, mut count: i64, highest: i64, budget: &mut i64) -> i64 {
    for offer in offers.iter_mut().filter(|o| o.item == item && (1..=highest).contains(&o.price)) {
        let bought = count.min(offer.count - offer.bought).min(*budget / offer.price);
        offer.bought += bought;
        *budget -= bought * offer.price;
        count -= bought;
    }
    count
}

/// Buys what the open orders and better diving gear miss, and asks other players for the rest.
/// Nothing else pays enough for that, so nothing is bought to be sold in the shop.
pub fn trade<'a>(game: &'a Value, catalog: &'a Value, config: &Config, outlook: &Outlook<'a>, swapped: impl Fn(i64) -> bool) -> Trade<'a> {
    let (me, mut trade) = (&game["me"], Trade::default());
    if !config.market {
        return trade;
    }
    let asked = |item: &str| list(&me["wants"]).any(|w| w["item"] == item);
    let slow = |item: &str, missing: i64, spare: f64| {
        let limit = if asked(item) { STILL_LONG } else { TOO_LONG };
        let making = list(&me["workshop"]["slots"]).filter(|s| s["recipe"] == item).count() as i64;
        let all = number(&me["barn"][item]) + making + missing;
        eta::alone(game, catalog, config, item, all).is_none_or(|(seconds, _)| seconds > limit + spare)
    };
    let mut stock = outlook.stock.clone();
    for slot in list(&me["workshop"]["slots"]).filter(|s| s.is_object()) {
        *stock.entry(text(&slot["recipe"])).or_default() += 1;
    }
    let others = list(&game["market"]).filter(|o| o["item"].is_string() && o["animal"].is_null() && o["pid"] != me["pid"]);
    let offer = |o: &'a Value| Offer { item: text(&o["item"]), price: number(&o["price"]), count: number(&o["n"]), bought: 0, source: o };
    let mut offers: Vec<Offer> = others.map(offer).collect();
    offers.sort_by_key(|o| o.price);
    if me["buys_left"].as_i64() == Some(0) {
        offers.clear();
    }

    let delivered = |order: &Value| outlook.deliveries.iter().any(|d| d.body["id"] == order["id"]);
    let daily = list(&me["daily"]).filter(|o| !is_true(&o["done"])).map(|o| (o, "deliver_daily"));
    let normal = list(&me["orders"]).filter(|o| is_true(&o["ready"])).map(|o| (o, "deliver"));
    let mut open: Vec<(&Value, &'static str)> = daily.chain(normal).filter(|(o, _)| !delivered(o)).collect();
    open.sort_by_key(|(order, action)| eta::position(&outlook.served, action, number(&order["slot"])));
    let worth = Worth::new(me, catalog, config);
    let orders = open.into_iter().map(|(o, action)| {
        Goal { items: &o["items"], pays: number(&o["gold"]), order: Some((action, number(&o["slot"]))), value: number(&o["value"]), price: 0 }
    });
    // The gear comes last. What it brings in ten days counts like the pay of an order.
    let gear = diving_gear(me, catalog, &worth, config).into_iter().map(|g| {
        let pays = (dive::gear_gain(&me["dive"], g) * QUICK_DAYS) as i64;
        Goal { items: &g["next"]["needs"], pays, order: None, value: 0, price: number(&g["next"]["price"]) }
    });
    let day = game["day_end"].as_f64().unwrap_or(f64::INFINITY) - game["now"].as_f64().unwrap_or(0.0);
    let today = |s: &Served| !s.tomorrow && s.time.is_today(day);
    // Whether the game would take one more order today, after all those that the farm can make.
    let made = outlook.served.iter().filter(|s| s.order.0 == "deliver" && today(s) && !swapped(s.order.1));
    let taken: f64 = made.map(|s| s.share).sum();
    let room = me["day_value_left"].as_f64().is_none_or(|left| left > taken);

    let mut gold = number(&game["gold"]) - UPGRADE_RESERVE;
    // What to ask for: the item, how many, and the price of each. Without a price it does not pay off.
    let mut wanted: Vec<(&str, i64, Option<i64>)> = Vec::new();
    // What the farm itself has to make for the orders before.
    let mut ahead: HashMap<&str, i64> = HashMap::new();
    for goal in orders.chain(gear) {
        let slot = goal.order.filter(|(action, _)| *action == "deliver").map(|(_, slot)| slot);
        let unwanted = slot.is_some_and(&swapped);
        // Nothing is in a hurry for an order that the game takes tomorrow at the earliest, or for tomorrow's dives.
        let in_time = match goal.order {
            Some((action, slot)) => action != "deliver" || room || eta::find(&outlook.served, action, slot).is_some_and(today),
            None => number(&me["dive"]["left"]) > 0,
        };
        let spare = if in_time { 0.0 } else { day };
        let before = (stock.clone(), offers.clone(), ahead.clone());
        let most = (goal.pays / MOST_OF_ORDER).min(gold - goal.price).max(0);
        let (mut budget, mut missing, mut complete) = (most, Vec::new(), true);
        let mut own = 0.0; // What the goods from the barn would bring in the shop
        for (item, count) in needs(goal.items) {
            let mut lack = |item: &'a str, count: i64| {
                let mut left = take(&mut stock, item, count);
                own += (count - left) as f64 * worth.price(item);
                let ahead = ahead.entry(item).or_default();
                let mut late = left > 0 && slow(item, *ahead + left, spare);
                if late {
                    left = buy(&mut offers, item, left, MOST_OVER_BASE * base(catalog, item), &mut budget);
                    late = left > 0 && slow(item, *ahead + left, spare);
                }
                *ahead += left;
                (left, late)
            };
            let (left, slow) = lack(item, count);
            complete &= left == 0;
            let recipe = recipe(me, catalog, item).filter(|_| list(&me["workshop"]["slots"]).count() > 0);
            if let Some(recipe) = recipe.filter(|_| left > 0) {
                for (part, each) in needs(&recipe["needs"]) {
                    let (left, slow) = lack(part, each * left);
                    missing.extend(slow.then_some((part.as_str(), left)));
                }
            } else if slow {
                missing.push((item, left));
            }
        }
        let gain = (goal.pays - (most - budget)) as f64 - own;
        if unwanted && !(room && complete && gain >= eta::SHARE_WORTH * goal.value as f64) {
            (stock, offers, ahead) = before;
            continue; // It is swapped for another one
        }
        if unwanted {
            trade.completed.extend(slot);
        }
        missing.sort_by_key(|(item, _)| -base(catalog, item));
        for (item, count) in missing {
            let count = count.min(MAX_WANT);
            let price = (base(catalog, item) as f64 * WANT_PRICE).round() as i64;
            let paid = price > 0 && price * count <= budget;
            if paid && !asked(item) {
                budget -= price * count;
            }
            let price = paid.then_some(price);
            match wanted.iter_mut().find(|w| w.0 == item && w.2 == price) {
                Some(same) => same.1 = (same.1 + count).min(MAX_WANT),
                None => wanted.push((item, count, price)),
            }
        }
        gold -= most - budget;
    }

    // Bars for the next pick are bought when they cost less than the ore that is lost while waiting for them.
    let mut spare = gold - number(&me["mine"]["next_pick"]["price"]);
    for (bar, count) in pick_parts(me).filter(|_| config.mine) {
        let missing = take(&mut stock, bar, count);
        if missing == 0 || spare <= 0 {
            continue;
        }
        let alone = |count: i64| eta::alone(game, catalog, config, bar, count);
        let (wait, cost) = match alone(count).zip(alone(count - missing)) {
            Some((all, there)) => (all.0 - there.0, all.1 - there.1),
            None => (ORE_WAIT, 0.0),
        };
        let energy = wait / me["mine"]["regen_sec"].as_f64().unwrap_or(180.0).max(1.0);
        let worth = (cost + energy * PICK_GAIN) / missing as f64;
        let left = buy(&mut offers, bar, missing, (MOST_OVER_BASE * base(catalog, bar)).min(worth as i64), &mut spare);
        trade.bars.push((bar, missing - left));
    }

    for offer in offers.iter().filter(|o| o.bought > 0) {
        let mut body = json!({"pid": offer.source["pid"], "slot": offer.source["slot"]});
        if offer.bought < offer.count {
            body["count"] = json!(offer.bought); // The game's own page leaves it out when it takes all
        }
        let cost = offer.bought * offer.price;
        trade.cost += cost;
        let name = format!("买缺的货（{} ×{}，{cost} 金币）", name(catalog, offer.item), offer.bought);
        trade.requests.push(Request { name, route: "/buy", body });
    }
    for (slot, want) in list(&me["wants"]).enumerate().filter(|(_, w)| w.is_object()) {
        if !wanted.iter().any(|(item, ..)| want["item"] == *item) {
            let name = format!("撤掉求购（{}）", name(catalog, text(&want["item"])));
            trade.requests.push(act(name, json!({"action": "want_cancel", "slot": slot})));
        }
    }
    let mut free = list(&me["wants"]).filter(|w| w.is_null()).count();
    let mut posted: Vec<&str> = Vec::new();
    for (item, count, price) in wanted {
        let Some(price) = price.filter(|_| free > 0 && !asked(item) && !posted.contains(&item)) else { continue };
        let name = format!("求购（{} ×{count}，每个 {price} 金币）", name(catalog, item));
        trade.requests.push(act(name, json!({"action": "want_post", "item": item, "count": count, "price": price})));
        trade.cost += count * price;
        posted.push(item);
        free -= 1;
    }
    trade
}

fn fee(catalog: &Value) -> f64 {
    catalog["stall"]["fee"].as_f64().unwrap_or(FEE)
}

/// The gold for this many pieces of what another player asks for, without the fee.
pub fn received(catalog: &Value, want: &Value, count: i64) -> i64 {
    let total = number(&want["price"]) * count;
    total - (total as f64 * fee(catalog)).round() as i64
}

/// Sells this many pieces to a player who asks for them.
pub fn sale(catalog: &Value, want: &Value, count: i64) -> Request {
    let goods = format!("{} ×{count}，到手 {} 金币", name(catalog, text(&want["item"])), received(catalog, want, count));
    let body = json!({"pid": want["pid"], "slot": want["slot"], "count": count});
    Request { name: format!("卖给 {}（{goods}）", text(&want["name"])), route: SELL_TO, body }
}

/// What other players ask for and the app may sell. Those who pay most come first.
fn wanted<'a>(game: &'a Value, catalog: &Value, config: &Config) -> Vec<&'a Value> {
    let others = list(&game["wants_market"]).filter(|w| w["pid"] != game["me"]["pid"]);
    let mut wants: Vec<&Value> = others.filter(|w| may_sell(catalog, config, text(&w["item"]))).collect();
    wants.sort_by_key(|w| -number(&w["price"]));
    wants
}

/// How many pieces another player who asks for them cannot have: what the farm uses up itself, the dear goods that wait for
/// orders, and the crate for the next ship unless the player pays nearly as much. The mine's bread for tomorrow does not
/// count, because a machine bakes it tomorrow.
fn own_use(worth: &Worth, me: &Value, catalog: &Value, config: &Config, outlook: &Outlook, want: &Value) -> i64 {
    let item = text(&want["item"]);
    let paid = number(&want["price"]) as f64 * (1.0 - fee(catalog));
    let load = if paid < AS_GOOD * eta::SHIP_PAYS * worth.usual(item) { outlook.for_ship(item) } else { 0 };
    needed(me, catalog, config, item, true).max(hoarded(me, catalog, item)).max(load)
}

/// Gold a minute of a machine that works for somebody who asks for goods, if they pay more than the shop. Without any
/// profit in the shop it is not worth the risk, because the request can be gone when the goods are ready.
pub fn made_for(worth: &Worth, me: &Value, catalog: &Value, want: &Value) -> Option<f64> {
    let (recipe, count) = (recipe(me, catalog, text(&want["item"]))?, number(&want["n"]).max(1));
    let (shop, rate) = (worth.recipe(recipe), worth.recipe_for(recipe, received(catalog, want, count) as f64 / count as f64));
    (shop > 0.0 && rate > shop).then_some(rate)
}

/// What the machines can make for other players. What the farm needs of it itself comes first, but bread for the mine is
/// baked anyway. `todo` holds the sales of what is there already.
pub fn asked<'a>(game: &'a Value, catalog: &Value, config: &Config, outlook: &Outlook, todo: &[Request]) -> Vec<Chance<'a>> {
    let (me, mut spare, mut asked) = (&game["me"], HashMap::new(), Vec::new());
    let (worth, keep) = (Worth::new(me, catalog, config), reserved(me, catalog, outlook));
    for want in wanted(game, catalog, config) {
        let item = text(&want["item"]);
        let Some(rate) = made_for(&worth, me, catalog, want) else { continue };
        let spare: &mut i64 = spare.entry(item).or_insert_with(|| {
            let there = (stock_of(&outlook.stock, item) + making(me, item) - stock_of(&keep, item)).max(0);
            let rest = there - own_use(&worth, me, catalog, config, outlook, want);
            if item == BREAD { rest.max(0) } else { rest }
        });
        let sale = todo.iter().find(|r| r.route == SELL_TO && r.body["pid"] == want["pid"] && r.body["slot"] == want["slot"]);
        let open = number(&want["n"]) - sale.map_or(0, |r| number(&r.body["count"]));
        if *spare >= 0 {
            let used = open.min(*spare);
            *spare -= used;
            asked.push(Chance { item, rate, count: open - used, asked: true });
        }
    }
    asked
}

/// Sells what other players ask for when they pay no less than it is worth to the farm: in the shop, or as a part of
/// something better. The dear goods that wait for orders are not for sale.
pub fn sales<'a>(game: &'a Value, catalog: &Value, config: &Config, outlook: &mut Outlook<'a>) -> Vec<Request> {
    let (me, mut todo) = (&game["me"], Vec::new());
    let (worth, keep) = (Worth::new(me, catalog, config), reserved(me, catalog, outlook));
    for want in wanted(game, catalog, config) {
        let item = text(&want["item"]);
        let spare = stock_of(&outlook.stock, item) - stock_of(&keep, item) - own_use(&worth, me, catalog, config, outlook, want);
        let count = spare.min(number(&want["n"])).max(0);
        let (gold, own) = (received(catalog, want, count), worth.price(item).max(worth.product(item).0) * count as f64);
        if gold >= SELL_VALUE && gold as f64 >= own {
            *outlook.stock.entry(item).or_default() -= count;
            todo.push(sale(catalog, want, count));
        }
    }
    todo
}

/// Whether the museum still lacks this item.
pub fn is_missing_in_museum(me: &Value, item: &str) -> bool {
    list(&me["museum"]["sets"]).flat_map(|s| list(&s["items"])).any(|p| p["item"] == item && p["have"] == false)
}

/// Whether a recipe, diving gear or museum collection asks for this item.
pub fn is_useful(me: &Value, catalog: &Value, item: &str) -> bool {
    let gear = list(&me["dive"]["gears"]).map(|g| &g["next"]);
    let used = list(&catalog["recipes"]).chain(gear).any(|r| number(&r["needs"][item]) > 0);
    used || is_missing_in_museum(me, item)
}

/// Whether an item is worth a place on the stall, because it can only be sold.
fn only_for_sale(me: &Value, catalog: &Value, item: &str) -> bool {
    let info = item_info(catalog, item);
    let found = matches!(text(&info["kind"]), "bug" | "sea" | "ore") && number(&info["base"]) >= STALL_MIN_BASE;
    found && !is_useful(me, catalog, item)
}

/// Offers goods of no other use to the other players, for more than the shop pays.
/// What nobody buys within a day goes to the shop.
pub fn stall<'a>(me: &'a Value, catalog: &Value, now: f64, outlook: &mut Outlook<'a>, sellable: impl Fn(&str) -> bool) -> Vec<Request> {
    let mut todo = Vec::new();
    for (slot, offer) in list(&me["stall"]).enumerate().filter(|(_, o)| o["item"].is_string()) {
        let item = text(&offer["item"]);
        let old = offer["at"].as_f64().is_some_and(|at| now - at > STALL_TIME);
        if old && only_for_sale(me, catalog, item) {
            todo.push(act("从摊上领回", json!({"action": "stall_take", "slot": slot})));
            todo.push(to_shop(catalog, item, offer["n"].clone()));
        }
    }
    let keep = reserved(me, catalog, outlook);
    let offered = |item: &str| list(&me["stall"]).any(|o| o["item"] == item);
    let spare = |item: &str, count: i64| count - stock_of(&keep, item);
    let mut goods: Vec<(i64, &str, i64)> = outlook
        .stock
        .iter()
        .map(|(item, count)| (spare(item, *count), *item))
        .filter(|(count, item)| *count > 0 && only_for_sale(me, catalog, item) && !offered(item) && sellable(item))
        .map(|(count, item)| (base(catalog, item) * count, item, count))
        .filter(|(value, ..)| *value > STALL_MIN_VALUE)
        .collect();
    goods.sort_by_key(|(value, item, _)| (-value, *item));
    let free = list(&me["stall"]).filter(|o| o.is_null()).count();
    for (_, item, count) in goods.into_iter().take(free) {
        let price = (base(catalog, item) as f64 * STALL_PRICE).round() as i64;
        *outlook.stock.entry(item).or_default() -= count;
        let name = format!("摆摊（{} ×{count}，每个 {price} 金币）", name(catalog, item));
        todo.push(act(name, json!({"action": "stall_put", "item": item, "count": count, "price": price})));
    }
    todo
}

#[cfg(test)]
mod tests {
    use crate::bot::Config;
    use crate::plan::automatic;
    use serde_json::{json, Value};

    const HOUR: i64 = 3600;

    /// Gems are so dear today that a bar brings no more than the gem in it.
    fn catalog() -> Value {
        json!({"feed_price": 1,
            "items": [{"id": "wool", "name": "羊毛", "kind": "product", "base": 36, "today": 40},
                      {"id": "sweater", "name": "毛衣", "kind": "goods", "base": 187, "today": 170},
                      {"id": "egg", "name": "鸡蛋", "kind": "product", "base": 12, "today": 10},
                      {"id": "milk_tea", "name": "奶茶", "kind": "goods", "base": 98, "today": 98},
                      {"id": "scarab", "name": "金龟子", "kind": "bug", "base": 33, "today": 30},
                      {"id": "conch", "name": "海螺", "kind": "sea", "base": 10, "today": 10},
                      {"id": "coin", "name": "古钱", "kind": "sea", "base": 27, "today": 27},
                      {"id": "gem", "name": "宝石", "kind": "ore", "base": 30, "today": 47},
                      {"id": "shell", "name": "扇贝壳", "kind": "sea", "base": 4, "today": 4},
                      {"id": "bar", "name": "铜锭", "kind": "goods", "base": 47, "today": 47}],
            "crops": [{"id": "wheat", "level": 1, "minutes": 10, "yield": 2, "seed": 1}],
            "recipes": [{"id": "sweater", "name": "毛衣", "level": 7, "minutes": 240, "needs": {"wool": 3}},
                        {"id": "bar", "name": "铜锭", "level": 5, "minutes": 60, "needs": {"gem": 1}},
                        {"id": "ring", "name": "戒指", "level": 20, "minutes": 240, "needs": {"gem": 1}},
                        {"id": "milk_tea", "name": "奶茶", "level": 11, "minutes": 120, "needs": {"egg": 2}}],
            "animals": [{"id": "sheep", "price": 100, "hours": 6, "product": "wool", "count": 1, "feed": 2, "level": 6}]})
    }

    fn offer(pid: &str, item: &str, n: i64, price: i64) -> Value {
        json!({"pid": pid, "name": pid, "slot": 3, "item": item, "n": n, "price": price})
    }

    /// A farm with one sheep, whose wool comes in five hours, and one order.
    fn farm(gold: i64, order: Value, pays: i64, market: Vec<Value>) -> Value {
        json!({"now": 0, "gold": gold, "market": market, "me": {"pid": "me", "level": 8, "barn": {}, "day_value_left": 500,
            "wants": [null, null, null], "stall": [null, null, null], "workshop": {"slots": [null]}, "plots": [{"crop": null}],
            "pens": [{"animal": "sheep", "fed_at": 0, "ready_at": 5 * HOUR}],
            "orders": [{"slot": 0, "id": "a", "ready": true, "value": 90, "gold": pays, "items": order}]}})
    }

    fn sent(game: &Value, change: impl Fn(&mut Config)) -> Vec<String> {
        let mut config = Config { crop: "wheat".into(), ..Default::default() };
        change(&mut config);
        let short = |r: &crate::menu::Request| format!("{} {}", r.route, r.body).replace('"', "");
        automatic(game, &catalog(), &config).iter().map(short).collect()
    }

    fn market(config: &mut Config) {
        config.market = true;
    }

    #[test]
    fn buys_what_an_order_misses_cheapest_first() {
        let offers = vec![offer("dear", "wool", 9, 60), offer("cheap", "wool", 2, 56), offer("me", "wool", 9, 20)];
        let game = farm(50_000, json!({"sweater": 1, "wool": 1}), 737, offers);
        assert_eq!(sent(&game, market), ["/buy {pid:cheap,slot:3}", "/buy {count:2,pid:dear,slot:3}"], "three for the sweater");
        assert!(sent(&game, |_| ()).is_empty(), "only when switched on");
    }

    #[test]
    fn buys_only_what_pays_off() {
        let order = json!({"wool": 2});
        let buys = |game: &Value| sent(game, market).iter().filter(|r| r.starts_with("/buy")).count();
        let game = |gold, pays, price| farm(gold, order.clone(), pays, vec![offer("a", "wool", 2, price)]);
        assert_eq!(buys(&game(50_000, 300, 72)), 1);
        assert_eq!(buys(&game(50_000, 900, 73)), 0, "more than twice the usual price");
        assert_eq!(buys(&game(50_000, 143, 72)), 0, "more than half of what the order pays, even for one");
        assert_eq!(buys(&game(20_060, 300, 72)), 0, "the reserve stays");
        let mut soon = game(50_000, 300, 72);
        soon["me"]["pens"] = json!([{"animal": "sheep", "fed_at": 0, "ready_at": HOUR}, {"animal": "sheep", "fed_at": 0, "ready_at": HOUR}]);
        assert_eq!(buys(&soon), 0, "the sheep are almost ready");
        let mut full = game(50_000, 300, 72);
        full["me"]["day_value_left"] = json!(0);
        assert_eq!(buys(&full), 0, "no more orders today");
        let mut enough = game(50_000, 300, 72);
        enough["me"]["barn"]["wool"] = json!(2);
        assert_eq!(buys(&enough), 0);
    }

    #[test]
    fn buys_first_for_the_order_that_earns_most() {
        // There is gold for one of them. The wool pays less in all, but more for the time that it takes.
        let mut game = farm(20_230, json!({"sweater": 1}), 400, vec![offer("a", "sweater", 1, 200), offer("b", "wool", 2, 56)]);
        let second = json!({"slot": 1, "id": "b", "ready": true, "value": 90, "gold": 350, "items": {"wool": 2}});
        game["me"]["orders"].as_array_mut().unwrap().push(second);
        assert_eq!(sent(&game, market), ["/buy {pid:b,slot:3}"]);
    }

    #[test]
    fn buys_for_tomorrow_only_what_the_farm_cannot_make_by_then() {
        // The game takes no more orders today, and the second wool comes in ten hours.
        let sent_with = |hours: f64, offers: Vec<Value>, wants: Value| {
            let mut game = farm(50_000, json!({"wool": 2}), 300, offers);
            (game["me"]["day_value_left"], game["me"]["wants"], game["day_end"]) = (json!(0), wants, json!(hours * HOUR as f64));
            sent(&game, market)
        };
        let (offers, free) = (vec![offer("a", "wool", 2, 72)], json!([null]));
        assert_eq!(sent_with(8.0, offers.clone(), free.clone()), ["/buy {pid:a,slot:3}"]);
        assert!(sent_with(12.0, offers.clone(), free.clone()).is_empty(), "the farm has it in time");
        assert!(sent_with(10.0, offers.clone(), free.clone()).is_empty(), "a minute later is no reason to pay for it");
        assert!(sent_with(10.1, offers, free.clone()).is_empty(), "complete some minutes before the day ends, it is for tomorrow as well");
        assert_eq!(sent_with(8.0, vec![], free), ["/act {action:want_post,count:2,item:wool,price:58}"]);
        let asked = json!([{"item": "wool", "n": 2, "price": 58, "got": 0}]);
        assert!(sent_with(8.0, vec![], asked.clone()).is_empty(), "it has asked already");
        assert_eq!(sent_with(12.0, vec![], asked), ["/act {action:want_cancel,slot:0}"]);
    }

    #[test]
    fn counts_what_the_farm_makes_for_better_orders_first() {
        let order = |slot: i64, item: &str, count: i64| json!({"slot": slot, "id": slot, "ready": true, "value": 90, "gold": 600 - slot, "items": {item: count}});
        let sent_with = |orders: Value, change: fn(&mut Value)| {
            let mut game = farm(50_000, json!({}), 0, vec![]);
            game["me"]["orders"] = orders;
            change(&mut game);
            sent(&game, market)
        };
        // The game takes no more orders today, and the wool comes in five and in ten hours.
        let tomorrow = |game: &mut Value| (game["me"]["day_value_left"], game["day_end"]) = (json!(0), json!(8 * HOUR));
        assert!(sent_with(json!([order(0, "wool", 1)]), tomorrow).is_empty());
        assert_eq!(sent_with(json!([order(0, "wool", 1), order(1, "wool", 1)]), tomorrow), ["/act {action:want_post,count:1,item:wool,price:58}"]);
        // One sweater is done in an hour, but the wool for another one is still on the sheep.
        let knitting = |game: &mut Value| {
            game["me"]["workshop"]["slots"] = json!([{"recipe": "sweater", "ready_at": HOUR}]);
            game["market"] = json!([offer("a", "sweater", 1, 200)]);
        };
        assert!(sent_with(json!([order(0, "sweater", 1)]), knitting).is_empty());
        assert_eq!(sent_with(json!([order(0, "sweater", 2)]), knitting), ["/buy {pid:a,slot:3}"]);
        assert_eq!(sent_with(json!([order(0, "sweater", 1), order(1, "sweater", 1)]), knitting), ["/buy {pid:a,slot:3}"]);
    }

    #[test]
    fn asks_other_players_for_the_rest() {
        let mut game = farm(50_000, json!({"wool": 3}), 400, vec![offer("a", "wool", 1, 56)]);
        assert_eq!(sent(&game, market), ["/buy {pid:a,slot:3}", "/act {action:want_post,count:2,item:wool,price:58}"]);
        game["market"] = json!([]);
        game["me"]["wants"][1] = json!({"item": "wool", "n": 2, "price": 58, "got": 0});
        assert!(sent(&game, market).is_empty(), "it has asked already");
        game["me"]["wants"][2] = json!({"item": "egg", "n": 2, "price": 19, "got": 0});
        assert_eq!(sent(&game, market), ["/act {action:want_cancel,slot:2}"], "no order needs eggs any more");
        let poor = farm(20_100, json!({"wool": 3}), 400, vec![]);
        assert!(sent(&poor, market).is_empty(), "the gold would be held back until somebody sells");
    }

    #[test]
    fn asks_once_for_what_two_orders_miss() {
        let mut game = farm(50_000, json!({"wool": 3}), 400, vec![]);
        let second = json!({"slot": 1, "id": "b", "ready": true, "value": 90, "gold": 390, "items": {"wool": 2}});
        game["me"]["orders"].as_array_mut().unwrap().push(second);
        assert_eq!(sent(&game, market), ["/act {action:want_post,count:5,item:wool,price:58}"]);
    }

    #[test]
    fn asks_nobody_for_the_rest_that_comes_soon() {
        let mut game = farm(50_000, json!({"wool": 3}), 400, vec![offer("a", "wool", 2, 56)]);
        game["me"]["pens"][0]["ready_at"] = json!(HOUR + HOUR / 2);
        assert_eq!(sent(&game, market), ["/buy {pid:a,slot:3}"], "one more comes from the sheep");
    }

    #[test]
    fn buys_bars_for_a_better_pick_when_waiting_costs_more() {
        let on = |c: &mut Config| (c.market, c.mine) = (true, true);
        let game = |gold: i64, price: i64, barn: Value| {
            let mut game = farm(gold, json!({}), 0, vec![offer("a", "bar", 4, price)]);
            game["me"]["orders"] = json!([]);
            game["me"]["barn"] = barn;
            game["me"]["mine"] = json!({"regen_sec": 180, "next_pick": {"price": 265, "level": 6, "needs": {"bar": 5}}});
            game
        };
        let no_ore = json!({"bar": 3});
        assert_eq!(sent(&game(50_000, 73, no_ore.clone()), on), ["/buy {count:2,pid:a,slot:3}"]);
        assert!(sent(&game(50_000, 95, no_ore.clone()), on).is_empty(), "more than twice the usual price");
        assert!(sent(&game(20_300, 73, no_ore.clone()), on).is_empty(), "the reserve stays, and the pick has to be paid too");
        assert!(sent(&game(50_000, 73, no_ore.clone()), market).is_empty(), "only when mining is on");
        // With a gem for 47 the last bar takes an hour, which is worth about 22 gold.
        let ore = json!({"bar": 4, "gem": 5});
        assert_eq!(sent(&game(50_000, 50, ore.clone()), on), ["/buy {count:1,pid:a,slot:3}"]);
        assert!(sent(&game(50_000, 73, ore.clone()), on).is_empty(), "melting is cheaper");
        let both = |c: &mut Config| (c.market, c.mine, c.make_goods) = (true, true, true);
        let two = json!({"bar": 3, "gem": 5});
        assert_eq!(sent(&game(50_000, 50, two), both), ["/buy {count:2,pid:a,slot:3}"], "bought bars are not melted as well");
        let mut melting = game(50_000, 50, ore);
        melting["me"]["workshop"]["slots"] = json!([{"recipe": "bar", "ready_at": HOUR}]);
        assert!(sent(&melting, on).is_empty(), "the last bar is in the machine");
    }

    #[test]
    fn gets_the_parts_of_better_diving_gear_from_others() {
        let on = |c: &mut Config| (c.market, c.dive, c.upgrade) = (true, true, true);
        let game = |gold: i64, barn: Value, market: Vec<Value>| {
            let mut game = farm(gold, json!({}), 0, market);
            (game["me"]["orders"], game["me"]["barn"]) = (json!([]), barn);
            game["me"]["dive"] = json!({"air": 90, "daily": 3, "deep": 2, "gears": [
                {"id": "suit", "name": "潜水服", "val": 2, "next": {"val": 3, "price": 335, "level": 8, "needs": {"conch": 6, "bar": 4}}},
                {"id": "lamp", "name": "头灯", "val": 46, "next": {"val": 72, "price": 265, "level": 8, "needs": {"wool": 12}}}]});
            game
        };
        let bars = |price: i64| vec![offer("a", "bar", 9, price)];
        let some = json!({"conch": 6});
        assert_eq!(sent(&game(50_000, some.clone(), bars(73)), on), ["/buy {count:4,pid:a,slot:3}"]);
        assert_eq!(sent(&game(50_000, some.clone(), bars(95)), on), ["/act {action:want_post,count:4,item:gem,price:48}"], "that is too dear, so it asks for the ore");
        assert!(sent(&game(20_400, some.clone(), bars(73)), on).is_empty(), "the suit has to be paid too");
        assert!(sent(&game(50_000, some.clone(), bars(73)), |c| (c.market, c.dive) = (true, true)).is_empty(), "only when it buys the gear itself");
        assert!(sent(&game(50_000, json!({"conch": 6, "gem": 4}), vec![]), on).is_empty(), "the farm can make them");
        assert_eq!(sent(&game(50_000, json!({"conch": 6, "bar": 4}), bars(73)), on), ["/act {action:dive_gear,gear:suit}"]);
        // The sheep gives wool in five hours.
        let wool = |dives: i64, day_end: i64| {
            let mut game = game(50_000, json!({}), vec![offer("a", "wool", 9, 50)]);
            (game["me"]["dive"]["left"], game["day_end"]) = (json!(dives), json!(day_end * HOUR));
            game["me"]["dive"]["gears"][0]["next"]["needs"] = json!({"wool": 1});
            sent(&game, on)
        };
        assert!(wool(0, 10).is_empty(), "soon enough for tomorrow's dives");
        assert_eq!((wool(0, 1).len(), wool(2, 10).len()), (1, 1), "too late for them, or for those of today");
    }

    #[test]
    fn keeps_an_impossible_order_that_can_be_bought() {
        let on = |c: &mut Config| (c.market, c.skip_orders) = (true, true);
        let tea = |market| farm(50_000, json!({"milk_tea": 1}), 300, market);
        assert_eq!(sent(&tea(vec![offer("a", "milk_tea", 1, 110)]), on), ["/buy {pid:a,slot:3}"]);
        assert_eq!(sent(&tea(vec![]), on), ["/act {action:skip_order,slot:0}"], "nobody sells it");
        // It takes 90 points of the day, so it has to add 90 gold.
        let tea = |pays: i64, price: i64| farm(50_000, json!({"milk_tea": 1}), pays, vec![offer("a", "milk_tea", 1, price)]);
        assert_eq!(sent(&tea(180, 90), on), ["/buy {pid:a,slot:3}"]);
        assert_eq!(sent(&tea(178, 89), on), ["/act {action:skip_order,slot:0}"], "one gold too little");
        let mut own = farm(50_000, json!({"milk_tea": 1, "wool": 2}), 300, vec![offer("a", "milk_tea", 1, 110)]);
        own["me"]["barn"]["wool"] = json!(2);
        assert_eq!(sent(&own, on), ["/buy {pid:a,slot:3}"], "300 less 110 and the 80 that the wool brings in the shop");
        own["me"]["orders"][0]["gold"] = json!(279);
        assert_eq!(sent(&own, on), ["/act {action:skip_order,slot:0}"]);
        // Goods are only bought for it when the game still takes it today, besides the orders that the farm can make.
        let mut busy = farm(50_000, json!({"milk_tea": 1}), 300, vec![offer("a", "milk_tea", 1, 110)]);
        busy["me"]["orders"].as_array_mut().unwrap().push(json!({"slot": 1, "id": "b", "ready": true, "value": 90, "gold": 350, "items": {"wool": 1}}));
        // The wool comes in five hours. When the day ends before that, its order takes nothing of today's limit.
        for (left, day_end, bought) in [(91, Value::Null, true), (90, Value::Null, false), (0, Value::Null, false), (90, json!(4 * HOUR), true)] {
            (busy["me"]["day_value_left"], busy["day_end"]) = (json!(left), day_end);
            let sent = sent(&busy, on);
            let has = |request: &str| sent.iter().any(|s| s == request);
            assert_eq!((has("/buy {pid:a,slot:3}"), has("/act {action:skip_order,slot:0}")), (bought, !bought), "{left} points left: {sent:?}");
        }
    }

    fn want(pid: &str, item: &str, n: i64, price: i64) -> Value {
        json!({"pid": pid, "name": pid, "slot": 1, "item": item, "n": n, "price": price})
    }

    /// A farm without orders that sees these requests.
    fn asked(barn: Value, wants: Vec<Value>) -> Value {
        let mut game = farm(0, json!({}), 0, vec![]);
        (game["me"]["orders"], game["me"]["barn"], game["wants_market"]) = (json!([]), barn, json!(wants));
        game
    }

    fn sells(config: &mut Config) {
        config.sell_wanted = true;
    }

    #[test]
    fn sells_what_others_ask_for_and_pay_well() {
        let game = |price: i64| asked(json!({"wool": 3}), vec![want("a", "wool", 2, price)]);
        // The shop pays 40 today, and a twentieth is the fee.
        assert_eq!(sent(&game(43), sells), ["/want_sell {count:2,pid:a,slot:1}"]);
        assert!(sent(&game(41), sells).is_empty(), "78 are left, and the shop pays 80");
        assert!(sent(&game(43), |_| ()).is_empty(), "only when switched on");
        let config = Config { sell_wanted: true, ..Default::default() };
        assert_eq!(automatic(&game(43), &catalog(), &config)[0].name, "卖给 a（羊毛 ×2，到手 82 金币）");
        let wants = vec![want("a", "wool", 2, 50), want("me", "wool", 9, 70), want("b", "wool", 2, 60)];
        let sold = ["/want_sell {count:2,pid:b,slot:1}", "/want_sell {count:1,pid:a,slot:1}"];
        assert_eq!(sent(&asked(json!({"wool": 3}), wants), sells), sold, "who pays most comes first, and nobody sells to themselves");
    }

    #[test]
    fn sells_others_only_what_the_farm_has_no_better_use_for() {
        let both = |c: &mut Config| (c.sell_wanted, c.make_goods) = (true, true);
        // A third of a sweater is worth 62.
        let game = |price: i64| asked(json!({"wool": 3}), vec![want("a", "wool", 2, price)]);
        assert_eq!(sent(&game(66), both), ["/want_sell {count:2,pid:a,slot:1}"], "before the machine takes the wool");
        assert_eq!(sent(&game(65), both), ["/act {action:craft,recipe:sweater}"]);
        let mut ordered = farm(0, json!({"sweater": 1}), 737, vec![]);
        (ordered["me"]["barn"], ordered["wants_market"]) = (json!({"wool": 4}), json!([want("a", "wool", 9, 90)]));
        assert_eq!(sent(&ordered, sells), ["/want_sell {count:1,pid:a,slot:1}"], "an order needs three for a sweater");
        let shells = |n: i64| asked(json!({"shell": 9}), vec![want("a", "shell", n, 8)]);
        let dives = |c: &mut Config| (c.sell_wanted, c.dive) = (true, true);
        assert_eq!(sent(&shells(2), dives), ["/want_sell {count:2,pid:a,slot:1}"]);
        assert!(sent(&shells(1), dives).is_empty(), "too little gold for the trouble");
        assert!(sent(&shells(2), sells).is_empty(), "the player collected them");
    }

    #[test]
    fn keeps_bars_and_finds_that_the_farm_needs_when_others_ask_for_them() {
        let on = |c: &mut Config| (c.sell_wanted, c.mine) = (true, true);
        let mut game = asked(json!({"bar": 6, "gem": 22}), vec![want("a", "bar", 4, 90), want("b", "gem", 9, 60)]);
        assert_eq!(sent(&game, on), ["/want_sell {count:4,pid:a,slot:1}", "/want_sell {count:2,pid:b,slot:1}"], "a later recipe needs gems");
        game["me"]["mine"] = json!({"next_pick": {"price": 265, "level": 6, "needs": {"bar": 5}}});
        assert_eq!(sent(&game, on), ["/want_sell {count:1,pid:a,slot:1}", "/want_sell {count:2,pid:b,slot:1}"], "five bars are for the next pick");
    }

    #[test]
    fn keeps_dear_goods_for_the_orders_to_come() {
        let sold = |barn: Value, item: &str, price: i64| sent(&asked(barn, vec![want("a", item, 9, price)]), sells);
        assert!(sold(json!({"sweater": 2}), "sweater", 374).is_empty(), "an order pays more than twice the usual price");
        assert_eq!(sold(json!({"sweater": 3}), "sweater", 374), ["/want_sell {count:1,pid:a,slot:1}"]);
        assert_eq!(sold(json!({"wool": 3}), "wool", 72), ["/want_sell {count:3,pid:a,slot:1}"], "there is more in a few hours");
    }

    #[test]
    fn keeps_a_crate_for_the_next_ship_unless_others_pay_as_much() {
        let mut catalog = catalog();
        catalog["ship"] = json!({"level": 4});
        let sold = |price: i64, deliver_orders: bool| {
            let config = Config { crop: "wheat".into(), sell_wanted: true, deliver_orders, ..Default::default() };
            let todo = automatic(&asked(json!({"wool": 3}), vec![want("a", "wool", 9, price)]), &catalog, &config);
            todo.iter().filter_map(|r| r.body["count"].as_i64()).sum::<i64>()
        };
        // A ship pays 54 for the wool that is usually worth 36, and a crate takes two at this level.
        assert_eq!([sold(51, false), sold(51, true), sold(52, true)], [3, 1, 3], "nine tenths of that are as good, because nobody knows what the ship takes");
    }

    #[test]
    fn makes_dear_goods_for_others_when_there_are_enough_for_the_orders() {
        let both = |c: &mut Config| (c.sell_wanted, c.make_goods) = (true, true);
        let made = |sweaters: i64| {
            let game = asked(json!({"wool": 3, "sweater": sweaters}), vec![want("a", "sweater", 1, 300)]);
            let mut config = Config { crop: "wheat".into(), ..Default::default() };
            both(&mut config);
            automatic(&game, &catalog(), &config).into_iter().map(|r| r.name).collect::<Vec<_>>()
        };
        assert_eq!(made(1), ["做毛衣"], "this one waits for an order");
        assert_eq!(made(2), ["做毛衣（有人求购）"]);
        assert_eq!(made(3), ["卖给 a（毛衣 ×1，到手 285 金币）", "做毛衣"]);
    }

    #[test]
    fn offers_goods_of_no_use_and_sells_the_rest() {
        let on = |c: &mut Config| (c.stall, c.sell_spare, c.bugs, c.dive, c.mine) = (true, true, true, true, true);
        let mut game = farm(0, json!({}), 0, vec![]);
        game["me"]["orders"] = json!([]);
        game["me"]["barn"] = json!({"scarab": 3, "conch": 5, "coin": 2, "gem": 6, "shell": 9, "egg": 6});
        game["me"]["stall"] = json!([null, {"item": "wool", "n": 1, "price": 50, "at": -HOUR}, null]);
        assert_eq!(sent(&game, on), ["/act {action:stall_put,count:3,item:scarab,price:50}", "/act {action:stall_put,count:2,item:coin,price:41}",
            "/act {action:sell,count:5,item:conch}", "/act {action:sell,count:9,item:shell}"], "a later recipe needs gems, and a few conches are not worth a place");
        assert!(sent(&game, |c| (c.sell_spare, c.bugs) = (true, true)).is_empty(), "the shop pays less than usual for scarabs today");
        game["me"]["museum"] = json!({"can": 0, "sets": [{"items": [{"item": "scarab", "have": false}, {"item": "coin", "have": true}]}]});
        let shop = ["/act {action:sell,count:5,item:conch}", "/act {action:sell,count:9,item:shell}"];
        assert_eq!(sent(&game, on), [&["/act {action:stall_put,count:2,item:coin,price:41}"], &shop[..]].concat(), "a scarab is still missing in the museum");
        game["me"]["dive"] = json!({"gears": [{"id": "suit", "next": {"needs": {"coin": 4}}}]});
        assert_eq!(sent(&game, on), shop, "better diving gear needs coins");
    }

    #[test]
    fn sells_what_nobody_bought_within_a_day() {
        let on = |c: &mut Config| (c.stall, c.sell_spare, c.bugs) = (true, true, true);
        let mut game = farm(0, json!({}), 0, vec![]);
        game["me"]["orders"] = json!([]);
        game["me"]["stall"] = json!([{"item": "scarab", "n": 3, "price": 50, "at": -23 * HOUR}, {"item": "scarab", "n": 2, "price": 50, "at": -25 * HOUR}]);
        assert_eq!(sent(&game, on), ["/act {action:stall_take,slot:1}", "/act {action:sell,count:2,item:scarab}"]);
        let mut config = Config::default();
        on(&mut config);
        assert_eq!(automatic(&game, &catalog(), &config)[1].name, "卖出（金龟子）");
        assert!(sent(&game, |c| c.sell_spare = true).is_empty(), "the player's own stall is left alone");
    }
}

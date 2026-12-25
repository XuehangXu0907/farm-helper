//! The big order that all players of a server fill together.

use crate::bot::Config;
use crate::menu::{list, number, text, Request};
use crate::plan::{hoarded, needed, reserved, stock_of, Outlook};
use crate::worth::Worth;
use serde_json::{json, Value};

const LEAST_PART: f64 = 20.0; // Whoever gives less than one part in this many gets no prize
const PAY: f64 = 1.4; // What the game says that it pays for the goods, compared with their usual price
const PRIZE: f64 = 74.0; // Bait, fertilizer and treats at the shop's prices. The gold that comes with them is not known before

/// The items that the order still takes, and how many.
pub fn open(club: &Value) -> impl Iterator<Item = (&str, i64)> {
    list(&club["items"]).map(|w| (text(&w["id"]), number(&w["need"]) - number(&w["got"]))).filter(|(_, count)| *count > 0)
}

/// How much gold in goods this farm still has to give for the prize. The game only counts what is there already, but the
/// others go on until the order is full. Nothing when the order does not take that much any more.
pub fn missing(club: &Value, worth: &Worth) -> Option<i64> {
    let now = club["claim_need"].as_f64().unwrap_or(0.0);
    if now <= 0.0 {
        return Some(0);
    }
    let rest: f64 = open(club).map(|(item, count)| count as f64 * worth.usual(item)).sum();
    let missing = (now * (LEAST_PART - 1.0) + rest) / LEAST_PART;
    (missing <= rest).then(|| missing.ceil() as i64)
}

/// Gives some of an item, or all of it.
pub fn gift(club: &Value, item: &str, count: Value) -> Request {
    let body = json!({"guild": club["guild"], "op": "give", "item": item, "count": count});
    Request { name: "交公会订单".into(), route: "/club", body }
}

/// Gives just enough for the prize at once, beginning with what the farm needs least, because less than that brings no
/// prize. Until there is enough, the shop does not get these goods either.
pub fn give<'a>(game: &'a Value, catalog: &Value, config: &Config, outlook: &mut Outlook<'a>) -> Vec<Request> {
    let (me, mut todo) = (&game["me"], Vec::new());
    let worth = Worth::new(me, catalog, config);
    for club in list(&game["clubs"]) {
        let Some(missing @ 1..) = missing(club, &worth) else { continue };
        let (mut missing, keep) = (missing as f64, reserved(me, catalog, outlook));
        // What one piece brings the farm otherwise, and what it counts here.
        let mut goods: Vec<(&str, i64, f64, f64)> = open(club)
            .map(|(item, most)| (item, most, worth.price(item).max(worth.product(item).0), worth.usual(item)))
            .collect();
        goods.sort_by(|a, b| (a.2 / a.3).total_cmp(&(b.2 / b.3)));
        let (mut gain, mut gifts) = (PRIZE, Vec::new());
        for (item, most, own, usual) in goods {
            let own_use = needed(me, catalog, config, item, false).max(hoarded(me, catalog, item));
            let spare = stock_of(&outlook.stock, item) - stock_of(&keep, item) - own_use;
            let count = spare.min(most).min((missing / usual).ceil() as i64);
            if count > 0 {
                missing -= count as f64 * usual;
                gain += count as f64 * (PAY * usual - own);
                gifts.push((item, count));
            }
        }
        if gain < 0.0 {
            continue;
        }
        if missing > 0.0 {
            open(club).for_each(|(item, _)| _ = outlook.stock.remove(item));
            continue;
        }
        for (item, count) in gifts {
            *outlook.stock.entry(item).or_default() -= count;
            todo.push(gift(club, item, json!(count)));
        }
    }
    todo
}

#[cfg(test)]
mod tests {
    use crate::bot::Config;
    use crate::plan::automatic;
    use serde_json::{json, Value};

    /// Eggs bring more than usual today. A cake makes much more of them.
    fn catalog() -> Value {
        json!({"feed_price": 1,
            "items": [{"id": "onion", "name": "洋葱", "kind": "crop", "base": 1, "today": 1},
                      {"id": "egg", "name": "鸡蛋", "kind": "product", "base": 12, "today": 15},
                      {"id": "jam", "name": "果酱", "kind": "goods", "base": 16, "today": 17},
                      {"id": "cake", "name": "蛋糕", "kind": "goods", "base": 100, "today": 100}],
            "crops": [{"id": "onion", "level": 1, "minutes": 60, "yield": 3, "seed": 1}],
            "recipes": [{"id": "cake", "name": "蛋糕", "level": 1, "minutes": 60, "needs": {"egg": 1}}],
            "animals": [{"id": "hen", "price": 17, "hours": 2, "product": "egg", "count": 1, "feed": 1, "level": 1}]})
    }

    /// The others gave three quarters of it. With all that is still missing, a twentieth of the order is 213 gold.
    fn club() -> Value {
        json!({"guild": "g", "done": false, "claimed": false, "can_claim": false, "claim_need": 170, "items": [
            {"id": "onion", "need": 660, "got": 493}, {"id": "egg", "need": 220, "got": 171}, {"id": "jam", "need": 65, "got": 49}]})
    }

    fn farm(barn: Value, club: Value) -> Value {
        json!({"now": 0, "gold": 0, "clubs": [club], "me": {"level": 8, "barn": barn, "day_value_left": 500, "orders": []}})
    }

    fn sent(game: &Value, change: impl Fn(&mut Config)) -> Vec<String> {
        let mut config = Config { crop: "onion".into(), club: true, ..Default::default() };
        change(&mut config);
        let short = |r: &crate::menu::Request| format!("{} {}", r.route, r.body).replace('"', "");
        automatic(game, &catalog(), &config).iter().map(short).collect()
    }

    fn gift(item: &str, count: i64) -> String {
        format!("/club {{count:{count},guild:g,item:{item},op:give}}")
    }

    #[test]
    fn gives_just_enough_for_the_prize_at_once() {
        let game = farm(json!({"onion": 13, "egg": 20}), club());
        // The onions make 13, and 17 eggs are 204.
        assert_eq!(sent(&game, |_| ()), [gift("onion", 13), gift("egg", 17)]);
        assert!(sent(&game, |c| c.club = false).is_empty(), "only when switched on");
        let short = farm(json!({"onion": 8, "egg": 17}), club());
        assert!(sent(&short, |_| ()).is_empty(), "212 are not enough");
        let mut nearly_full = club();
        nearly_full["items"][1]["got"] = json!(210);
        assert!(sent(&farm(json!({"onion": 13, "egg": 90}), nearly_full), |_| ()).is_empty(), "the order takes only ten more eggs");
        let mut turned = club();
        turned["items"].as_array_mut().unwrap().reverse();
        let given = sent(&farm(json!({"onion": 13, "egg": 40}), turned), |c| c.sell_spare = true);
        // Nine eggs always stay for the next order.
        let sold = "/act {action:sell,count:14,item:egg}".to_owned();
        assert_eq!(given, [gift("onion", 13), gift("egg", 17), sold], "the shop pays more than usual for eggs, so onions go first");
    }

    #[test]
    fn leaves_what_the_farm_needs_itself() {
        let mut game = farm(json!({"onion": 13, "egg": 20}), club());
        game["me"]["orders"] = json!([{"slot": 0, "id": "a", "ready": true, "value": 60, "gold": 400, "items": {"egg": 5, "onion": 20}}]);
        assert!(sent(&game, |_| ()).is_empty(), "an order waits for them");
        game["me"]["barn"] = json!({"onion": 13, "egg": 23});
        assert_eq!(sent(&game, |_| ()), [gift("egg", 18)], "five eggs and all onions are for the order");
    }

    #[test]
    fn keeps_dear_goods_for_the_orders_to_come() {
        let mut cakes = club();
        (cakes["claim_need"], cakes["items"]) = (json!(100), json!([{"id": "cake", "need": 20, "got": 0}]));
        // Two cakes are enough for the prize, and two more stay for the orders.
        assert!(sent(&farm(json!({"cake": 3}), cakes.clone()), |_| ()).is_empty());
        assert_eq!(sent(&farm(json!({"cake": 4}), cakes), |_| ()), [gift("cake", 2)]);
    }

    #[test]
    fn gives_nothing_that_is_worth_more_to_the_farm() {
        let mut game = farm(json!({"onion": 13, "egg": 20}), club());
        game["me"]["workshop"] = json!({"slots": [{"recipe": "cake", "at": 0, "ready_at": 900}]});
        assert!(sent(&game, |c| c.make_goods = true).is_empty(), "the machine makes a cake of every egg");
    }

    #[test]
    fn keeps_the_goods_from_the_shop_until_there_are_enough() {
        let shop = |c: &mut Config| c.sell_spare = true;
        let sold = |count: i64| format!("/act {{action:sell,count:{count},item:egg}}");
        let few = |club: Value| farm(json!({"onion": 8, "egg": 17}), club);
        assert!(sent(&few(club()), shop).is_empty());
        // Nine eggs always stay for the next order.
        assert_eq!(sent(&few(club()), |c| (c.sell_spare, c.club) = (true, false)), [sold(8)]);
        let but = |key: &str, value: Value| {
            let mut club = club();
            club[key] = value;
            few(club)
        };
        assert_eq!(sent(&but("claim_need", json!(0)), shop), [sold(8)], "this farm has given enough");
        let mut late = club();
        late["items"] = json!([{"id": "egg", "need": 220, "got": 210}]);
        assert_eq!(sent(&few(late), shop), [sold(8)], "ten eggs are not enough for the prize any more");
        let mut full = club();
        full["done"] = json!(true);
        full["items"].as_array_mut().unwrap().iter_mut().for_each(|i| i["got"] = i["need"].clone());
        assert_eq!(sent(&few(full), shop), [sold(8)], "the order is full");
    }
}

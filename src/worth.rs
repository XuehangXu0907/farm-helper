//! What the places of a farm earn in a minute: a plot, a machine and a pen. Everything else is measured against that.

use crate::bot::{Config, AUTO_CROP};
use crate::menu::{is_true, item_info, list, needs, number, text};
use crate::plan::{self, is_find, BREAD};
use serde_json::{json, Value};

/// Minutes from something being ready until the app has used its place again.
pub const GAP: f64 = 0.75;

const CORGI: f64 = 0.02; // Each level of this pet adds so much to a harvest
const DRAGON: f64 = 0.02; // And each of this one to the chance that an animal gives twice as much
const LUCKY: f64 = 0.05; // The same for an animal of this nature
const PROUD: f64 = 1.3; // What a proud one gives when it is as fond as can be
pub const DAY: f64 = 24.0 * 60.0; // Minutes
pub const ANIMAL_DAYS: f64 = 10.0; // What an animal lives at least
/// Crops count as equally good when they earn at most this part less than the best one.
const NEARLY: f64 = 0.1;
const YEAR: f64 = 4.0; // Seasons. An animal lives for about ten days, and a year of the game has twelve
/// What orders pay for each point of the daily limit, before the trade perk. The 27 orders seen so far paid 1.75 to 2.43.
const ORDER_PAY: f64 = 2.0;
const NEW_HERO: f64 = 1.0; // Gold a day that one more hero is worth for the rewards that the game pays for a collection

/// One use of a plot, from sowing until it is free again.
pub struct Round {
    pub goods: f64,
    pub minutes: f64,
    /// Gold for the seed and the fertilizer.
    pub cost: f64,
}

/// Something that a machine can go on to make from a piece that it has made.
pub struct Step<'a> {
    pub goal: &'a Value,
    /// Gold a minute of the machines for both together.
    pub rate: f64,
    /// The same for the second one only, when the piece could be sold instead.
    pub last: f64,
    /// For so many pieces the other parts are there.
    pub count: i64,
}

#[derive(Clone, Copy)]
pub struct Worth<'a> {
    me: &'a Value,
    catalog: &'a Value,
    config: &'a Config,
    /// How long crops and machines take, compared with what the game lists. In some weeks they are quicker.
    growth: f64,
    pace: f64,
    /// The chance that an animal gives twice as much.
    luck: f64,
    /// Gold a minute of a plot, a machine and a pen when no order needs them.
    pub plot: f64,
    pub machine: f64,
    pub pen: f64,
    /// What a machine makes for that.
    pub made: Option<&'a Value>,
}

fn with_id<'a>(all: &'a Value, id: &str) -> Option<&'a Value> {
    list(all).find(|entry| entry["id"] == id)
}

/// A bonus or a price that the game may not have yet.
fn part(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

/// What the event of this week adds, if it is this one. The game tells it only in words, with a percent sign.
fn week(me: &Value, catalog: &Value, id: &str) -> f64 {
    let event = with_id(&catalog["events"], id).filter(|_| me["event"]["id"] == id);
    let words = event.and_then(|event| text(&event["bonus"]).split_once('%')).map_or("", |(before, _)| before);
    let digits = words.rsplit(|c: char| !c.is_ascii_digit()).next().unwrap_or_default();
    digits.parse().map_or(0.0, |percent: f64| percent / 100.0)
}

/// The machines show themselves how fast they are: by the newest work that no gold made quicker.
fn pace(me: &Value, catalog: &Value) -> f64 {
    let works = list(&me["workshop"]["slots"]).filter(|slot| !is_true(&slot["rush"])).filter_map(|slot| {
        let (start, end) = (slot["at"].as_f64()?, slot["ready_at"].as_f64()?);
        let listed = part(&with_id(&catalog["recipes"], text(&slot["recipe"]))?["minutes"]) * 60.0;
        (listed > 0.0 && end > start).then(|| (start, (end - start) / listed))
    });
    works.max_by(|a, b| a.0.total_cmp(&b.0)).map_or(1.0, |(_, pace)| pace)
}

impl<'a> Worth<'a> {
    pub fn new(me: &'a Value, catalog: &'a Value, config: &'a Config) -> Self {
        let (growth, pace) = (1.0 - week(me, catalog, "harvest"), pace(me, catalog));
        let mut worth = Worth { me, catalog, config, growth, pace, luck: 0.0, plot: 0.0, machine: 0.0, pen: 0.0, made: None };
        worth.luck = week(me, catalog, "ranch") + worth.pet("dragon") * DRAGON;
        worth.plot = worth.filler().map_or(0.0, |crop| worth.crop(crop)).max(0.0);
        let made = worth.open().filter(|recipe| worth.at_any_time(recipe)).map(|recipe| (worth.rate(recipe, worth.price(text(&recipe["id"])), true), recipe));
        if let Some((rate, recipe)) = made.max_by(|a, b| a.0.total_cmp(&b.0)).filter(|(rate, _)| *rate > 0.0) {
            (worth.machine, worth.made) = (rate, Some(recipe));
        }
        let animals = || list(&me["pens"]).filter(|p| p.is_object() && !is_true(&p["baby"]));
        worth.pen = animals().map(|pen| worth.animal_now(pen)).sum::<f64>() / animals().count().max(1) as f64;
        worth
    }

    fn bonus(&self, perk: &str) -> f64 {
        with_id(&self.me["perks"], perk).map_or(0.0, |p| part(&p["bonus"])) // What the hero adds is in there
    }

    fn season(&self, of: &Value) -> f64 {
        part(&of["season"][number(&self.me["season"]["index"]) as usize]) / 100.0
    }

    /// What an item is sold for. The app waits for a better day when the shop pays less than usual.
    pub fn price(&self, item: &str) -> f64 {
        part(&item_info(self.catalog, item)["today"]).max(self.usual(item))
    }

    /// Prices change by up to a third from day to day. This is the one around which they do.
    pub fn usual(&self, item: &str) -> f64 {
        let info = item_info(self.catalog, item);
        part(if info["base"].is_null() { &info["today"] } else { &info["base"] })
    }

    fn unlocked(&self) -> impl Iterator<Item = &'a Value> {
        let level = number(&self.me["level"]);
        list(&self.catalog["crops"]).filter(move |c| number(&c["level"]) <= level)
    }

    /// What the machines can make at this level.
    fn open(&self) -> impl Iterator<Item = &'a Value> {
        let level = number(&self.me["level"]);
        list(&self.catalog["recipes"]).filter(move |r| number(&r["level"]) <= level)
    }

    /// The level of a pet that comes along when it helps.
    fn pet(&self, id: &str) -> f64 {
        let comes = self.config.pets || self.me["pet"] == id;
        with_id(&self.me["pets"], id).filter(|_| comes).map_or(0.0, |pet| part(&pet["level"]))
    }

    /// How many are harvested for each one that stands on a plot.
    pub fn harvest(&self) -> f64 {
        1.0 + self.bonus("harvest") + self.pet("corgi") * CORGI
    }

    fn goods(&self, crop: &Value) -> f64 {
        part(&crop["yield"]) * (1.0 + self.season(crop)) * self.harvest()
    }

    /// Minutes of growing without fertilizer, and what a bag of it saves.
    fn growing(&self, crop: &Value, soil: f64) -> (f64, f64) {
        let watered = self.config.water || is_true(&self.me["sprinkler"]);
        let water = if watered { self.catalog["water_cut"].as_f64().unwrap_or(0.2) } else { 0.0 };
        let minutes = part(&crop["minutes"]) * (1.0 - water) * (1.0 - soil) * self.growth;
        (minutes, (minutes * part(&self.catalog["fertilizer_cut"])).min(part(&self.catalog["fert_save_max"])))
    }

    /// Minutes that a machine works on a piece.
    pub fn minutes(&self, recipe: &Value) -> f64 {
        part(&recipe["minutes"]) * self.pace
    }

    fn bag(&self) -> f64 {
        with_id(&self.catalog["supplies"], "fertilizer").map_or(0.0, |s| part(&s["price"]))
    }

    /// Whether the plot earns more than a bag of fertilizer costs in the time that it saves.
    pub fn fertilizer_pays(&self, saved_minutes: f64) -> bool {
        saved_minutes * self.plot > self.bag()
    }

    pub fn round(&self, crop: &Value) -> Round {
        let (minutes, saved) = self.growing(crop, self.bonus("soil"));
        let (saved, bag) = if self.config.fertilize && self.fertilizer_pays(saved) { (saved, self.bag()) } else { (0.0, 0.0) };
        Round { goods: self.goods(crop), minutes: minutes - saved + GAP, cost: part(&crop["seed"]) + bag }
    }

    /// Gold a minute of a plot with this crop.
    fn crop(&self, crop: &Value) -> f64 {
        let ((minutes, saved), seed) = (self.growing(crop, self.bonus("soil")), part(&crop["seed"]));
        let sold = self.goods(crop) * self.price(text(&crop["id"]));
        let plain = (sold - seed) / (minutes + GAP);
        if self.config.fertilize { plain.max((sold - seed - self.bag()) / (minutes - saved + GAP)) } else { plain }
    }

    /// Every crop that can be planted, with the gold a minute that a plot earns with it. The best comes first.
    pub fn crops(&self) -> Vec<(&'a Value, f64)> {
        let mut ranked: Vec<(&Value, f64)> = self.unlocked().map(|crop| (crop, self.crop(crop))).collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        ranked
    }

    /// What grows wherever nothing else is needed: the player's choice, or the crop that earns most.
    pub fn filler(&self) -> Option<&'a Value> {
        if self.config.crop == AUTO_CROP {
            return self.choice();
        }
        self.unlocked().find(|c| c["id"] == self.config.crop.as_str())
    }

    /// What the app plants by itself: the quickest of the crops that earn nearly the most. A plot that is soon free again
    /// can serve the next order, and orders add about a tenth to what the plots earn.
    pub fn choice(&self) -> Option<&'a Value> {
        let (plots, most) = (list(&self.me["plots"]).count() as i64, plan::seed_money(self.me));
        let affordable: Vec<_> = self.crops().into_iter().filter(|(c, _)| number(&c["seed"]) * plots <= most).collect();
        let best = affordable.first()?.1;
        let good = affordable.iter().filter(|(_, rate)| *rate >= best - best.abs() * NEARLY);
        good.map(|(crop, _)| *crop).min_by_key(|c| number(&c["minutes"]))
    }

    /// What it costs to grow one of these, with what the plot would earn in that time.
    pub fn grown(&self, crop: &Value) -> f64 {
        let round = self.round(crop);
        if round.goods > 0.0 { (round.cost + round.minutes * self.plot) / round.goods } else { f64::INFINITY }
    }

    /// How many of an item are there. The parts of the next pick are only for that.
    pub fn there(&self, item: &str) -> i64 {
        let pick = if self.config.mine { number(&self.me["mine"]["next_pick"]["needs"][item]) } else { 0 };
        (number(&self.me["barn"][item]) - pick).max(0)
    }

    /// Gold for the parts of one piece, and minutes of machines. What is there could be sold instead, and what is missing has
    /// to be grown or made first. From scratch, everything has to be.
    fn effort(&self, recipe: &Value, from_scratch: bool) -> (f64, f64) {
        let (mut gold, mut minutes) = (0.0, self.minutes(recipe) + GAP);
        for (item, count) in needs(&recipe["needs"]) {
            let there = if from_scratch { 0 } else { count.min(self.there(item)) };
            let (cost, time) = if let Some(crop) = self.unlocked().find(|c| c["id"] == item.as_str()) {
                (self.price(item).max(self.grown(crop)), 0.0)
            } else if let Some(recipe) = plan::recipe(self.me, self.catalog, item) {
                self.effort(recipe, from_scratch)
            } else {
                (self.price(item), 0.0)
            };
            let missing = (count - there) as f64;
            gold += there as f64 * self.price(item) + missing * cost;
            minutes += missing * time;
        }
        (gold, minutes)
    }

    fn rate(&self, recipe: &Value, price: f64, from_scratch: bool) -> f64 {
        let (gold, minutes) = self.effort(recipe, from_scratch);
        (price - gold) / minutes
    }

    /// Gold a minute of the machines for one piece, with the cost and the time of everything that is missing for it.
    pub fn recipe(&self, recipe: &Value) -> f64 {
        self.recipe_for(recipe, self.price(text(&recipe["id"])))
    }

    /// The same when somebody pays this much for the piece.
    pub fn recipe_for(&self, recipe: &Value, price: f64) -> f64 {
        self.rate(recipe, price, false)
    }

    /// Whether a machine never has to wait for this: crops can be grown, and the finds for it lie in the barn. What the
    /// animals give is worth a machine of its own.
    fn at_any_time(&self, recipe: &Value) -> bool {
        self.can_make(recipe, &|_| false)
    }

    /// Whether the farm comes by all the parts itself. `given` tells which of them its animals give.
    fn can_make(&self, recipe: &Value, given: &dyn Fn(&str) -> bool) -> bool {
        needs(&recipe["needs"]).all(|(item, count)| {
            self.unlocked().any(|c| c["id"] == item.as_str())
                || plan::recipe(self.me, self.catalog, item).is_some_and(|r| self.can_make(r, given))
                || is_find(self.catalog, item) && self.there(item) >= count
                || given(item)
        })
    }

    /// What can become of a piece that a machine makes. `spare` tells how many of the other parts nothing else needs.
    pub fn steps(&self, item: &str, spare: impl Fn(&str) -> i64) -> Vec<Step<'a>> {
        let Some(recipe) = plan::recipe(self.me, self.catalog, item) else { return Vec::new() };
        let (gold, minutes) = self.effort(recipe, false);
        let goals = self.open().filter(|r| number(&r["needs"][item]) > 0);
        let steps = goals.map(|goal| {
            let (each, time) = (number(&goal["needs"][item]), self.minutes(goal) + GAP);
            let others = || needs(&goal["needs"]).filter(move |(other, _)| *other != item);
            let left = self.price(text(&goal["id"])) - others().map(|(other, n)| n as f64 * self.price(other)).sum::<f64>();
            Step {
                goal,
                rate: (left - each as f64 * gold) / (time + each as f64 * minutes),
                last: (left - each as f64 * self.price(item)) / time,
                count: others().map(|(other, n)| spare(other) / n.max(1)).min().unwrap_or(0) * each,
            }
        });
        steps.filter(|step| step.count > 0).collect()
    }

    /// What an animal's product is worth: in the shop, or as a part of something better that the farm can make. The machine's
    /// time then costs as much as bread would have earned in it. The recipe is the something better.
    pub fn product(&self, product: &str) -> (f64, Option<&'a Value>) {
        let own = |item: &str| item == product || list(&self.me["pens"]).filter_map(|pen| self.animal_info(pen)).any(|a| a["product"] == item);
        let gain = |r: &Value, but: &str| {
            let parts: f64 = needs(&r["needs"]).filter(|(part, _)| *part != but).map(|(part, n)| n as f64 * self.usual(part)).sum();
            self.usual(text(&r["id"])) - parts
        };
        let open = |r: &&Value| number(&r["level"]) <= number(&self.me["level"]) && self.minutes(r) > 0.0;
        let recipes = || list(&self.catalog["recipes"]).filter(open);
        let bread = recipes().find(|r| r["id"] == BREAD).map_or(0.0, |r| gain(r, "") / self.minutes(r));
        let made = recipes().filter(|r| self.config.make_goods && number(&r["needs"][product]) > 0);
        let made = made.filter(|r| self.can_make(r, &own));
        let made = made.map(|r| ((gain(r, product) - bread * self.minutes(r)) / number(&r["needs"][product]) as f64, Some(r)));
        made.fold((self.usual(product), None), |best, next| if next.0 > best.0 { next } else { best })
    }

    fn animal_info(&self, animal: &Value) -> Option<&'a Value> {
        with_id(&self.catalog["animals"], text(if animal["animal"].is_null() { &animal["kind"] } else { &animal["animal"] }))
    }

    /// How many goods one harvest of an animal brings on average.
    fn given(&self, animal: &Value, info: &Value, love: f64) -> f64 {
        let star = self.catalog["ranch"]["star_yield"][animal["star"].as_i64().unwrap_or(1).to_string()].as_f64().unwrap_or(1.0);
        let proud = if animal["trait"] == "proud" && love >= 1.0 { PROUD } else { 1.0 };
        let lucky = if animal["trait"] == "lucky" { LUCKY } else { 0.0 };
        let once = part(&info["count"]) * star * nature(animal, info).0 * proud + part(&self.catalog["love"]["extra"]) * love;
        once * (1.0 + self.luck + lucky)
    }

    /// The same with the love that it has now. Every harvest brings at least one.
    pub fn harvest_of(&self, animal: &Value) -> f64 {
        self.animal_info(animal).map_or(0.0, |info| self.given(animal, info, part(&animal["love"]) / 100.0)).max(1.0)
    }

    /// What one harvest of an animal is worth.
    fn animal_goods(&self, animal: &Value, info: &Value, love: f64) -> f64 {
        self.given(animal, info, love) * self.product(text(&info["product"])).0
    }

    /// Gold a minute of a pen, always fed and collected in time.
    fn animal(&self, animal: &Value, season: impl Fn(&Value) -> f64, love: f64, pasture: f64) -> f64 {
        let Some(info) = self.animal_info(animal) else { return 0.0 };
        let (_, speed, more_feed) = nature(animal, info);
        let feed = (part(&info["feed"]) + more_feed).max(0.0) * part(&self.catalog["feed_price"]);
        let hours = info["hours"].as_f64().unwrap_or(24.0).max(1.0);
        let minutes = hours * 60.0 * (1.0 - pasture) / (1.0 + season(info) + speed).max(0.1) + GAP;
        (self.animal_goods(animal, info, love) - feed) / minutes
    }

    fn with_pasture(&self, animal: &Value, pasture: f64) -> f64 {
        self.animal(animal, |info| self.season(info), part(&animal["love"]) / 100.0, pasture)
    }

    /// Gold a minute of the pen that this animal lives in, in this season and with the love it has.
    pub fn animal_now(&self, animal: &Value) -> f64 {
        self.with_pasture(animal, self.bonus("pasture"))
    }

    /// Those that get treats are soon as fond as can be.
    fn usual_love(&self) -> f64 {
        if self.config.treats { 0.8 } else if self.config.tend_animals { 0.5 } else { 0.0 }
    }

    /// Gold that a pen does not earn until its young animal is grown up, which takes as many meals.
    pub fn growing_up(&self, young: &Value) -> f64 {
        let meals = if young["trait"] == "precocious" { 2.0 } else { part(&self.catalog["ranch"]["grow_meals"]) };
        self.animal_info(young).map_or(0.0, |info| meals * self.animal_goods(young, info, self.usual_love()))
    }

    /// The same through all seasons, for choosing animals.
    pub fn animal_for_life(&self, animal: &Value) -> f64 {
        let love = self.usual_love();
        let year = |info: &Value| list(&info["season"]).map(part).sum::<f64>() / YEAR / 100.0;
        self.animal(animal, year, love, self.bonus("pasture"))
    }

    /// Gold a minute of a pen with an animal that has to be bought for it, less its price.
    pub fn animal_bought(&self, info: &Value) -> f64 {
        self.animal_for_life(&json!({"kind": info["id"]})) - part(&info["price"]) / (ANIMAL_DAYS * DAY)
    }

    /// Gold a day that the next level of a hero adds, and the shards that are still missing for it. The first level unlocks the
    /// hero. None at the highest one.
    pub fn hero_level(&self, id: &str) -> Option<(f64, i64)> {
        let (hero, rules) = (&self.me["hero"], &self.catalog["hero"]);
        let level = number(&hero["have"][id]);
        let price = if level == 0 { &rules["unlock"] } else { &rules["up"][level as usize - 1] };
        let price = Some(number(price)).filter(|price| *price > 0 && level < number(&rules["max_lv"]).max(1))?;
        let perk = &rules["roles"][text(&rules["role"][id])]["perk"];
        // Each bonus has a limit. Beyond it, one more hero only counts for the collection.
        let is_full = rules["cap"].as_f64().is_some_and(|cap| part(&hero["bonus"][text(perk)]) >= cap - 1e-9);
        let bonus = self.bonus(text(perk));
        let gold = if is_full { 0.0 } else { self.perk(&json!({"id": perk, "bonus": bonus, "next_bonus": bonus + part(&rules["per_lv"])})) };
        let collection = if level == 0 { NEW_HERO } else { 0.0 };
        Some((gold + collection, (price - number(&hero["sh"][id])).max(0)))
    }

    /// Gold a day that the next level of a perk adds. None for perks whose use nobody can tell.
    pub fn perk(&self, perk: &Value) -> f64 {
        let (bonus, next) = (part(&perk["bonus"]), part(&perk["next_bonus"]));
        let plots = list(&self.me["plots"]).count() as f64;
        let field = |more: f64, soil: f64| {
            let Some(crop) = self.filler() else { return 0.0 };
            let (minutes, _) = self.growing(crop, soil);
            let goods = self.goods(crop) * (1.0 + more / self.harvest());
            plots * (goods * self.price(text(&crop["id"])) - part(&crop["seed"])) / (minutes + GAP)
        };
        let soil = self.bonus("soil");
        match text(&perk["id"]) {
            "harvest" => (field(next - bonus, soil) - field(0.0, soil)) * DAY,
            "soil" => (field(0.0, next) - field(0.0, bonus)) * DAY,
            "pasture" => {
                let pens = list(&self.me["pens"]).filter(|p| p.is_object());
                pens.map(|pen| self.with_pasture(pen, next) - self.with_pasture(pen, bonus)).sum::<f64>() * DAY
            }
            "trade" if self.config.deliver_orders => part(&self.me["day_value_max"]) * ORDER_PAY * (next - bonus),
            _ => 0.0,
        }
    }
}

/// How an animal's nature changes the amount, the speed and the feed of a harvest. The speed adds to that of the season.
/// A hasty one gives fewer goods only if its kind gives several at once.
fn nature(animal: &Value, info: &Value) -> (f64, f64, f64) {
    match text(&animal["trait"]) {
        "glutton" => (1.2, 0.0, 1.0),
        "frail" => (1.3, 0.0, 0.0),
        "frugal" => (1.0, 0.0, -1.0),
        "diligent" => (1.0, 0.15, 0.0),
        "lazy" => (1.0, -0.15, 0.0),
        "hasty" => (if part(&info["count"]) > 1.0 { 0.8 } else { 1.0 }, 0.3, 0.0),
        _ => (1.0, 0.0, 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers are those of a real farm on 2026-12-22.
    fn catalog() -> Value {
        let item = |id: &str, kind: &str, base: i64, today: i64| json!({"id": id, "kind": kind, "base": base, "today": today});
        json!({"water_cut": 0.2, "fertilizer_cut": 0.3, "fert_save_max": 180, "feed_price": 1, "love": {"max": 100, "extra": 0.5},
            "supplies": [{"id": "fertilizer", "price": 5}],
            "items": [item("wheat", "crop", 1, 1), item("carrot", "crop", 1, 1), item("melon", "crop", 14, 14), item("bread", "goods", 10, 11),
                item("ketchup", "goods", 8, 8), item("jam", "goods", 90, 90), item("soil", "product", 12, 15), item("wool", "product", 40, 40), item("cake", "goods", 100, 100)],
            "crops": [{"id": "wheat", "minutes": 10, "yield": 2, "seed": 1, "level": 1, "season": [10, 0, 30, -40]},
                {"id": "carrot", "minutes": 30, "yield": 4, "seed": 1, "level": 2, "season": [0, 0, 0, 30]},
                {"id": "melon", "minutes": 360, "yield": 3, "seed": 10, "level": 9, "season": [0, 0, 0, 0]}],
            "recipes": [{"id": "bread", "minutes": 20, "level": 3, "needs": {"wheat": 6}}, {"id": "ketchup", "minutes": 10, "level": 3, "needs": {"carrot": 5}},
                {"id": "cake", "minutes": 10, "level": 3, "needs": {"soil": 1}}, {"id": "jam", "minutes": 10, "level": 11, "needs": {"wheat": 1}}],
            "animals": [{"id": "worm", "price": 27, "hours": 2, "product": "soil", "count": 1, "feed": 1, "level": 2, "season": [30, 0, 20, -40]},
                {"id": "sheep", "price": 100, "hours": 6, "product": "wool", "count": 1, "feed": 2, "level": 6, "season": [0, -10, 10, 20]}]})
    }

    fn me() -> Value {
        json!({"level": 10, "season": {"index": 0}, "plots": [null, null, null, null, null, null, null, null, null], "pens": [],
            "perks": [{"id": "soil", "bonus": 0.1605, "next_bonus": 0.1725}, {"id": "harvest", "bonus": 0.2858, "next_bonus": 0.3037},
                {"id": "pasture", "bonus": 0.1407, "next_bonus": 0.1546}, {"id": "trade", "bonus": 0.4, "next_bonus": 0.43}],
            "hero": {"bonus": {"harvest": 0.045}}, "pets": [{"id": "corgi", "level": 4}], "pet": "cat", "day_value_max": 900})
    }

    fn config(change: impl Fn(&mut Config)) -> Config {
        let mut config = Config { crop: "wheat".into(), pets: true, ..Default::default() };
        change(&mut config);
        config
    }

    fn close(found: f64, expected: f64) {
        assert!((found - expected).abs() < 0.0002, "{found} instead of {expected}");
    }

    fn crop<'a>(catalog: &'a Value, id: &str) -> &'a Value {
        catalog["crops"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()
    }

    #[test]
    fn a_plot_earns_what_is_really_harvested_in_the_real_time() {
        let (catalog, me, on) = (catalog(), me(), config(|_| ()));
        let worth = Worth::new(&me, &catalog, &on);
        let round = worth.round(crop(&catalog, "wheat"));
        close(round.goods, 2.0 * 1.1 * 1.3658); // The season, the perk with the hero in it, and four levels of the corgi
        close(round.minutes, 10.0 * 0.8 * 0.8395 + 0.75);
        close(round.cost, 1.0);
        close(worth.plot, 0.2685);
        close(worth.grown(crop(&catalog, "wheat")), 1.0); // It is what plots are used for, so it costs what it sells for
        let alone = config(|c| c.pets = false);
        close(Worth::new(&me, &catalog, &alone).round(crop(&catalog, "wheat")).goods, 2.0 * 1.1 * 1.2858); // The cat follows
        let dry = config(|c| c.water = false);
        close(Worth::new(&me, &catalog, &dry).round(crop(&catalog, "wheat")).minutes, 10.0 * 0.8395 + 0.75);
    }

    #[test]
    fn crops_grow_faster_in_the_week_of_the_harvest() {
        let (mut catalog, mut me, on) = (catalog(), me(), config(|_| ()));
        catalog["events"] = json!([{"id": "harvest", "bonus": "本周作物生长时间 -10%"}, {"id": "craft", "bonus": "本周加工时间 -20%"}]);
        let wheat = |me: &Value| Worth::new(me, &catalog, &on).round(crop(&catalog, "wheat")).minutes;
        close(wheat(&me), 10.0 * 0.8 * 0.8395 + 0.75);
        me["event"] = json!({"id": "craft"});
        close(wheat(&me), 10.0 * 0.8 * 0.8395 + 0.75);
        me["event"] = json!({"id": "harvest"});
        close(wheat(&me), 10.0 * 0.8 * 0.8395 * 0.9 + 0.75);
        // A real plot with water and fertilizer took 853.6 minutes that week for a crop of 30 hours.
        let (minutes, saved) = Worth::new(&me, &catalog, &on).growing(&json!({"minutes": 1800}), 0.2025);
        assert_eq!(((minutes - saved) * 10.0).round(), 8536.0);
    }

    #[test]
    fn the_machines_themselves_show_how_fast_they_are() {
        let (catalog, mut me, on) = (catalog(), me(), config(|_| ()));
        let mut bread = |slots: Value| {
            me["workshop"] = json!({"slots": slots});
            let worth = Worth::new(&me, &catalog, &on);
            (worth.minutes(&catalog["recipes"][0]), worth.recipe(&catalog["recipes"][0]))
        };
        let work = |at: i64, seconds: i64, rush: bool| json!({"recipe": "bread", "at": at, "ready_at": at + seconds, "rush": rush});
        let usual = bread(json!([null]));
        close(usual.0, 20.0);
        let quick = bread(json!([work(5000, 960, false), work(1000, 1200, false), null]));
        close(quick.0, 16.0); // One week in five they need a fifth less time
        close(quick.1 / usual.1, 20.75 / 16.75);
        close(bread(json!([work(5000, 960, false), work(9000, 1200, false)])).0, 20.0); // That week is over
        close(bread(json!([work(5000, 960, false), work(9000, 60, true)])).0, 16.0); // Gold made the last one quicker
    }

    #[test]
    fn plants_the_crop_that_earns_most_unless_the_player_chose_one() {
        let (catalog, mut me) = (catalog(), me());
        let (auto, melon, locked) = (config(|c| c.crop = AUTO_CROP.into()), config(|c| c.crop = "melon".into()), config(|c| c.crop = "rose".into()));
        let filler = |me: &Value, config: &Config| {
            let worth = Worth::new(me, &catalog, config);
            let ranked: Vec<String> = worth.crops().iter().map(|(c, _)| c["id"].as_str().unwrap().to_owned()).collect();
            (worth.filler().map(|c| c["id"].as_str().unwrap().to_owned()), ranked)
        };
        assert_eq!(filler(&me, &auto), (Some("wheat".into()), vec!["wheat".into(), "melon".into(), "carrot".into()]));
        assert_eq!(filler(&me, &melon).0.unwrap(), "melon");
        close(Worth::new(&me, &catalog, &melon).plot, (3.0 * 1.3658 * 14.0 - 15.0) / (360.0 * 0.8 * 0.8395 * 0.7 + 0.75));
        assert_eq!(filler(&me, &locked).0, None);
        me["season"]["index"] = json!(3);
        assert_eq!(filler(&me, &auto), (Some("carrot".into()), vec!["carrot".into(), "melon".into(), "wheat".into()]), "wheat hardly grows in winter");
        me["level"] = json!(1);
        assert_eq!(filler(&me, &auto), (Some("wheat".into()), vec!["wheat".into()]), "the others come later");
    }

    #[test]
    fn of_crops_that_earn_nearly_the_same_it_picks_the_quickest() {
        let (mut catalog, me, auto) = (catalog(), me(), config(|c| c.crop = AUTO_CROP.into()));
        let mut picked = |price: i64| {
            catalog["items"][2]["today"] = json!(price);
            let worth = Worth::new(&me, &catalog, &auto);
            assert_eq!(text(&worth.crops()[0].0["id"]), "melon");
            (text(&worth.filler().unwrap()["id"]).to_owned(), (worth.plot * 10_000.0).round())
        };
        // Melons fill a plot for hours, and an order that comes meanwhile has to wait for it.
        assert_eq!(picked(15), ("wheat".to_owned(), 2685.0), "melons earn 2 % more");
        assert_eq!(picked(17), ("melon".to_owned(), 3215.0), "melons earn 20 % more");
    }

    #[test]
    fn never_picks_a_crop_whose_seeds_cost_too_much_for_all_plots() {
        let (mut catalog, mut me, auto) = (catalog(), me(), config(|c| c.crop = AUTO_CROP.into()));
        let rose = json!({"id": "rose", "minutes": 60, "yield": 5, "seed": 60, "level": 1});
        catalog["crops"].as_array_mut().unwrap().push(rose);
        catalog["items"].as_array_mut().unwrap().push(json!({"id": "rose", "today": 90}));
        let picked = |me: &Value| text(&Worth::new(me, &catalog, &auto).filler().unwrap()["id"]).to_owned();
        assert_eq!(text(&Worth::new(&me, &catalog, &auto).crops()[0].0["id"]), "rose");
        assert_eq!(picked(&me), "wheat", "nine plots of roses would cost 540 gold");
        me["level"] = json!(12);
        assert_eq!(picked(&me), "rose", "a better farm has the gold for better seeds");
        me["level"] = json!(10);
        me["plots"] = json!([null, null, null, null, null, null, null, null]);
        assert_eq!(picked(&me), "rose");
    }

    #[test]
    fn a_product_counts_only_as_goods_that_the_farm_can_make() {
        let (mut catalog, mut me, on) = (catalog(), me(), config(|c| c.make_goods = true));
        let add = |catalog: &mut Value, part: &str, all: Value| catalog[part].as_array_mut().unwrap().extend(all.as_array().unwrap().clone());
        add(&mut catalog, "items", json!([{"id": "honey", "kind": "product", "today": 44}, {"id": "syrup", "kind": "goods", "today": 50}, {"id": "ruby", "kind": "ore", "today": 20},
            {"id": "feast", "kind": "goods", "today": 400}, {"id": "charm", "kind": "goods", "today": 900}]));
        add(&mut catalog, "animals", json!([{"id": "bee", "hours": 16, "product": "honey", "count": 2, "level": 3}]));
        add(&mut catalog, "recipes", json!([{"id": "syrup", "minutes": 10, "level": 3, "needs": {"honey": 1}},
            {"id": "feast", "minutes": 10, "level": 3, "needs": {"soil": 1, "syrup": 1, "wheat": 4}}, {"id": "charm", "minutes": 10, "level": 3, "needs": {"soil": 1, "ruby": 2}}]));
        let best = |me: &Value| Worth::new(me, &catalog, &on).product("soil").1.map(|r| text(&r["id"]).to_owned()).unwrap();
        assert_eq!(best(&me), "cake", "nobody here gives honey");
        me["barn"] = json!({"honey": 9});
        assert_eq!(best(&me), "cake", "a few from elsewhere are soon used up");
        me["pens"] = json!([null, {"animal": "bee"}]);
        assert_eq!(best(&me), "feast");
        me["barn"] = json!({"ruby": 1});
        assert_eq!(best(&me), "feast");
        me["barn"] = json!({"ruby": 2});
        assert_eq!(best(&me), "charm", "the rubies are there");
    }

    #[test]
    fn fertilizer_has_to_earn_its_price() {
        let (catalog, me, on) = (catalog(), me(), config(|_| ()));
        let worth = Worth::new(&me, &catalog, &on);
        assert!(worth.fertilizer_pays(5.0 / 0.2685 + 0.1) && !worth.fertilizer_pays(5.0 / 0.2685 - 0.1));
        let melon = worth.round(crop(&catalog, "melon"));
        close(melon.minutes, 360.0 * 0.8 * 0.8395 * 0.7 + 0.75);
        close(melon.cost, 15.0);
        let off = config(|c| c.fertilize = false);
        let melon = Worth::new(&me, &catalog, &off).round(crop(&catalog, "melon"));
        close(melon.minutes, 360.0 * 0.8 * 0.8395 + 0.75);
        close(melon.cost, 10.0);
    }

    #[test]
    fn a_machine_earns_what_crops_become_in_it() {
        let (catalog, me, on) = (catalog(), me(), config(|_| ()));
        let worth = Worth::new(&me, &catalog, &on);
        let recipe = |id: &str| catalog["recipes"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap();
        close(worth.machine, 5.0 / 20.75); // Animals give little for cake, carrots cost more to grow than they bring, and jam comes later
        assert_eq!(worth.made.unwrap()["id"], "bread");
        let mut stocked = me.clone();
        stocked["barn"] = json!({"carrot": 5});
        close(Worth::new(&stocked, &catalog, &on).recipe(recipe("ketchup")), 3.0 / 10.75); // More than bread, but only while there are carrots
        close(worth.recipe(recipe("ketchup")), (8.0 - 5.0 * worth.grown(crop(&catalog, "carrot"))) / 10.75);
        close(worth.recipe(recipe("cake")), 85.0 / 10.75);
        close(worth.recipe_for(recipe("bread"), 19.0), 13.0 / 20.75); // What another player pays instead of the shop
        close(worth.grown(crop(&catalog, "carrot")), (1.0 + (24.0 * 0.8395 + 0.75) * 0.26852) / (4.0 * 1.3658));
        assert_eq!([worth.price("bread"), worth.price("soil"), worth.price("nothing")], [11.0, 15.0, 0.0]);
        let mut cheap = catalog.clone();
        cheap["items"][3]["today"] = json!(8);
        assert_eq!(Worth::new(&me, &cheap, &on).price("bread"), 10.0, "the app waits for a better day");
    }

    /// Bars melted from ore become rings, which need a ruby each.
    fn jeweller() -> Value {
        let mut catalog = catalog();
        let item = |id: &str, kind: &str, price: i64| json!({"id": id, "kind": kind, "base": price, "today": price});
        let items = [item("ore", "ore", 20), item("ruby", "ore", 100), item("bar", "goods", 200), item("ring", "goods", 540)];
        catalog["items"].as_array_mut().unwrap().extend(items);
        let recipes = [json!({"id": "bar", "minutes": 240, "level": 5, "needs": {"ore": 5}}), json!({"id": "ring", "minutes": 300, "level": 10, "needs": {"bar": 1, "ruby": 1}})];
        catalog["recipes"].as_array_mut().unwrap().extend(recipes);
        catalog
    }

    #[test]
    fn a_part_that_is_missing_counts_with_the_time_to_make_it() {
        let (catalog, mut me, on) = (jeweller(), me(), config(|c| c.mine = true));
        let mut ring = |barn: Value| {
            me["barn"] = barn;
            Worth::new(&me, &catalog, &on).recipe(catalog["recipes"].as_array().unwrap().last().unwrap())
        };
        close(ring(json!({"bar": 1, "ruby": 1})), (540.0 - 200.0 - 100.0) / 300.75); // The bar could be sold instead
        close(ring(json!({"ruby": 1})), (540.0 - 5.0 * 20.0 - 100.0) / (300.75 + 240.75));
        me["mine"] = json!({"next_pick": {"needs": {"bar": 5}}});
        me["barn"] = json!({"bar": 5, "ruby": 1});
        let worth = Worth::new(&me, &catalog, &on);
        close(worth.recipe(&catalog["recipes"][5]), 340.0 / 541.5); // These bars are for the next pick
    }

    #[test]
    fn a_machine_earns_what_the_finds_become_in_it() {
        let (catalog, mut me, on) = (jeweller(), me(), config(|_| ()));
        let mut best = |barn: Value| {
            me["barn"] = barn;
            let worth = Worth::new(&me, &catalog, &on);
            (text(&worth.made.unwrap()["id"]).to_owned(), (worth.machine * 10_000.0).round())
        };
        assert_eq!(best(json!({"soil": 9, "ruby": 9, "ore": 4})), ("bread".to_owned(), 2410.0), "too little ore for a bar");
        assert_eq!(best(json!({"ore": 5})), ("bar".to_owned(), 4154.0));
        assert_eq!(best(json!({"ore": 5, "ruby": 1})), ("ring".to_owned(), 6279.0), "with the time for its bar");
    }

    #[test]
    fn a_pen_earns_what_the_season_the_nature_and_the_love_allow() {
        let (catalog, mut me) = (catalog(), me());
        let pen = |animal: &str, nature: &str, love: i64| json!({"animal": animal, "trait": nature, "love": love, "star": 1});
        me["pens"] = json!([pen("worm", "frail", 40), null, pen("sheep", "prolific", 40)]);
        let on = config(|c| c.treats = true);
        let worth = Worth::new(&me, &catalog, &on);
        close(worth.animal_now(&me["pens"][0]), 17.0 / (120.0 * 0.8593 / 1.3 + 0.75)); // 1.5 soil of 12 gold, and one portion of feed
        close(worth.animal_now(&me["pens"][2]), 46.0 / (360.0 * 0.8593 + 0.75));
        close(worth.pen, (worth.animal_now(&me["pens"][0]) + worth.animal_now(&me["pens"][2])) / 2.0);
        // Nature and season add up: a lazy sheep took 7.88 hours in summer.
        let mut summer = me.clone();
        (summer["season"]["index"], summer["perks"][2]["bonus"]) = (json!(1), json!(0.015));
        close(Worth::new(&summer, &catalog, &on).animal_now(&pen("sheep", "lazy", 0)), 38.0 / (7.88 * 60.0 + 0.75));
        // A new one lives through all seasons and soon grows fond.
        close(worth.animal_for_life(&json!({"kind": "worm"})), 15.8 / (120.0 * 0.8593 / 1.025 + 0.75));
        close(worth.animal_bought(&catalog["animals"][0]), 15.8 / (120.0 * 0.8593 / 1.025 + 0.75) - 27.0 / 14_400.0);
        let bare = config(|_| ());
        close(Worth::new(&me, &catalog, &bare).animal_for_life(&json!({"kind": "worm"})), 11.0 / (120.0 * 0.8593 / 1.025 + 0.75));
    }

    #[test]
    fn luck_and_a_proud_animal_add_to_a_harvest() {
        let (mut catalog, mut me, on) = (catalog(), me(), config(|_| ()));
        catalog["events"] = json!([{"id": "ranch", "bonus": "本周动物双倍产出概率 +5%"}]);
        let given = |me: &Value, nature: &str, love: i64| Worth::new(me, &catalog, &on).harvest_of(&json!({"animal": "sheep", "trait": nature, "love": love}));
        close(given(&me, "clingy", 100), 1.5);
        close(given(&me, "proud", 99), 1.495); // It gives more only when it is as fond as can be
        close(given(&me, "proud", 100), 1.8);
        close(given(&me, "lucky", 100), 1.5 * 1.05);
        me["event"] = json!({"id": "ranch"});
        close(given(&me, "lucky", 100), 1.5 * 1.1);
        me["pets"] = json!([{"id": "dragon", "level": 3}]);
        close(given(&me, "clingy", 100), 1.5 * 1.11);
    }

    #[test]
    fn tells_what_the_next_level_of_a_perk_adds_in_a_day() {
        let (catalog, mut me) = (catalog(), me());
        me["pens"] = json!([{"animal": "worm", "love": 0}]);
        let on = config(|c| c.deliver_orders = true);
        let gain = |id: &str, config: &Config| {
            let worth = Worth::new(&me, &catalog, config);
            worth.perk(me["perks"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap())
        };
        let (day, minutes) = (1440.0, 10.0 * 0.8 * 0.8395 + 0.75);
        close(gain("harvest", &on), 9.0 * day * 2.2 * 0.0179 / minutes);
        close(gain("soil", &on), 9.0 * day * 2.00476 * (1.0 / (8.0 * 0.8275 + 0.75) - 1.0 / minutes));
        let worm = |bonus: f64| 11.0 / (120.0 * (1.0 - bonus) / 1.3 + 0.75);
        close(gain("pasture", &on), day * (worm(0.1546) - worm(0.1407)));
        close(gain("trade", &on), 900.0 * 2.0 * 0.03);
        assert_eq!(gain("trade", &config(|_| ())), 0.0, "it only helps orders");
        assert_eq!(Worth::new(&me, &catalog, &on).perk(&json!({"id": "angler", "bonus": 0.1, "next_bonus": 0.2})), 0.0, "nobody can tell");
    }
}

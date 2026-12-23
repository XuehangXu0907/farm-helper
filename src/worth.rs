//! What the places of a farm earn in a minute: a plot, a machine and a pen. Everything else is measured against that.

use crate::bot::{Config, AUTO_CROP};
use crate::menu::{is_true, item_info, list, needs, number, text};
use crate::plan::{BREAD, MAX_PLANT_COST};
use serde_json::{json, Value};

/// Minutes from something being ready until the app has used its place again.
pub const GAP: f64 = 0.75;

const CORGI: f64 = 0.02; // Each level of this pet adds so much to a harvest
pub const DAY: f64 = 24.0 * 60.0; // Minutes
pub const ANIMAL_DAYS: f64 = 10.0; // What an animal lives at least
/// Crops count as equally good when they earn at most this part less than the best one.
const NEARLY: f64 = 0.1;
const YEAR: f64 = 4.0; // Seasons. An animal lives for about ten days, and a year of the game has twelve
/// What orders pay for each point of the daily limit, before the trade perk. The 27 orders seen so far paid 1.75 to 2.43.
const ORDER_PAY: f64 = 2.0;

/// One use of a plot, from sowing until it is free again.
pub struct Round {
    pub goods: f64,
    pub minutes: f64,
    /// Gold for the seed and the fertilizer.
    pub cost: f64,
}

#[derive(Clone, Copy)]
pub struct Worth<'a> {
    me: &'a Value,
    catalog: &'a Value,
    config: &'a Config,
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

impl<'a> Worth<'a> {
    pub fn new(me: &'a Value, catalog: &'a Value, config: &'a Config) -> Self {
        let mut worth = Worth { me, catalog, config, plot: 0.0, machine: 0.0, pen: 0.0, made: None };
        worth.plot = worth.filler().map_or(0.0, |crop| worth.crop(crop)).max(0.0);
        let open = list(&catalog["recipes"]).filter(|r| number(&r["level"]) <= number(&me["level"]));
        // Only crops can be grown for a machine at any time. What the animals give is worth a machine of its own.
        let made = open.filter_map(|recipe| {
            let parts = needs(&recipe["needs"]).map(|(item, count)| {
                let crop = worth.unlocked().find(|c| c["id"] == item.as_str())?;
                Some(count as f64 * worth.price(item).max(worth.grown(crop)))
            });
            let parts = parts.sum::<Option<f64>>()?;
            Some(((worth.price(text(&recipe["id"])) - parts) / (part(&recipe["minutes"]) + GAP), recipe))
        });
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

    /// How many are harvested for each one that stands on a plot.
    pub fn harvest(&self) -> f64 {
        let corgi = if self.config.pets || self.me["pet"] == "corgi" { with_id(&self.me["pets"], "corgi") } else { None };
        1.0 + self.bonus("harvest") + corgi.map_or(0.0, |pet| part(&pet["level"]) * CORGI)
    }

    fn goods(&self, crop: &Value) -> f64 {
        part(&crop["yield"]) * (1.0 + self.season(crop)) * self.harvest()
    }

    /// Minutes of growing without fertilizer, and what a bag of it saves.
    fn growing(&self, crop: &Value, soil: f64) -> (f64, f64) {
        let watered = self.config.water || is_true(&self.me["sprinkler"]);
        let water = if watered { self.catalog["water_cut"].as_f64().unwrap_or(0.2) } else { 0.0 };
        let minutes = part(&crop["minutes"]) * (1.0 - water) * (1.0 - soil);
        (minutes, (minutes * part(&self.catalog["fertilizer_cut"])).min(part(&self.catalog["fert_save_max"])))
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
        let plots = list(&self.me["plots"]).count() as i64;
        let affordable: Vec<_> = self.crops().into_iter().filter(|(c, _)| number(&c["seed"]) * plots <= MAX_PLANT_COST).collect();
        let best = affordable.first()?.1;
        let good = affordable.iter().filter(|(_, rate)| *rate >= best - best.abs() * NEARLY);
        good.map(|(crop, _)| *crop).min_by_key(|c| number(&c["minutes"]))
    }

    /// What it costs to grow one of these, with what the plot would earn in that time.
    pub fn grown(&self, crop: &Value) -> f64 {
        let round = self.round(crop);
        if round.goods > 0.0 { (round.cost + round.minutes * self.plot) / round.goods } else { f64::INFINITY }
    }

    /// Gold a minute of a machine with this recipe, when its parts could be sold instead.
    pub fn recipe(&self, recipe: &Value) -> f64 {
        let parts: f64 = needs(&recipe["needs"]).map(|(item, count)| count as f64 * self.price(item)).sum();
        (self.price(text(&recipe["id"])) - parts) / (part(&recipe["minutes"]) + GAP)
    }

    /// What an animal's product is worth: in the shop, or as a part of something better. The machine's time then costs as
    /// much as bread would have earned in it. The recipe is the something better.
    pub fn product(&self, product: &str) -> (f64, Option<&'a Value>) {
        let rare = |item: &str| self.catalog["ranch"]["rare_of"].as_object().is_some_and(|all| all.values().any(|r| r == item));
        let gain = |r: &Value, but: &str| {
            let parts: f64 = needs(&r["needs"]).filter(|(part, _)| *part != but).map(|(part, n)| n as f64 * self.usual(part)).sum();
            self.usual(text(&r["id"])) - parts
        };
        let minutes = |r: &Value| part(&r["minutes"]);
        let open = |r: &&Value| number(&r["level"]) <= number(&self.me["level"]) && minutes(r) > 0.0;
        let recipes = || list(&self.catalog["recipes"]).filter(open);
        let bread = recipes().find(|r| r["id"] == BREAD).map_or(0.0, |r| gain(r, "") / minutes(r));
        let made = recipes().filter(|r| self.config.make_goods && number(&r["needs"][product]) > 0);
        let made = made.filter(|r| !needs(&r["needs"]).any(|(part, _)| rare(part)));
        let made = made.map(|r| ((gain(r, product) - bread * minutes(r)) / number(&r["needs"][product]) as f64, Some(r)));
        made.fold((self.usual(product), None), |best, next| if next.0 > best.0 { next } else { best })
    }

    fn animal_info(&self, animal: &Value) -> Option<&'a Value> {
        with_id(&self.catalog["animals"], text(if animal["animal"].is_null() { &animal["kind"] } else { &animal["animal"] }))
    }

    /// How many goods one harvest of an animal brings on average.
    fn given(&self, animal: &Value, info: &Value, love: f64) -> f64 {
        let star = self.catalog["ranch"]["star_yield"][animal["star"].as_i64().unwrap_or(1).to_string()].as_f64().unwrap_or(1.0);
        part(&info["count"]) * star * nature(animal, info).0 + part(&self.catalog["love"]["extra"]) * love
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
        me["plots"] = json!([null, null, null, null, null, null, null, null]);
        assert_eq!(picked(&me), "rose");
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
        assert!(worth.recipe(recipe("ketchup")) > worth.machine, "it only looks better while there are carrots");
        close(worth.recipe(recipe("cake")), 85.0 / 10.75);
        close(worth.grown(crop(&catalog, "carrot")), (1.0 + (24.0 * 0.8395 + 0.75) * 0.26852) / (4.0 * 1.3658));
        assert_eq!([worth.price("bread"), worth.price("soil"), worth.price("nothing")], [11.0, 15.0, 0.0]);
        let mut cheap = catalog.clone();
        cheap["items"][3]["today"] = json!(8);
        assert_eq!(Worth::new(&me, &cheap, &on).price("bread"), 10.0, "the app waits for a better day");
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

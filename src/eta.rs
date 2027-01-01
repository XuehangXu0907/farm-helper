//! Estimates how long each open order takes and what it brings. All orders share the plots, animals and machines.

use crate::bot::Config;
use crate::menu::{is_true, list, needs, number, text};
use crate::plan::{BREAD, OWN_CROP_PLOTS};
use crate::worth::{self, Worth};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const GAP: f64 = worth::GAP * 60.0;
/// The gold that an order has to add for each point of the daily limit that it takes. The limit is full after five or six
/// orders and a new one comes after half an hour, so in a simulation it paid to wait for good ones. From 1.5 on, a farm
/// hardly delivered any.
pub const SHARE_WORTH: f64 = 1.0;
/// And this part of its pay has to be left over at least. Times are estimates, and a ship leaves without what is late.
const SPARE: f64 = 0.1;
/// Like `SHARE_WORTH` for an order that the game takes tomorrow at the earliest, before the trade perk's bonus. A swap costs
/// nothing until then, so only good ones stay. With a higher limit, a farm found hardly any in the simulation.
const WAIT_WORTH: f64 = 1.3;
/// So many seconds before the day ends, nothing waits any more for an order that is not complete.
const DAY_MARGIN: f64 = 600.0;
/// What ships pay, compared with the usual price. All 30 crates looked at so far paid exactly that.
pub const SHIP_PAYS: f64 = 1.5;
/// A crate takes at most so many pieces, and goods for up to this many times the square of the level in gold.
const CRATE_PIECES: i64 = 40;
const CRATE_VALUE: f64 = 1.4;

#[derive(Clone, Debug, PartialEq)]
pub enum Time {
    Now,
    /// Seconds from now.
    In(f64),
    /// It depends on what turns up while mining, diving or searching.
    Luck,
    /// This farm cannot produce the item with this id.
    Never(String),
}

impl Time {
    /// Whether that is early enough for a day that ends in so many seconds.
    pub fn is_today(&self, day: f64) -> bool {
        match self {
            Time::Now => true,
            Time::In(seconds) => *seconds < day - DAY_MARGIN,
            Time::Luck | Time::Never(_) => false,
        }
    }
}

/// The action that hands the goods over, and the slot or crate.
pub type Order = (&'static str, i64);

/// An open order or crate: how long it takes, and what it brings.
pub struct Served {
    pub order: Order,
    pub time: Time,
    /// Gold beyond what its goods, and the places for the missing ones, would bring without it.
    pub gain: f64,
    /// Gold a minute of each plot, machine and pen while it works for this order. Zero when the order needs none.
    pub rates: [f64; 3],
    /// How much of the daily limit it takes.
    pub share: f64,
    /// It would not be complete before the ship leaves.
    pub late: bool,
    pub worthwhile: bool,
    /// It could be complete today, but orders that add more use up what is left of the daily limit.
    pub tomorrow: bool,
    /// Handed over now, it would leave too little of the daily limit for smaller orders that are complete soon.
    pub last: bool,
}

struct Job<'a> {
    order: Order,
    wanted: Vec<(&'a str, i64)>,
    gold: f64,
    share: f64,
    /// Seconds until nobody takes the goods any more.
    deadline: Option<f64>,
}

/// What goods take from the farm, in the gold that this would bring on its own.
#[derive(Default)]
struct Taken {
    /// What is there already, seeds and fertilizer.
    goods: f64,
    /// What the plots, machines and pens would usually earn in the time that they are needed.
    places: [f64; 3],
    minutes: [f64; 3],
}

#[derive(Clone)]
struct Pen<'a> {
    product: &'a str,
    next: f64,
    every: f64,
    /// How many goods a harvest brings on average.
    count: f64,
    /// The fractions that add up to one more now and then.
    rest: f64,
    /// Gold a minute that it earns now.
    rate: f64,
}

#[derive(Clone)]
struct Farm<'a> {
    level: i64,
    catalog: &'a Value,
    worth: Worth<'a>,
    /// What grows on all plots that nothing else needs.
    filler: &'a str,
    now: f64,
    /// When how many of each item are there.
    supply: HashMap<&'a str, Vec<(f64, i64)>>,
    /// When each plot and machine is free.
    plots: Vec<f64>,
    machines: Vec<f64>,
    pens: Vec<Pen<'a>>,
}

fn entry<'a>(all: &'a Value, key: &str, id: &str) -> Option<&'a Value> {
    list(all).find(|entry| entry[key] == id)
}

fn earliest(places: &mut [f64]) -> Option<&mut f64> {
    places.iter_mut().min_by(|a, b| a.total_cmp(b))
}

impl<'a> Farm<'a> {
    fn new(game: &'a Value, catalog: &'a Value, config: &'a Config) -> Self {
        let (me, now) = (&game["me"], game["now"].as_f64().unwrap_or(0.0));
        let worth = Worth::new(me, catalog, config);
        let time = |value: &Value| value.as_f64().unwrap_or(now).max(now);
        let mut supply: HashMap<&str, Vec<(f64, i64)>> = HashMap::new();
        for (item, count) in needs(&me["barn"]).filter(|(_, count)| *count > 0) {
            supply.entry(item).or_default().push((now, count));
        }
        let mut plots = Vec::new();
        let mut parts: HashMap<&str, f64> = HashMap::new(); // The fractions of the harvests add up
        for plot in list(&me["plots"]) {
            let Some(crop) = plot["crop"].as_str() else {
                plots.push(now);
                continue;
            };
            let ready = time(&plot["ready_at"]);
            plots.push(ready);
            let more = parts.entry(crop).or_default();
            *more += number(&plot["left"]) as f64 * worth.harvest();
            let whole = (*more + 1e-6).floor();
            *more -= whole;
            supply.entry(crop).or_default().push((ready, whole as i64));
        }
        let mut machines = Vec::new();
        for slot in list(&me["workshop"]["slots"]) {
            let ready = if slot.is_object() { time(&slot["ready_at"]) } else { now };
            machines.push(ready);
            if slot.is_object() {
                supply.entry(text(&slot["recipe"])).or_default().push((ready, 1));
            }
        }
        let pens = list(&me["pens"]).filter(|p| p.is_object() && !is_true(&p["baby"])).filter_map(|pen| {
            let animal = entry(&catalog["animals"], "id", text(&pen["animal"]))?;
            let listed = animal["hours"].as_f64()? * 3600.0;
            let measured = pen["ready_at"].as_f64().zip(pen["fed_at"].as_f64()).map(|(ready, fed)| ready - fed);
            let every = measured.filter(|time| *time > 0.0).unwrap_or(listed);
            let next = if pen["ready_at"].is_null() { now + every } else { time(&pen["ready_at"]) };
            Some(Pen { product: text(&animal["product"]), next, every, count: worth.harvest_of(pen), rest: 0.0, rate: worth.animal_now(pen) })
        });
        let filler = worth.filler().map_or("", |crop| text(&crop["id"]));
        Farm { level: number(&me["level"]), catalog, worth, filler, now, pens: pens.collect(), supply, plots, machines }
    }

    fn total(&self, item: &str) -> i64 {
        self.supply.get(item).into_iter().flatten().map(|(_, count)| count).sum()
    }

    /// Why this many cannot be planned, if so.
    fn problem(&self, item: &str, count: i64) -> Option<Time> {
        let missing = count - self.total(item);
        if missing <= 0 || self.pens.iter().any(|p| p.product == item) {
            return None;
        }
        let never = || Some(Time::Never(item.to_owned()));
        if let Some(crop) = entry(&self.catalog["crops"], "id", item) {
            return if number(&crop["level"]) > self.level || self.plots.is_empty() { never() } else { None };
        }
        if let Some(recipe) = entry(&self.catalog["recipes"], "id", item) {
            if number(&recipe["level"]) > self.level || self.machines.is_empty() {
                return never();
            }
            let problems = needs(&recipe["needs"]).filter_map(|(part, each)| self.problem(part, each * missing));
            return problems.max_by_key(|p| matches!(p, Time::Never(_)));
        }
        // Pearls also come from diving.
        let only_from_animals = item != "pearl" && entry(&self.catalog["animals"], "product", item).is_some();
        if only_from_animals { never() } else { Some(Time::Luck) }
    }

    /// When the next batch is there, and how many it has. The place it takes is busy until then.
    fn produce(&mut self, item: &str) -> Option<(f64, i64)> {
        if let Some(pen) = self.pens.iter_mut().filter(|p| p.product == item).min_by(|a, b| a.next.total_cmp(&b.next)) {
            let ready = pen.next;
            pen.next += pen.every + GAP;
            pen.rest += pen.count;
            let whole = (pen.rest + 1e-6).floor();
            pen.rest -= whole;
            return Some((ready, whole as i64));
        }
        let catalog = self.catalog;
        if let Some(crop) = entry(&catalog["crops"], "id", item) {
            let round = self.worth.round(crop);
            let kept = if item == self.filler || self.feeds_ovens(item) { 0 } else { OWN_CROP_PLOTS };
            let usable = self.plots.len().saturating_sub(kept).max(1).min(self.plots.len());
            let free = earliest(&mut self.plots[..usable])?;
            *free += round.minutes * 60.0;
            return Some((*free, (round.goods.round() as i64).max(1)));
        }
        let recipe = entry(&catalog["recipes"], "id", item)?;
        let now = self.now;
        let parts = needs(&recipe["needs"]).map(|(part, each)| self.obtain(part, each)).fold(now, f64::max);
        let free = earliest(&mut self.machines)?;
        *free = free.max(parts) + self.worth.minutes(recipe) * 60.0 + GAP;
        Some((*free, 1))
    }

    fn feeds_ovens(&self, item: &str) -> bool {
        entry(&self.catalog["recipes"], "id", BREAD).is_some_and(|bread| number(&bread["needs"][item]) > 0)
    }

    /// Takes this many out of the supply, makes what is missing, and returns when all are there.
    fn obtain(&mut self, item: &'a str, count: i64) -> f64 {
        let (mut missing, mut at) = (count, self.now);
        loop {
            let supply = self.supply.entry(item).or_default();
            supply.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (time, left) in supply.iter_mut().filter(|(_, left)| *left > 0) {
                if missing == 0 {
                    break;
                }
                let taken = missing.min(*left);
                *left -= taken;
                missing -= taken;
                at = at.max(*time);
            }
            supply.retain(|(_, left)| *left > 0);
            if missing == 0 {
                return at;
            }
            let Some(batch) = self.produce(item) else { return at };
            self.supply.entry(item).or_default().push(batch);
        }
    }

    /// Adds up what these goods take. `left` is what the farm has or grows already, which could only be sold.
    fn take(&self, item: &'a str, count: i64, left: &mut HashMap<&'a str, i64>, taken: &mut Taken) {
        let there = left.entry(item).or_insert_with(|| self.total(item));
        let used = count.min(*there);
        *there -= used;
        taken.goods += used as f64 * self.worth.price(item);
        let missing = count - used;
        if missing <= 0 {
            return;
        }
        let sold = missing as f64 * self.worth.price(item);
        let pens: Vec<f64> = self.pens.iter().filter(|p| p.product == item).map(|p| p.rate).collect();
        if !pens.is_empty() {
            taken.places[2] += sold;
            taken.minutes[2] += sold * pens.len() as f64 / pens.iter().sum::<f64>().max(1e-6);
        } else if let Some(crop) = entry(&self.catalog["crops"], "id", item) {
            let round = self.worth.round(crop);
            let rounds = missing as f64 / round.goods.max(0.01);
            taken.goods += rounds * round.cost;
            taken.places[0] += rounds * round.minutes * self.worth.plot;
            taken.minutes[0] += rounds * round.minutes;
        } else if let Some(recipe) = entry(&self.catalog["recipes"], "id", item) {
            for (part, each) in needs(&recipe["needs"]) {
                self.take(part, each * missing, left, taken);
            }
            let minutes = missing as f64 * (self.worth.minutes(recipe) + worth::GAP);
            taken.places[1] += minutes * self.worth.machine;
            taken.minutes[1] += minutes;
        } else {
            taken.goods += sold;
        }
    }

    fn taken(&self, wanted: &[(&'a str, i64)]) -> Taken {
        let (mut left, mut taken) = (HashMap::new(), Taken::default());
        for (item, count) in wanted {
            self.take(item, *count, &mut left, &mut taken);
        }
        taken
    }

    fn time(&mut self, wanted: &[(&'a str, i64)]) -> Time {
        let problems = wanted.iter().filter_map(|(item, count)| self.problem(item, *count));
        if let Some(problem) = problems.max_by_key(|p| matches!(p, Time::Never(_))) {
            return problem;
        }
        let now = self.now;
        let ready = wanted.iter().map(|(item, count)| self.obtain(item, *count)).fold(now, f64::max);
        if ready > now { Time::In(ready - now) } else { Time::Now }
    }

    /// Serves the order whose places earn most, then the next one with what is left, as the app does.
    fn serve(&mut self, jobs: Vec<Job<'a>>) -> Vec<Served> {
        let judged = jobs.into_iter().map(|job| {
            let Taken { goods, places, minutes } = self.taken(&job.wanted);
            let usual: f64 = places.iter().sum();
            // How many times as much as usual the places earn that it still needs
            let factor = if usual > 0.0 { (job.gold - goods) / usual } else { f64::INFINITY };
            let rates = [0, 1, 2].map(|i| if places[i] > 0.0 { places[i] / minutes[i] * factor } else { 0.0 });
            (job.gold - goods - usual, factor, rates, job)
        });
        let (mut open, mut served): (Vec<_>, Vec<Served>) = (judged.collect(), Vec::new());
        while !open.is_empty() {
            let tried = open.iter().enumerate().map(|(i, (gain, factor, _, job))| {
                let mut after = self.clone();
                let time = after.time(&job.wanted);
                // Among those that need no places, the gold comes soonest from the first.
                let rank = match time {
                    Time::Now => (*factor, *gain),
                    Time::In(seconds) => (*factor, gain / (seconds / 60.0).max(1.0)),
                    Time::Luck | Time::Never(_) => (f64::NEG_INFINITY, f64::NEG_INFINITY),
                };
                (i, after, time, rank)
            });
            let best = tried.min_by(|(_, _, _, a), (_, _, _, b)| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
            let Some((i, after, time, _)) = best else { break };
            let (gain, _, rates, Job { order, gold, share, deadline, .. }) = open.remove(i);
            let late = deadline.is_some_and(|end| match time {
                Time::Now => false,
                Time::In(seconds) => seconds > end,
                Time::Luck | Time::Never(_) => true,
            });
            let gain = if late { gain - gold } else { gain };
            // What is complete already only has to bring more than the shop.
            let enough = (share * SHARE_WORTH).max(gold * SPARE);
            let worthwhile = !late && (gain >= enough || time == Time::Now && gain > 0.0);
            // The farm makes nothing for a crate that misses the ship, nor for a daily order that does not pay.
            let left_out = late || order.0 == "deliver_daily" && !worthwhile && time != Time::Now;
            if !left_out {
                *self = after;
            }
            served.push(Served { order, time, gain, rates, share, late, worthwhile, tomorrow: false, last: false });
        }
        served
    }
}

fn orders(me: &Value) -> Vec<Job<'_>> {
    let daily = list(&me["daily"]).filter(|o| !is_true(&o["done"])).map(|o| ("deliver_daily", o));
    let normal = list(&me["orders"]).filter(|o| is_true(&o["ready"])).map(|o| ("deliver", o));
    let all = daily.chain(normal).map(|(action, o)| Job {
        order: (action, number(&o["slot"])),
        wanted: needs(&o["items"]).map(|(item, count)| (item.as_str(), count)).collect(),
        gold: number(&o["gold"]) as f64,
        share: if action == "deliver" { number(&o["value"]) as f64 } else { 0.0 },
        deadline: None,
    });
    all.collect()
}

fn crates(me: &Value, now: f64) -> Vec<Job<'_>> {
    if !is_true(&me["ship"]["here"]) {
        return Vec::new();
    }
    let open = list(&me["ship"]["crates"]).enumerate().filter(|(_, c)| !is_true(&c["done"]));
    let all = open.map(|(i, c)| Job {
        order: ("ship_load", i as i64),
        wanted: vec![(text(&c["item"]), number(&c["n"]))],
        gold: number(&c["gold"]) as f64,
        share: 0.0,
        deadline: Some(me["ship"]["leave_at"].as_f64().map_or(f64::INFINITY, |at| at - now)),
    });
    all.collect()
}

pub fn position(served: &[Served], action: &str, slot: i64) -> Option<usize> {
    served.iter().position(|s| s.order.0 == action && s.order.1 == slot)
}

pub fn find<'a>(served: &'a [Served], action: &str, slot: i64) -> Option<&'a Served> {
    position(served, action, slot).map(|i| &served[i])
}

/// Whether the game takes no more orders today.
pub fn used_up(me: &Value) -> bool {
    me["day_value_left"].as_f64().is_some_and(|left| left <= 0.0)
}

/// The gold that an order has to add for each point of the daily limit to be kept for the next day.
pub fn wait_worth(me: &Value) -> f64 {
    let bonus = entry(&me["perks"], "id", "trade").and_then(|perk| perk["bonus"].as_f64());
    WAIT_WORTH * (1.0 + bonus.unwrap_or(0.0))
}

/// Shares out what is left of the daily limit among the orders that can be complete today. Those that add most for each point
/// come first. The game takes an order as long as anything is left, so the largest one goes last and may go over the limit.
fn share_day(mut orders: Vec<&mut Served>, mut left: f64) {
    let fit = |shares: &[f64], left: f64| shares.iter().sum::<f64>() - shares.iter().copied().fold(0.0, f64::max) < left;
    let yields = |order: &Served| order.gain / order.share;
    orders.sort_by(|a, b| yields(b).total_cmp(&yields(a)));
    let mut shares = Vec::new();
    for order in &mut orders {
        shares.push(order.share);
        order.tomorrow = !fit(&shares, left);
        if order.tomorrow {
            shares.pop();
        }
    }
    orders.retain(|order| !order.tomorrow);
    // Complete ones first, from the smallest on.
    orders.sort_by(|a, b| (a.time != Time::Now).cmp(&(b.time != Time::Now)).then(a.share.total_cmp(&b.share)));
    shares = orders.iter().map(|order| order.share).collect();
    let mut i = 0;
    for order in orders {
        let share = shares.remove(i);
        order.last = !shares.is_empty() && !fit(&shares, left - share);
        if order.time == Time::Now && !order.last {
            left -= share; // It is handed over now
        } else {
            shares.insert(i, share);
            i += 1;
        }
    }
}

/// A crate that the next ship may ask for.
pub struct Load {
    pub count: i64,
    /// Whether it is worth filling ahead. The last crate of anything else only stays when it is there.
    pub pays: bool,
}

/// Every open order and crate, in the order in which the farm serves them. Orders come before the ship, and those for
/// tomorrow after those for today.
pub fn serve(game: &Value, catalog: &Value, config: &Config) -> Vec<Served> {
    all_served(Farm::new(game, catalog, config), game, config)
}

/// The same together with the crates for the next ship.
pub fn serve_and_load(game: &Value, catalog: &Value, config: &Config) -> (Vec<Served>, BTreeMap<String, Load>) {
    let farm = Farm::new(game, catalog, config);
    let ships = loads(farm.clone(), config);
    (all_served(farm, game, config), ships)
}

fn all_served<'a>(mut farm: Farm<'a>, game: &'a Value, config: &Config) -> Vec<Served> {
    let me = &game["me"];
    let mut served = farm.serve(orders(me));
    // Only what is complete before the day ends takes something of today's limit, and what is swapped takes nothing.
    let day = game["day_end"].as_f64().map_or(f64::INFINITY, |end| end - farm.now);
    let counts = |order: &Served| order.order.0 == "deliver" && (order.worthwhile || !config.skip_orders);
    let today = |order: &&mut Served| counts(order) && order.time.is_today(day);
    share_day(served.iter_mut().filter(today).collect(), me["day_value_left"].as_f64().unwrap_or(f64::INFINITY));
    for order in served.iter_mut().filter(|s| s.order.0 == "deliver" && (s.tomorrow || used_up(me))) {
        order.worthwhile &= order.gain >= order.share * wait_worth(me);
    }
    served.sort_by_key(|order| order.tomorrow);
    let mut crates = farm.serve(crates(me, farm.now));
    // The bonus for a full ship can make up for the crates that are not worth it alone. The others bring their gold anyway.
    let bonus = number(&me["ship"]["bonus"]) as f64;
    let poor = crates.iter().filter(|load| !load.worthwhile);
    let (gain, pay) = poor.fold((bonus, bonus), |(gain, pay), load| {
        (gain + load.gain, pay + number(&me["ship"]["crates"][load.order.1 as usize]["gold"]) as f64)
    });
    if gain >= pay * SPARE && crates.iter().all(|load| !load.late) {
        crates.iter_mut().for_each(|load| load.worthwhile = true);
    }
    served.append(&mut crates);
    served
}

/// Everything that the next ship may ask for, if the app loads it. Nobody knows what that will be, and the ship does not stay
/// long enough to make a whole crate then. What the own animals give always waits for it, and what the plots and machines make
/// when the ship pays clearly more than they earn otherwise.
fn loads(mut farm: Farm, config: &Config) -> BTreeMap<String, Load> {
    let first = farm.catalog["ship"]["level"].as_i64();
    if !config.deliver_orders || first.is_none_or(|first| farm.level < first) {
        return BTreeMap::new();
    }
    farm.supply.clear(); // What is there could be sold as well, so everything counts as made anew
    let most = CRATE_VALUE * (farm.level * farm.level) as f64;
    let own: BTreeSet<&str> = farm.pens.iter().map(|pen| pen.product).collect();
    let load = |item| {
        let usual = farm.worth.usual(item);
        let count = if usual > 0.0 { ((most / usual) as i64).min(CRATE_PIECES) } else { 0 };
        if count < 1 || farm.problem(item, count).is_some() {
            return None;
        }
        let (Taken { goods, places, .. }, pay) = (farm.taken(&[(item, count)]), SHIP_PAYS * usual * count as f64);
        let pays = own.contains(item) || pay - goods - places.iter().sum::<f64>() >= pay * SPARE;
        Some((item.to_owned(), Load { count, pays }))
    };
    let made = list(&farm.catalog["crops"]).chain(list(&farm.catalog["recipes"])).map(|entry| text(&entry["id"]));
    made.chain(own.iter().copied()).filter_map(load).collect()
}

/// How many seconds these goods take when nothing else needs them first, and the gold given up for them.
pub fn alone(game: &Value, catalog: &Value, config: &Config, item: &str, count: i64) -> Option<(f64, f64)> {
    let mut farm = Farm::new(game, catalog, config);
    let Taken { goods, places, .. } = farm.taken(&[(item, count)]);
    let cost = goods + places.iter().sum::<f64>();
    match farm.time(&[(item, count)]) {
        Time::Now => Some((0.0, cost)),
        Time::In(seconds) => Some((seconds, cost)),
        Time::Luck | Time::Never(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Value {
        json!({"crops": [{"id": "wheat", "level": 1, "minutes": 10, "yield": 2}, {"id": "carrot", "level": 1, "minutes": 30, "yield": 3},
                         {"id": "melon", "level": 9, "minutes": 60, "yield": 3}],
               "recipes": [{"id": "bread", "level": 3, "minutes": 20.0, "needs": {"wheat": 6}},
                           {"id": "melon_jam", "level": 3, "minutes": 20.0, "needs": {"melon": 2}},
                           {"id": "bar", "level": 3, "minutes": 60.0, "needs": {"copper_ore": 5}}],
               "animals": [{"id": "duck", "product": "duck_egg", "hours": 3, "count": 1}, {"id": "cow", "product": "milk", "hours": 8, "count": 2}]})
    }

    /// The same with prices. A plot earns one gold in 8.75 minutes, and a machine four in 20.75.
    fn priced() -> Value {
        let mut catalog = catalog();
        catalog["items"] = json!([{"id": "wheat", "today": 1}, {"id": "carrot", "today": 1}, {"id": "melon", "today": 1}, {"id": "bread", "today": 10}, {"id": "milk", "today": 20}]);
        for (i, seed) in [1, 2, 3].into_iter().enumerate() {
            catalog["crops"][i]["seed"] = json!(seed);
        }
        catalog
    }

    fn order(slot: i64, value: i64, gold: i64, items: Value) -> Value {
        json!({"slot": slot, "ready": true, "value": value, "gold": gold, "items": items})
    }

    fn served(me: Value, catalog: &Value) -> Vec<Served> {
        serve(&json!({"now": 1000.0, "me": me}), catalog, &Config { crop: "wheat".into(), ..Default::default() })
    }

    fn time(me: Value, items: Value) -> Time {
        let mut me = me;
        me["level"] = json!(5);
        me["orders"] = json!([order(1, 0, 0, items)]);
        served(me, &catalog()).remove(0).time
    }

    fn minutes(time: &Time) -> f64 {
        let Time::In(seconds) = time else { panic!("{time:?}") };
        (seconds / 60.0).round()
    }

    fn close(found: f64, expected: f64) {
        assert!((found - expected).abs() < 0.001, "{found} instead of {expected}");
    }

    #[test]
    fn adds_up_growing_animals_and_machines() {
        let plots = json!([null, null, null, null]);
        assert_eq!(time(json!({"barn": {"carrot": 5}}), json!({"carrot": 5})), Time::Now);
        // Two of the four plots are kept for wheat, so six carrots take one round and nine take two.
        assert_eq!(minutes(&time(json!({"plots": plots}), json!({"carrot": 6}))), 25.0);
        assert_eq!(minutes(&time(json!({"plots": plots}), json!({"carrot": 9}))), 50.0);
        // Six wheat need three plots, then the bread bakes.
        let shop = json!({"slots": [null]});
        assert_eq!(minutes(&time(json!({"plots": plots, "workshop": shop}), json!({"bread": 1}))), 30.0);
        // One egg is ready in an hour, the next three hours after it.
        let pens = json!([{"animal": "duck", "fed_at": 1000.0 - 7200.0, "ready_at": 4600.0}]);
        assert_eq!(minutes(&time(json!({"pens": pens}), json!({"duck_egg": 1}))), 60.0);
        assert_eq!(minutes(&time(json!({"pens": pens}), json!({"duck_egg": 2}))), 241.0);
    }

    #[test]
    fn counts_on_what_love_stars_and_nature_add_to_a_harvest() {
        let mut catalog = catalog();
        (catalog["love"], catalog["ranch"]) = (json!({"extra": 0.5}), json!({"star_yield": {"1": 1.0, "2": 1.25}}));
        let last_of = |count: i64, love: i64, star: i64, nature: &str| {
            let duck = json!({"animal": "duck", "fed_at": 1000.0 - 7200.0, "ready_at": 4600.0, "love": love, "star": star, "trait": nature});
            minutes(&served(json!({"level": 5, "pens": [duck], "orders": [order(1, 0, 0, json!({"duck_egg": count}))]}), &catalog).remove(0).time)
        };
        // The first harvest is there in an hour, and each one after it takes three more.
        let harvests = [60.0, 241.0, 422.0, 602.0];
        assert_eq!(last_of(4, 0, 1, "clingy"), harvests[3], "one each time");
        assert_eq!(last_of(4, 60, 1, "glutton"), harvests[2], "one and a half, because love adds 0.3 and its nature 0.2");
        assert_eq!(last_of(5, 0, 2, "clingy"), harvests[3], "a quarter more with two stars");
    }

    #[test]
    fn counts_on_the_real_harvest_and_growing_time() {
        let plot = json!({"crop": "carrot", "left": 3, "planted_at": 0.0, "ready_at": 1600.0});
        let me = json!({"plots": [plot, plot, plot, null, null], "perks": [{"id": "harvest", "bonus": 0.25}, {"id": "soil", "bonus": 0.5}]});
        assert_eq!(minutes(&time(me.clone(), json!({"carrot": 11}))), 10.0, "three plots with 3.75 each");
        assert_eq!(minutes(&time(me.clone(), json!({"carrot": 12}))), 23.0, "one more round of 12 and three quarters, because two plots are kept for wheat");
        assert_eq!(minutes(&time(me, json!({"wheat": 5}))), 5.0, "two empty plots are enough, in half the time");
    }

    #[test]
    fn tells_what_cannot_be_made() {
        let me = |barn: Value| json!({"barn": barn, "plots": [null], "workshop": {"slots": [null]}});
        let never = |item: &str| Time::Never(item.into());
        assert_eq!(time(me(json!({})), json!({"wheat": 2, "melon": 1})), never("melon"));
        assert_eq!(time(me(json!({"melon": 1})), json!({"melon": 1})), Time::Now, "a stolen one is enough");
        assert_eq!(time(me(json!({})), json!({"melon_jam": 1})), never("melon"), "a part is missing");
        assert_eq!(minutes(&time(me(json!({"melon": 2})), json!({"melon_jam": 1}))), 21.0);
        assert_eq!(time(me(json!({})), json!({"milk": 1})), never("milk"), "no cow");
        assert_eq!(time(me(json!({})), json!({"bar": 1})), Time::Luck);
        assert_eq!(time(me(json!({})), json!({"bar": 1, "milk": 1})), never("milk"));
        assert_eq!(time(json!({"barn": {"wheat": 9}}), json!({"bread": 1})), never("bread"), "no machine");
    }

    #[test]
    fn orders_share_the_farm() {
        let me = json!({"level": 5, "barn": {"carrot": 4}, "plots": [null, null, null],
            "orders": [order(0, 0, 9, json!({"carrot": 6})), order(1, 0, 12, json!({"carrot": 4})), order(2, 0, 9, json!({"carrot": 3}))],
            "ship": {"here": true, "crates": [{"item": "melon", "n": 9, "done": false}, {"item": "wheat", "n": 2, "done": true}]}});
        let found = served(me, &priced());
        let of = |action: &str, slot: i64| &find(&found, action, slot).unwrap().time;
        assert_eq!(*of("deliver", 1), Time::Now, "the barn covers this one");
        assert_eq!(minutes(of("deliver", 2)), 25.0, "the small one goes first");
        assert_eq!(minutes(of("deliver", 0)), 74.0, "after the small one");
        assert_eq!(*of("ship_load", 0), Time::Never("melon".into()));
        assert_eq!(found.len(), 4);
    }

    #[test]
    fn compares_the_places_an_order_needs_with_what_they_usually_earn() {
        let shop = json!({"slots": [null]});
        let cow = json!([{"animal": "cow", "fed_at": 900.0, "ready_at": 9000.0}]);
        let judge = |gold: i64, barn: Value, items: Value| {
            let me = json!({"level": 5, "barn": barn, "plots": [null, null, null], "workshop": shop, "pens": cow, "orders": [order(0, 0, gold, items)]});
            served(me, &priced()).remove(0)
        };
        let (plot, machine) = (1.0 / 8.75, 4.0 / 20.75);
        // Nine carrots take three plots for 24.75 minutes each, and seeds of two gold.
        let carrots = judge(40, json!({}), json!({"carrot": 9}));
        close(carrots.gain, 40.0 - 6.0 - 74.25 * plot);
        close(carrots.rates[0], 34.0 / 74.25);
        assert_eq!(carrots.rates[1..], [0.0, 0.0]);
        // The wheat for the bread is there, so it could only be sold.
        let bread = judge(40, json!({"wheat": 6}), json!({"bread": 1}));
        close(bread.gain, 40.0 - 6.0 - 20.75 * machine);
        close(bread.rates[1], 34.0 / 20.75);
        assert_eq!((bread.rates[0], bread.rates[2]), (0.0, 0.0));
        // Milk sells for 20 anyway. Half of what the order wants is there.
        let milk = judge(100, json!({"milk": 1}), json!({"milk": 2}));
        close(milk.gain, 60.0);
        // A cow gives two for 20 in eight hours, and this order pays four times as much for the milk.
        close(milk.rates[2], 4.0 * 40.0 / 480.75);
        assert_eq!(milk.rates[..2], [0.0, 0.0]);
        let there = judge(100, json!({"milk": 2}), json!({"milk": 2}));
        assert_eq!((there.gain, there.rates), (60.0, [0.0; 3]));
        // An order can need all of them. Then each of their minutes earns as many times more.
        let all = judge(200, json!({}), json!({"bread": 1, "milk": 2, "carrot": 1}));
        for (rate, usual) in all.rates.iter().zip([plot, machine, 40.0 / 480.75]) {
            close(rate / usual, all.rates[0] / plot);
        }
        // The same wheat cannot be sold and baked.
        close(judge(40, json!({"wheat": 6}), json!({"bread": 1, "wheat": 6})).gain, 40.0 - 12.0 - 20.75 * machine);
    }

    #[test]
    fn the_order_whose_places_earn_most_comes_first() {
        let first = |barn: Value, orders: Value| {
            let me = json!({"level": 5, "barn": barn, "plots": [null, null, null], "orders": orders});
            served(me, &priced()).iter().map(|s| s.order.1).collect::<Vec<_>>()
        };
        let orders = json!([order(0, 0, 90, json!({"carrot": 30})), order(1, 0, 30, json!({"carrot": 3})), order(2, 0, 900, json!({"melon": 1}))]);
        assert_eq!(first(json!({}), orders), [1, 0, 2], "less gold in all, but more for each minute of a plot. Nobody knows when the last one comes");
        let complete = json!([order(0, 0, 20, json!({"carrot": 3})), order(1, 0, 90, json!({"carrot": 3}))]);
        assert_eq!(first(json!({"carrot": 3}), complete), [1, 0], "both are complete, but there are three carrots");
    }

    #[test]
    fn an_order_has_to_be_worth_its_share_of_the_day() {
        let worthwhile = |value: i64, gold: i64, carrots: i64| {
            let me = json!({"level": 5, "barn": {"carrot": carrots}, "plots": [null, null, null], "orders": [order(0, value, gold, json!({"carrot": 9}))]});
            let found = served(me, &priced()).remove(0);
            (found.worthwhile, found.gain.round())
        };
        assert_eq!(worthwhile(9, 24, 0), (true, 10.0));
        assert_eq!(worthwhile(9, 23, 0), (false, 9.0), "a little under nine");
        assert_eq!(worthwhile(9, 13, 0), (false, -1.0));
        assert_eq!(worthwhile(9, 10, 9), (true, 1.0), "a complete one is always worth handing over");
        assert_eq!(worthwhile(9, 9, 9), (false, 0.0), "but the shop pays as much");
        let daily = |gold: i64| {
            let me = json!({"level": 5, "plots": [null, null, null], "daily": [order(0, 9, gold, json!({"carrot": 9}))]});
            served(me, &priced()).remove(0).worthwhile
        };
        // They do not count for the day, but a tenth of the pay has to be left over. The plots bring 14.5 gold anyway.
        assert!(daily(17) && !daily(16));
    }

    #[test]
    fn orders_beyond_the_daily_limit_wait_for_the_next_day() {
        let waiting = |left: Value, first: i64, swap: bool| {
            let carrots = |slot: i64, gold: i64| order(slot, 9, gold, json!({"carrot": 9}));
            let me = json!({"level": 5, "plots": [null, null, null], "day_value_left": left, "orders": [carrots(0, first), carrots(1, 60), carrots(2, 40)]});
            let config = Config { crop: "wheat".into(), skip_orders: swap, ..Default::default() };
            let found = serve(&json!({"now": 1000.0, "me": me}), &priced(), &config);
            found.iter().filter(|s| s.tomorrow).map(|s| s.order.1).collect::<Vec<_>>()
        };
        assert_eq!(waiting(json!(10), 80, true), [2], "the last one of a day may go over the limit");
        assert_eq!(waiting(json!(9), 80, true), [1, 2]);
        assert_eq!(waiting(json!(0), 80, true), [0, 1, 2]);
        assert!(waiting(Value::Null, 80, true).is_empty());
        assert!(waiting(json!(10), 16, true).is_empty(), "the first one is swapped, so it takes nothing of the day");
        assert_eq!(waiting(json!(10), 16, false), [0], "without swapping it is only the last one");
    }

    #[test]
    fn orders_that_last_beyond_the_day_start_at_once() {
        let waiting = |hours: f64, carrots: i64| {
            let me = json!({"level": 5, "plots": [null, null, null], "day_value_left": 0, "barn": {"carrot": carrots}, "orders": [order(0, 9, 80, json!({"carrot": 9}))]});
            let game = json!({"now": 1000.0, "day_end": 1000.0 + hours * 3600.0, "me": me});
            serve(&game, &priced(), &Config { crop: "wheat".into(), ..Default::default() })[0].tomorrow
        };
        assert!(waiting(2.0, 0), "it would be complete today, when the game takes no more orders");
        assert!(!waiting(0.1, 0), "it is complete tomorrow at the earliest");
        assert!(waiting(0.1, 9), "it is complete, but has to wait");
    }

    #[test]
    fn the_limit_goes_to_the_orders_that_add_most_for_each_point() {
        // One is complete and adds 25 gold for 20 points. The other one adds 65 for nine, but needs 74 minutes.
        let orders = json!([order(0, 20, 45, json!({"milk": 1})), order(1, 9, 80, json!({"carrot": 9}))]);
        let judged = |left: i64, minutes: f64| {
            let me = json!({"level": 5, "plots": [null, null, null], "day_value_left": left, "barn": {"milk": 1}, "orders": orders});
            let game = json!({"now": 1000.0, "day_end": 1000.0 + minutes * 60.0, "me": me});
            let found = serve(&game, &priced(), &Config { crop: "wheat".into(), ..Default::default() });
            found.iter().map(|s| (s.order.1, s.tomorrow, s.last)).collect::<Vec<_>>()
        };
        assert_eq!(judged(9, 900.0), [(1, false, false), (0, true, false)], "only the better one gets in, and the farm serves it first");
        assert_eq!(judged(10, 900.0), [(0, false, true), (1, false, false)], "the large one goes last, when a single point is left");
        assert_eq!(judged(20, 900.0), [(0, false, true), (1, false, false)]);
        assert_eq!(judged(21, 900.0), [(0, false, false), (1, false, false)], "there is something left after both");
        assert_eq!(judged(10, 85.0), [(0, false, true), (1, false, false)]);
        assert_eq!(judged(10, 84.0), [(0, false, false), (1, false, false)], "too late for the carrots, so nothing waits for them");
    }

    #[test]
    fn an_order_that_waits_for_tomorrow_has_to_be_a_good_one() {
        // Nine carrots cost 14.5 gold in all, or nine when they are there. The order takes nine points.
        let judge = |orders: Value, left: i64, carrots: i64, trade: f64, day: f64| {
            let me = json!({"level": 5, "barn": {"carrot": carrots}, "plots": [null, null, null], "day_value_left": left,
                "perks": [{"id": "trade", "bonus": trade}], "orders": orders});
            let game = json!({"now": 1000.0, "day_end": 1000.0 + day, "me": me});
            let found = serve(&game, &priced(), &Config { crop: "wheat".into(), ..Default::default() });
            let last = found.iter().max_by_key(|s| s.order.1).unwrap();
            (last.tomorrow, last.worthwhile)
        };
        let one = |gold: i64| json!([order(0, 9, gold, json!({"carrot": 9}))]);
        let day = 90_000.0;
        assert_eq!([24, 23].map(|gold| judge(one(gold), 1, 0, 0.0, day)), [(false, true), (false, false)], "nine gold are enough today");
        assert_eq!([27, 26].map(|gold| judge(one(gold), 0, 0, 0.0, day)), [(true, true), (true, false)], "and 11.7 for tomorrow");
        assert_eq!([31, 30].map(|gold| judge(one(gold), 0, 0, 0.4, day)), [(true, true), (true, false)], "all orders pay more, so 16.4");
        assert_eq!(judge(one(10), 1, 9, 0.0, day), (false, true), "what is complete is handed over for any gain");
        assert_eq!([21, 20].map(|gold| judge(one(gold), 0, 9, 0.0, day)), [(true, true), (true, false)], "but it is not kept for any");
        assert_eq!([27, 26].map(|gold| judge(one(gold), 0, 0, 0.0, 900.0)), [(false, true), (false, false)], "one that lasts longer than the day");
        let two = |gold: i64| json!([order(0, 9, 80, json!({"carrot": 9})), order(1, 9, gold, json!({"carrot": 9}))]);
        assert_eq!([27, 26].map(|gold| judge(two(gold), 5, 0, 0.0, day)), [(true, true), (true, false)], "a better one takes the rest of the day");
    }

    #[test]
    fn a_crate_has_to_earn_more_than_the_farm_without_it() {
        let lost = |ship: Value| {
            let me = json!({"level": 9, "barn": {"carrot": 30}, "plots": [null, null, null, null], "ship": ship});
            let found = served(me, &priced());
            found.iter().filter(|s| !s.worthwhile).map(|s| s.order).collect::<Vec<_>>()
        };
        // Nine melons block a plot for 146 minutes and cost 9 gold of seeds.
        let ship = |gold: i64, bonus: i64, minutes: f64| json!({"here": true, "leave_at": 1000.0 + minutes * 60.0, "bonus": bonus,
            "crates": [{"item": "melon", "n": 9, "gold": gold}, {"item": "carrot", "n": 30, "gold": 40}]});
        assert_eq!(lost(ship(10, 0, 900.0)), [("ship_load", 0)]);
        // With what the plot would earn meanwhile that makes 25.7.
        assert_eq!(lost(ship(28, 0, 900.0)), [("ship_load", 0)], "two gold more are not worth the risk that the ship leaves without them");
        assert!(lost(ship(29, 0, 900.0)).is_empty());
        assert!(lost(ship(10, 20, 900.0)).is_empty(), "the bonus pays for it");
        assert_eq!(lost(ship(10, 17, 900.0)), [("ship_load", 0)], "the bonus only just pays for it");
        assert_eq!(lost(ship(18, 5, 900.0)), [("ship_load", 0)], "the carrots bring their gold without the melons, too");
        assert_eq!(lost(ship(90, 50, 30.0)), [("ship_load", 0)], "too late");
    }

    #[test]
    fn a_daily_order_that_does_not_pay_leaves_its_places_to_the_ship() {
        let crate_of = |mut me: Value| {
            (me["level"], me["plots"]) = (json!(5), json!([null]));
            me["ship"] = json!({"here": true, "leave_at": 1000.0 + 3600.0, "crates": [{"item": "carrot", "n": 3, "gold": 90}]});
            let served = served(me, &priced());
            let found = find(&served, "ship_load", 0).unwrap();
            (found.late, found.time == Time::Now)
        };
        let carrots = |gold: i64, count: i64| json!([order(0, 9, gold, json!({"carrot": count}))]);
        assert_eq!(crate_of(json!({})), (false, false), "they grow in 25 minutes");
        assert_eq!(crate_of(json!({"daily": carrots(90, 9)})), (true, false), "this one takes the plot first, for 74 minutes");
        assert_eq!(crate_of(json!({"daily": carrots(9, 9)})), (false, false), "nobody grows anything for this one");
        assert_eq!(crate_of(json!({"orders": carrots(9, 9)})), (true, false), "the app works on these until they are swapped");
        assert_eq!(crate_of(json!({"daily": carrots(3, 3), "barn": {"carrot": 3}})), (false, false), "a complete one is handed over anyway");
    }

    #[test]
    fn a_crate_of_everything_that_ships_pay_well_for_should_be_ready() {
        let mut catalog = priced();
        catalog["ship"] = json!({"level": 4});
        let ready = |level: i64, cow: bool, deliver_orders: bool| {
            let pens = if cow { json!([{"animal": "cow", "fed_at": 900.0, "ready_at": 9000.0}]) } else { json!([null]) };
            let me = json!({"level": level, "barn": {"bread": 1}, "plots": [null], "workshop": {"slots": [null]}, "pens": pens});
            let config = Config { crop: "wheat".into(), deliver_orders, ..Default::default() };
            let (_, all) = serve_and_load(&json!({"now": 1000.0, "me": me}), &catalog, &config);
            let word = |(item, load): (&String, &Load)| format!("{item} {}{}", load.count, if load.pays { "" } else { " if there" });
            all.iter().map(word).collect::<Vec<_>>().join(", ")
        };
        // Carrots cost the plots more than the ship pays. Nobody can count on ore for a bar.
        assert_eq!(ready(5, true, true), "bread 3, carrot 35 if there, milk 1, wheat 35", "goods for up to 35 gold");
        assert_eq!(ready(5, false, true), "bread 3, carrot 35 if there, wheat 35", "no cow");
        let most = "bread 11, carrot 40 if there, melon 40 if there, milk 5, wheat 40";
        assert_eq!(ready(9, true, true), most, "up to 113 gold, but never more than 40 pieces");
        assert_eq!(ready(3, true, true), "", "no ship comes yet");
        assert_eq!(ready(5, true, false), "", "the player loads the ships");
    }

    #[test]
    fn a_crate_of_what_the_own_animals_give_is_always_ready() {
        let mut catalog = priced();
        (catalog["ship"], catalog["items"][4]) = (json!({"level": 4}), json!({"id": "milk", "base": 20, "today": 29}));
        catalog["items"].as_array_mut().unwrap().push(json!({"id": "cheese", "today": 20}));
        catalog["recipes"].as_array_mut().unwrap().push(json!({"id": "cheese", "level": 3, "minutes": 20.0, "needs": {"milk": 1}}));
        let pens = json!([{"animal": "cow", "fed_at": 900.0, "ready_at": 9000.0}]);
        let game = json!({"now": 1000.0, "me": {"level": 5, "plots": [null], "workshop": {"slots": [null]}, "pens": pens}});
        let config = Config { crop: "wheat".into(), deliver_orders: true, ..Default::default() };
        let (_, all) = serve_and_load(&game, &catalog, &config);
        assert!(all["milk"].pays, "even on a day when the shop pays nearly as much as the 30 gold of a ship");
        assert!(!all["cheese"].pays, "a machine made this of it, and 30 gold are less than the milk and its time are worth");
    }

    /// Shows what comes out for saved game states: FARM_TEST_STATES=file,file cargo test -- --ignored --nocapture saved_farms
    #[test]
    #[ignore]
    fn serves_saved_farms() {
        for file in std::env::var("FARM_TEST_STATES").unwrap().split(',') {
            let game: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
            let config = Config { crop: "wheat".into(), pets: !file.ends_with("2.json"), make_goods: true, treats: true, deliver_orders: true, ..Default::default() };
            let worth = Worth::new(&game["me"], &game["catalog"], &config);
            println!("{file}: plot {:.4} machine {:.4} pen {:.4}", worth.plot, worth.machine, worth.pen);
            for Served { order, time, gain, rates, share, late, worthwhile, tomorrow, last } in serve(&game, &game["catalog"], &config) {
                let time = if let Time::In(s) = &time { format!("{:.0} minutes", s / 60.0) } else { format!("{time:?}") };
                println!("  {order:?} {time} gain {gain:.0} rates {rates:.2?} share {share} late {late} worthwhile {worthwhile} tomorrow {tomorrow} last {last}");
            }
        }
    }
}

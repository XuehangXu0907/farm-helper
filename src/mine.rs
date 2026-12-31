//! Chooses where to dig in the mine.
//!
//! The elevator is free, and a floor stays as it was left until the day of the farm ends. So the app looks at every floor it
//! can get to, and always hits the rock that brings most for a point of energy. Deeper is not better by itself, because the
//! rocks get harder every 15 floors.

use crate::menu::{is_true, list, number, text};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub const FULL_TRIP: i64 = 30; // Energy to start with. The ways between the floors would take too long for every single point
const PIECES: f64 = 1.3; // A rock usually gives one or two pieces of its ore
/// What a rock with a gem brings on average, from this floor on. The game does not tell which gem is in it: rubies begin on
/// floor 21, diamonds on floor 56.
const GEMS: [(i64, f64); 4] = [(56, 60.0), (21, 53.0), (10, 40.0), (0, 34.0)];
const CHEST: (f64, f64) = (40.0, 8.5); // The gold in a chest, on average: this much, and this much more for every floor down
const NEAR: i64 = 10; // A floor that nobody has seen today is probably like those at most this far from it
const NEW_FLOOR: f64 = 5.0; // How much more a floor counts where nobody has ever been. It can be dug on all later days too
const STAY: f64 = 0.8; // The app stays on a floor while that is at least this good compared with the best one, to save time

/// The floors seen today by their number, as the game told them last. One that the game does not open has nothing in it.
pub type Floors = BTreeMap<i64, Value>;

/// Energy that can be used on this floor. Being full from food counts half in the deep.
fn energy_on(mine: &Value, floor: i64) -> i64 {
    number(&mine["en"]) + number(&mine["fen"]) / if is_deep(mine, floor) { 2 } else { 1 }
}

fn is_deep(mine: &Value, floor: i64) -> bool {
    number(&mine["food_deep"]) > 0 && floor >= number(&mine["food_deep"])
}

/// Energy that can be used where the player is.
pub fn energy(mine: &Value) -> i64 {
    energy_on(mine, number(&mine["floor"]))
}

/// The next step in the mine, in the words of the game. `None` when nothing is left to dig.
pub fn next_step(floors: &Floors, mine: &Value, ores: &Value) -> Option<Value> {
    let here = number(&mine["floor"]);
    let pit = Pit { floors, mine, ores, stops: list(&mine["elevators"]).map(number).chain([1]).collect() };
    // Nobody knows yet what is on these. The one right below comes first.
    let known = floors.keys().chain(&pit.stops).max().copied().unwrap_or(1);
    let unseen = (1..=known + 1).filter(|floor| !floors.contains_key(floor) && pit.is_open(*floor));
    let goal = match unseen.min_by_key(|floor| (*floor != here + 1, *floor)) {
        Some(floor) => floor,
        None => match pit.best_spot()? {
            (floor, cell) if floor == here => return Some(json!({"action": "mine_hit", "cell": cell})),
            (floor, _) => floor,
        },
    };
    let stop = pit.stop_for(goal);
    let on_foot = (1..goal).contains(&here) && (here..goal).all(|floor| pit.has_ladder(floor));
    // By the elevator it takes a step out, a step in, and the ladders from there.
    if on_foot && stop.is_none_or(|stop| stop <= here + 2) {
        return Some(json!({"action": "mine_down"}));
    }
    if here > 0 {
        return Some(json!({"action": "mine_leave"}));
    }
    Some(json!({"action": "mine_enter", "floor": stop?}))
}

fn gem_price(floor: i64) -> f64 {
    GEMS.iter().find(|(from, _)| floor >= *from).map_or(0.0, |(_, price)| *price)
}

struct Pit<'a> {
    floors: &'a Floors,
    mine: &'a Value,
    ores: &'a Value,
    /// Where the elevator stops.
    stops: BTreeSet<i64>,
}

/// A rock in reach.
struct Rock {
    cell: i64,
    price: f64,
    hits: f64,
}

impl Pit<'_> {
    fn has_ladder(&self, floor: i64) -> bool {
        self.floors.get(&floor).is_some_and(|floor| list(&floor["cells"]).any(|c| is_true(&c["ladder"]) && is_true(&c["broken"])))
    }

    /// Where the elevator has to stop for this floor, when the ladders between are found.
    fn stop_for(&self, floor: i64) -> Option<i64> {
        let mut at = floor;
        while !self.stops.contains(&at) {
            at -= 1;
            if at < 1 || !self.has_ladder(at) {
                return None;
            }
        }
        Some(at)
    }

    /// Whether the player can dig on this floor now without breaking rocks on the way.
    fn is_open(&self, floor: i64) -> bool {
        let here = number(&self.mine["floor"]);
        let near = floor == here || floor == here + 1 && self.has_ladder(here);
        energy_on(self.mine, floor) > 0 && (near || self.stop_for(floor).is_some())
    }

    /// About what a rock brings. The game only lists the prices of ores.
    fn price(&self, cell: &Value, floor: i64) -> f64 {
        if let Some(ore) = list(self.ores).find(|ore| ore["id"] == cell["rock"]) {
            return number(&ore["price"]) as f64 * PIECES;
        }
        match text(&cell["rock"]) {
            "chest" => CHEST.0 + CHEST.1 * floor as f64,
            _ => gem_price(floor),
        }
    }

    fn hits(&self, left: &Value) -> f64 {
        let pick = number(&self.mine["pick"]).max(1);
        ((number(left).max(1) + pick - 1) / pick) as f64
    }

    /// How much more than `rate` for each hit this floor brought when nothing on it was broken.
    fn surplus(&self, floor: i64, rate: f64) -> f64 {
        list(&self.floors[&floor]["cells"]).map(|cell| (self.price(cell, floor) - rate * self.hits(&cell["hp"])).max(0.0)).sum()
    }

    /// The floor and the rock where a point of energy brings most.
    fn best_spot(&self) -> Option<(i64, i64)> {
        let here = number(&self.mine["floor"]);
        let open: Vec<(i64, Vec<Rock>)> =
            self.floors.keys().copied().filter(|floor| self.is_open(*floor)).map(|floor| (floor, self.in_reach(floor))).collect();
        // The best rock of every floor, when the ladder that is still hidden there is worth so much.
        let best_rocks = |hidden: &dyn Fn(i64) -> f64| -> Vec<(f64, i64, i64)> {
            let best = |(floor, rocks): &(i64, Vec<Rock>)| {
                let all = list(&self.floors[floor]["cells"]).filter(|c| !is_true(&c["broken"])).count();
                let ladder = hidden(*floor) / all as f64;
                let effort = if number(&self.mine["en"]) < 1 && is_deep(self.mine, *floor) { 2.0 } else { 1.0 };
                let rocks = rocks.iter().map(|rock| ((rock.price + ladder) / rock.hits / effort, *floor, rock.cell));
                rocks.max_by(|a, b| a.0.total_cmp(&b.0))
            };
            open.iter().filter_map(best).collect()
        };
        // What a point of energy is worth without looking for ladders.
        let rate = best_rocks(&|_| 0.0).iter().map(|spot| spot.0).fold(0.0, f64::max);
        let surplus: BTreeMap<i64, f64> =
            self.floors.iter().filter(|(_, seen)| seen["cells"].is_array()).map(|(floor, _)| (*floor, self.surplus(*floor, rate))).collect();
        let spots = best_rocks(&|floor| {
            if self.has_ladder(floor) || self.stops.contains(&(floor + 1)) {
                return 0.0;
            }
            let near: Vec<f64> = surplus.range(floor - NEAR..=floor + NEAR).map(|(_, surplus)| *surplus).collect();
            let new = if floor >= number(&self.mine["best"]) { NEW_FLOOR } else { 1.0 };
            near.iter().sum::<f64>() / near.len() as f64 * new
        });
        let best = spots.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        let stay = spots.iter().find(|spot| spot.1 == here && spot.0 >= STAY * best.0);
        let (_, floor, cell) = stay.unwrap_or(best);
        Some((*floor, *cell))
    }

    /// The rocks next to open ground, which starts as a ring around the whole floor.
    fn in_reach(&self, number_of: i64) -> Vec<Rock> {
        let floor = &self.floors[&number_of];
        let (cols, rows) = (number(&floor["cols"]), number(&floor["rows"]));
        let solid: BTreeMap<i64, &Value> = list(&floor["cells"]).filter(|c| !is_true(&c["broken"])).map(|c| (number(&c["i"]), c)).collect();
        let mut open = HashSet::from([(-1, -1)]);
        let mut todo = vec![(-1, -1)];
        let mut found = BTreeSet::new();
        while let Some((x, y)) = todo.pop() {
            for (x, y) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                if !(-1..=cols).contains(&x) || !(-1..=rows).contains(&y) || open.contains(&(x, y)) {
                    continue;
                }
                let inside = (0..cols).contains(&x) && (0..rows).contains(&y);
                if inside && solid.contains_key(&(y * cols + x)) {
                    found.insert(y * cols + x);
                } else {
                    open.insert((x, y));
                    todo.push((x, y));
                }
            }
        }
        let rock = |cell: i64| Rock { cell, price: self.price(solid[&cell], number_of), hits: self.hits(&solid[&cell]["left"]) };
        found.into_iter().map(rock).collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    const PRICES: [(&str, i64); 6] = [("stone", 1), ("coal", 3), ("copper_ore", 5), ("iron_ore", 10), ("gold_ore", 23), ("hextech", 400)];

    pub(crate) fn ores() -> Value {
        PRICES.iter().map(|(id, price)| json!({"id": id, "price": price})).collect()
    }

    /// A floor with these rocks along its edge, each with how hard it is.
    fn floor(rocks: &[(&str, i64)]) -> Value {
        let cell = |(i, (rock, hp)): (usize, &(&str, i64))| json!({"i": i, "rock": rock, "hp": hp, "left": hp, "broken": false, "ladder": false});
        json!({"cols": 7, "rows": 6, "cells": rocks.iter().enumerate().map(cell).collect::<Vec<_>>()})
    }

    /// The same with a chest that was opened already, and maybe hid the ladder.
    fn opened(ladder: bool, rocks: &[(&str, i64)]) -> Value {
        let mut floor = floor(rocks);
        let chest = json!({"i": 41, "rock": "chest", "hp": 1, "left": 0, "broken": true, "ladder": ladder});
        floor["cells"].as_array_mut().unwrap().push(chest);
        floor
    }

    /// Plays the game's part in the mine, and refuses what the game would refuse.
    pub(crate) struct Shaft {
        /// What the game tells about the mine.
        pub mine: Value,
        /// The floors as they are now, and the rock on each of them that hides the ladder.
        floors: BTreeMap<i64, (Value, i64)>,
        /// The game does not open these today.
        pub shut: Vec<i64>,
        /// The gold for everything that was found.
        pub gold: f64,
        /// The game is updated after so many steps.
        pub steps_left: Option<usize>,
        seed: u64,
    }

    impl Shaft {
        pub fn new(pick: i64, energy: i64, best: i64, seed: u64) -> Self {
            let mine = json!({"level": 5, "floor": 0, "en": energy, "en_max": energy, "fen": 0, "food_deep": 45, "pick": pick, "best": best});
            let mut shaft = Self { mine, floors: BTreeMap::new(), shut: vec![], gold: 0.0, steps_left: None, seed };
            shaft.show(0);
            shaft
        }

        /// A floor with these rocks along its edge. The last one hides the ladder.
        pub fn lay(&mut self, number: i64, rocks: &[(&str, i64)]) {
            self.floors.insert(number, (floor(rocks), rocks.len() as i64 - 1));
        }

        fn random(&mut self, below: usize) -> usize {
            self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.seed >> 33) as usize % below
        }

        /// A floor as the game makes it. The shares are those of about 1,000 rocks on 42 floors, in thousandths. The rest is stone.
        fn fresh(&mut self, number_of: i64) -> (Value, i64) {
            let shares: &[(&str, i64)] = match number_of {
                ..=9 => &[("coal", 215), ("copper_ore", 215), ("gem", 14)],
                ..=24 => &[("coal", 110), ("copper_ore", 180), ("iron_ore", 205), ("gem", 85), ("chest", 3)],
                ..=59 => &[("coal", 120), ("iron_ore", 230), ("gold_ore", 135), ("gem", 125), ("chest", 5)],
                _ => &[("coal", 170), ("iron_ore", 140), ("gold_ore", 150), ("gem", 120), ("chest", 4), ("hextech", 5)],
            };
            let mut cells = vec![];
            for i in 0..42 {
                if self.random(100) < 56 {
                    let mut roll = self.random(1000) as i64;
                    let mut found = shares.iter().skip_while(|(_, share)| { roll -= share; roll >= 0 });
                    let rock = found.next().map_or("stone", |(rock, _)| rock);
                    let hard = match rock { "copper_ore" | "iron_ore" => 2, "gold_ore" | "gem" => 3, "hextech" => 4, _ => 0 };
                    let hp = if hard > 0 { hard + number_of / 15 } else { 1 };
                    cells.push(json!({"i": i, "rock": rock, "hp": hp, "left": hp, "broken": false, "ladder": false}));
                }
            }
            let ladder = number(&cells[self.random(cells.len())]["i"]);
            (json!({"cols": 7, "rows": 6, "cells": cells}), ladder)
        }

        /// Puts the player on this floor and tells what is there.
        fn show(&mut self, floor: i64) {
            let best = number(&self.mine["best"]).max(floor);
            (self.mine["floor"], self.mine["best"]) = (json!(floor), json!(best));
            self.mine["elevators"] = (1..=best).step_by(5).collect();
            let seen = if floor > 0 { self.floors[&floor].0.clone() } else { json!({"cells": []}) };
            for (key, value) in seen.as_object().unwrap() {
                self.mine[key] = value.clone();
            }
        }

        /// Takes one step and returns what happened, or why the game does not allow it.
        pub fn answer(&mut self, body: &Value) -> Result<Value, &'static str> {
            if self.steps_left == Some(0) {
                return Err("农场暂时连不上，过一会儿再试");
            }
            self.steps_left = self.steps_left.map(|steps| steps - 1);
            let here = number(&self.mine["floor"]);
            let floors: Floors = self.floors.iter().map(|(number, (floor, _))| (*number, floor.clone())).collect();
            let goal = match text(&body["action"]) {
                "mine_enter" if here == 0 && list(&self.mine["elevators"]).any(|stop| *stop == body["floor"]) => number(&body["floor"]),
                "mine_down" if list(&self.mine["cells"]).any(|cell| is_true(&cell["ladder"])) => here + 1,
                "mine_leave" if here > 0 => 0,
                "mine_hit" if here > 0 && energy(&self.mine) > 0 => return self.hit(here, number(&body["cell"]), &floors[&here]),
                "eat" => {
                    self.mine["fen"] = json!(number(&self.mine["fen"]) + 5);
                    return Ok(json!([]));
                }
                _ => return Err("这样不行"),
            };
            if self.shut.contains(&goal) || goal > 0 && energy_on(&self.mine, goal) < 1 {
                return Err("这一层进不去");
            }
            if goal > 0 && !self.floors.contains_key(&goal) {
                let fresh = self.fresh(goal);
                self.floors.insert(goal, fresh);
            }
            self.show(goal);
            Ok(json!([]))
        }

        fn hit(&mut self, here: i64, place: i64, floor: &Value) -> Result<Value, &'static str> {
            let solid = |place: i64| list(&floor["cells"]).any(|cell| cell["i"] == place && !is_true(&cell["broken"]));
            let (x, y) = (place % 7, place / 7);
            let next_to_open = x == 0 || x == 6 || y == 0 || y == 5 || [place - 1, place + 1, place - 7, place + 7].iter().any(|i| !solid(*i));
            if !solid(place) || !next_to_open {
                return Err("这块石头敲不到");
            }
            let (source, points) = if number(&self.mine["en"]) > 0 { ("en", 1) } else { ("fen", if here >= 45 { 2 } else { 1 }) };
            self.mine[source] = json!(number(&self.mine[source]) - points);
            let pick = number(&self.mine["pick"]);
            let (floor, ladder) = self.floors.get_mut(&here).unwrap();
            let cell = floor["cells"].as_array_mut().unwrap().iter_mut().find(|cell| cell["i"] == place).unwrap();
            cell["left"] = json!((number(&cell["left"]) - pick).max(0));
            let mut events = json!([]);
            if cell["left"] == 0 {
                (cell["broken"], cell["ladder"]) = (json!(true), json!(place == *ladder));
                let rock = text(&cell["rock"]).to_owned();
                let price = PRICES.iter().find(|(id, _)| *id == rock).map(|(_, price)| *price as f64);
                let chest = if rock == "chest" { 40 + here * 17 / 2 } else { 0 };
                self.gold += price.unwrap_or(if chest > 0 { chest as f64 } else { gem_price(here) });
                let items = if chest > 0 { json!({}) } else { json!({if rock == "gem" { "amethyst" } else { &rock }: 1}) };
                events = json!([{"type": "mine_break", "cell": place, "items": items, "gold": chest}]);
            }
            self.show(here);
            Ok(events)
        }
    }

    #[test]
    fn brings_more_than_digging_as_deep_as_possible() {
        let trips = |deepest: bool| -> f64 {
            let trip = |seed: u64| {
                let mut shaft = Shaft::new(4, 300, 97, seed);
                let mut floors = Floors::new();
                for _ in 0..1000 {
                    if energy(&shaft.mine) < 1 {
                        return shaft.gold;
                    }
                    let here = number(&shaft.mine["floor"]);
                    let pit = Pit { floors: &floors, mine: &shaft.mine, ores: &ores(), stops: BTreeSet::from([96]) };
                    let step = match here {
                        _ if !deepest => next_step(&floors, &shaft.mine, &ores()).unwrap(),
                        0 => json!({"action": "mine_enter", "floor": 96}),
                        _ if pit.has_ladder(here) => json!({"action": "mine_down"}),
                        _ => json!({"action": "mine_hit", "cell": pit.best_spot().unwrap().1}),
                    };
                    shaft.answer(&step).unwrap();
                    if deepest {
                        floors.clear(); // It never looks back
                    }
                    if shaft.mine["floor"] != 0 {
                        floors.insert(number(&shaft.mine["floor"]), shaft.mine.clone());
                    }
                }
                panic!("the trip does not end");
            };
            (1..=4).map(trip).sum::<f64>() / 1200.0
        };
        let (deepest, chosen) = (trips(true), trips(false));
        assert!(chosen > 1.2 * deepest, "{chosen} gold for a point of energy instead of {deepest}");
    }

    /// Someone with a pickaxe of level 3 and elevators to the floors 1 and 6, who was on floor 8 once.
    fn miner(floor: i64) -> Value {
        json!({"floor": floor, "en": 30, "fen": 0, "food_deep": 45, "pick": 3, "best": 8, "elevators": [1, 6]})
    }

    fn step(floors: &[(i64, Value)], mine: &Value) -> String {
        let Some(body) = next_step(&floors.iter().cloned().collect(), mine, &ores()) else { return "nothing".into() };
        let place = body["floor"].as_i64().or(body["cell"].as_i64()).map(|place| format!(" {place}")).unwrap_or_default();
        text(&body["action"]).strip_prefix("mine_").unwrap().to_owned() + &place
    }

    #[test]
    fn hits_what_pays_best_and_can_be_reached() {
        let best = |pick: i64, rocks: &[(i64, &str, i64)]| {
            let cell = |(i, rock, left): &(i64, &str, i64)| json!({"i": i, "rock": rock, "hp": 1, "left": left, "broken": *left == 0});
            let cells: Vec<Value> = rocks.iter().map(cell).collect();
            step(&[(1, json!({"cols": 3, "rows": 3, "cells": cells}))], &json!({"floor": 1, "en": 9, "pick": pick, "best": 1}))
        };
        assert_eq!(best(1, &[(0, "stone", 1), (1, "coal", 1), (2, "copper_ore", 2)]), "hit 1", "coal needs one hit");
        assert_eq!(best(2, &[(0, "stone", 1), (1, "coal", 1), (2, "copper_ore", 2)]), "hit 2", "a better pick changes it");
        // The gem is in the middle, behind stones on all four sides.
        let walled = |left: i64| [(4, "gem", 1), (1, "stone", left), (3, "stone", 1), (5, "stone", 1), (7, "stone", 1)];
        assert!(["hit 1", "hit 3", "hit 5", "hit 7"].contains(&best(1, &walled(1)).as_str()));
        assert_eq!(best(1, &walled(0)), "hit 4", "one broken stone opens the way");
        assert_eq!(best(1, &[(0, "stone", 0)]), "nothing");
    }

    #[test]
    fn looks_first_at_every_floor_it_can_get_to() {
        let seen = [(1, floor(&[("gem", 3)])), (6, floor(&[("stone", 1)]))];
        assert_eq!(step(&[], &miner(0)), "enter 1");
        assert_eq!(step(&seen[..1], &miner(1)), "leave", "the elevator starts on the surface");
        assert_eq!(step(&seen[..1], &miner(0)), "enter 6");
        assert_eq!(step(&seen, &miner(6)), "leave", "the gem is on floor 1");
        let found = [seen[0].clone(), (6, opened(true, &[("gem", 3)]))];
        assert_eq!(step(&found, &miner(6)), "down", "nobody knows yet what is below");
        assert_eq!(step(&found[1..], &miner(6)), "down", "it is there already, so floor 1 can wait");
        let last_time = [(1, opened(true, &[])), (6, floor(&[("gem", 3)]))];
        assert_eq!([0, 1, 6].map(|floor| step(&last_time, &miner(floor))), ["enter 1", "down", "leave"], "the last trip ended at a ladder");
        assert_eq!(step(&[(1, Value::Null), seen[1].clone()], &miner(0)), "enter 6", "a floor that is closed today is left alone");
        assert_eq!(step(&[], &json!({"floor": 0, "en": 5, "elevators": []})), "enter 1", "the first time in the mine");
    }

    #[test]
    fn digs_where_a_point_of_energy_brings_most() {
        // The deeper a floor is, the harder are its rocks. The gem takes one hit above and two below.
        let floors = [(1, floor(&[("gem", 3)])), (6, floor(&[("gem", 4), ("iron_ore", 2)]))];
        assert_eq!(step(&floors, &miner(0)), "enter 1");
        assert_eq!(step(&floors, &miner(1)), "hit 0");
        let floors = [(1, floor(&[("gem", 4)])), (6, floor(&[("gem", 4), ("chest", 1)]))];
        assert_eq!(step(&floors, &miner(0)), "enter 6");
        assert_eq!(step(&floors, &miner(6)), "hit 1");
        assert_eq!(step(&[(1, floor(&[])), (6, floor(&[]))], &miner(0)), "nothing", "all is dug");
        // The game does not tell which gem is in a rock, but the good ones begin further down.
        let gem_on = |number: i64| {
            let miner = json!({"floor": 0, "en": 30, "pick": 3, "best": 28, "elevators": [1, number]});
            step(&[(1, floor(&[("chest", 1)])), (number, floor(&[("gem", 3)]))], &miner)
        };
        assert_eq!([6, 16, 26].map(gem_on), ["enter 1", "enter 1", "enter 26"]);
    }

    #[test]
    fn finds_its_way_down_the_ladders() {
        let floors = [(1, floor(&[("stone", 1)])), (6, opened(true, &[])), (7, opened(true, &[])), (8, floor(&[("gem", 3)]))];
        let way = [0, 6, 7, 8].map(|floor| step(&floors, &miner(floor)));
        assert_eq!(way, ["enter 6", "down", "down", "hit 0"]);
        assert_eq!(step(&floors, &miner(1)), "leave", "the way goes by the elevator");
        let ladders: Vec<(i64, Value)> = (1..8).map(|number| (number, opened(true, &[]))).chain([floors[3].clone()]).collect();
        assert_eq!([1, 4, 5].map(|floor| step(&ladders, &miner(floor))), ["leave", "down", "down"], "the elevator is faster from floor 1");
        let mut lost = floors.clone();
        lost[2].1 = floor(&[]);
        assert_eq!(step(&lost, &miner(0)), "enter 1", "no ladder leads to the gem");
        assert_eq!(step(&lost, &miner(8)), "hit 0", "whoever is there already can stay");
    }

    #[test]
    fn moves_only_when_it_pays() {
        let floors = |here: i64| {
            let rock = |hp: i64| floor(&[("gem", hp), ("stone", 1)]);
            // A pickaxe of level 1 takes as many hits as the rock is hard.
            (vec![(1, rock(here)), (6, rock(8))], { let mut miner = miner(1); miner["pick"] = json!(1); miner })
        };
        let (nearly, miner) = floors(9);
        assert_eq!(step(&nearly, &miner), "hit 0", "a gem for 9 hits is nearly as good as one for 8");
        let (worse, miner) = floors(11);
        assert_eq!(step(&worse, &miner), "leave");
    }

    #[test]
    fn counts_what_a_hidden_ladder_leads_to() {
        // The rocks on floor 5 are a little better than those on floor 6, but its ladder leads to where the elevator stops anyway.
        let (easy, hard) = ([("gem", 19); 6], [("gem", 20); 6]);
        let mut miner = miner(0);
        miner["pick"] = json!(1);
        let mut floors: Vec<(i64, Value)> = (1..5).map(|number| (number, opened(true, &[]))).collect();
        floors.extend([(5, floor(&easy)), (6, floor(&hard))]);
        assert_eq!(step(&floors, &miner), "enter 6");
        floors[5].1 = opened(true, &hard);
        floors.push((7, floor(&[])));
        assert_eq!(step(&floors, &miner), "enter 1", "the ladder on floor 6 is found");

        // The chest on floor 46 says nothing about floor 2, and floor 47 is closed today.
        let coal = opened(true, &[("coal", 1)]);
        let far = [(1, floor(&[("stone", 1); 2])), (46, coal), (47, Value::Null)];
        miner["elevators"] = json!([1, 46]);
        assert_eq!(step(&far, &miner), "enter 46");
        miner["elevators"] = json!([1, 6]);

        let floors = [(1, opened(false, &easy)), (6, opened(false, &hard))];
        assert_eq!(step(&floors, &miner), "enter 1", "both lead further down");
        miner["best"] = json!(6);
        assert_eq!(step(&floors, &miner), "enter 6", "a floor where nobody has been counts for all the days to come");
    }

    #[test]
    fn being_full_from_food_counts_half_in_the_deep() {
        let floors = [(1, floor(&[("chest", 1)])), (46, floor(&[("gem", 3)]))];
        let miner = |en: i64, fen: i64| json!({"floor": 0, "en": en, "fen": fen, "food_deep": 45, "pick": 3, "best": 48, "elevators": [1, 46]});
        assert_eq!(step(&floors, &miner(1, 9)), "enter 46");
        assert_eq!(step(&floors, &miner(0, 9)), "enter 1", "the gem takes two points then");
        let far_better = [(1, floor(&[("stone", 1)])), floors[1].clone()];
        assert_eq!(step(&far_better, &miner(0, 9)), "enter 46");
        assert_eq!(step(&far_better, &miner(0, 1)), "enter 1", "one point is not enough for a hit down there");
        assert_eq!(step(&floors[..1], &miner(0, 1)), "enter 1", "nor for a look");

        assert_eq!(energy(&json!({"en": 5, "fen": 10, "floor": 3, "food_deep": 45})), 15);
        assert_eq!(energy(&json!({"en": 5, "fen": 10, "floor": 50, "food_deep": 45})), 10);
    }
}

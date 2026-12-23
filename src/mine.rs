//! Chooses which rock to hit in the mine.

use crate::menu::{is_true, list, number, text};
use serde_json::Value;
use std::collections::HashSet;

pub const FULL_TRIP: i64 = 30; // Energy to start with. One long trip gets deeper than several short ones.
const PIECES: f64 = 1.3; // A rock usually gives one or two pieces of its ore
const LADDER_VALUE: f64 = 1.0; // Any rock may hide the ladder, which leads to better ore
const CHEST_PRICE: f64 = 30.0; // A guess, because the game does not list it

/// Energy that can be used on this floor. Being full from food counts half in the deep.
pub fn energy(mine: &Value) -> i64 {
    let deep = number(&mine["food_deep"]) > 0 && number(&mine["floor"]) >= number(&mine["food_deep"]);
    number(&mine["en"]) + number(&mine["fen"]) / if deep { 2 } else { 1 }
}

/// The deepest floor the elevator reaches.
pub fn entry_floor(mine: &Value) -> i64 {
    list(&mine["elevators"]).map(number).max().unwrap_or(1).max(1)
}

pub fn has_ladder(mine: &Value) -> bool {
    list(&mine["cells"]).any(|c| is_true(&c["ladder"]) && is_true(&c["broken"]))
}

/// The rocks next to open ground, which starts as a ring around the whole floor.
fn reachable(mine: &Value) -> HashSet<i64> {
    let (cols, rows) = (number(&mine["cols"]), number(&mine["rows"]));
    let solid: HashSet<i64> = list(&mine["cells"]).filter(|c| !is_true(&c["broken"])).map(|c| number(&c["i"])).collect();
    let mut open = HashSet::from([(-1, -1)]);
    let mut todo = vec![(-1, -1)];
    let mut found = HashSet::new();
    while let Some((x, y)) = todo.pop() {
        for (x, y) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
            if !(-1..=cols).contains(&x) || !(-1..=rows).contains(&y) || open.contains(&(x, y)) {
                continue;
            }
            let inside = (0..cols).contains(&x) && (0..rows).contains(&y);
            if inside && solid.contains(&(y * cols + x)) {
                found.insert(y * cols + x);
            } else {
                open.insert((x, y));
                todo.push((x, y));
            }
        }
    }
    found
}

/// The rock that pays best for its energy, or `None` when none can be reached.
pub fn best_rock(mine: &Value, ores: &Value) -> Option<i64> {
    let reachable = reachable(mine);
    let pick = number(&mine["pick"]).max(1);
    let worth = |cell: &&Value| {
        let rock = text(&cell["rock"]);
        let price = list(ores).find(|o| o["id"] == rock).map_or(CHEST_PRICE, |o| number(&o["price"]) as f64);
        let hits = (number(&cell["left"]).max(1) + pick - 1) / pick;
        (price * PIECES + LADDER_VALUE) / hits as f64
    };
    list(&mine["cells"])
        .filter(|c| !is_true(&c["broken"]) && reachable.contains(&number(&c["i"])))
        .max_by(|a, b| worth(a).total_cmp(&worth(b)))
        .map(|c| number(&c["i"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn floor(pick: i64, rocks: &[(i64, &str, i64)]) -> Value {
        let cells: Vec<Value> =
            rocks.iter().map(|(i, rock, left)| json!({"i": i, "rock": rock, "left": left, "broken": *left == 0})).collect();
        json!({"cols": 3, "rows": 3, "pick": pick, "cells": cells})
    }

    #[test]
    fn hits_what_pays_best_and_can_be_reached() {
        let ores = json!([{"id": "stone", "price": 1}, {"id": "coal", "price": 3}, {"id": "copper_ore", "price": 5}]);
        let best = |pick: i64, rocks: &[(i64, &str, i64)]| best_rock(&floor(pick, rocks), &ores);
        assert_eq!(best(1, &[(0, "stone", 1), (1, "coal", 1), (2, "copper_ore", 2)]), Some(1), "coal needs one hit");
        assert_eq!(best(2, &[(0, "stone", 1), (1, "coal", 1), (2, "copper_ore", 2)]), Some(2), "a better pick changes it");
        // The coal is in the middle, behind stones on all four sides.
        let walled = |left: i64| [(4, "coal", 1), (1, "stone", left), (3, "stone", 1), (5, "stone", 1), (7, "stone", 1)];
        assert!([1, 3, 5, 7].contains(&best(1, &walled(1)).unwrap()));
        assert_eq!(best(1, &walled(0)), Some(4), "one broken stone opens the way");
        assert_eq!(best(1, &[(0, "stone", 0)]), None);
    }

    #[test]
    fn knows_the_ladder_the_elevator_and_the_energy() {
        assert!(!has_ladder(&json!({"cells": [{"i": 0, "ladder": true, "broken": false}]})));
        assert!(has_ladder(&json!({"cells": [{"i": 0, "ladder": true, "broken": true}]})));
        assert_eq!(entry_floor(&json!({"elevators": []})), 1);
        assert_eq!(entry_floor(&json!({"elevators": [1, 5, 10]})), 10);
        assert_eq!(energy(&json!({"en": 5, "fen": 10, "floor": 3, "food_deep": 45})), 15);
        assert_eq!(energy(&json!({"en": 5, "fen": 10, "floor": 50, "food_deep": 45})), 10);
    }
}

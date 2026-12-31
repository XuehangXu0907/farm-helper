//! The games of 祖安, which pay every day once the city has built them: a mixture whose order has to be found, and pipes that
//! have to be turned until the air gets through.

use crate::menu::{act, list, number, text, Request};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const LAB: &str = "炼金实验室";
pub const PUMP: &str = "彭斯卡泵站";
const GUESSES: usize = 3_000_000; // Comparisons of two orders that are worth doing for one try

/// What can be played now, one move in each game. The next moves depend on what the game answers.
pub fn moves(game: &Value, catalog: &Value) -> Vec<Request> {
    let (lab, pump, rules) = (&game["zaun"]["lab"], &game["zaun"]["pump"], &catalog["zaun"]["lab"]);
    let mut moves = Vec::new();
    if number(&lab["potion"]) > 0 {
        let price = |item: &Value| list(&catalog["supplies"]).find(|supply| supply["id"] == *item).map_or(0, |supply| number(&supply["price"]));
        let best = list(&rules["gifts"]).enumerate().min_by_key(|(_, gift)| -price(&gift[0]) * number(&gift[1]));
        moves.extend(best.map(|(i, _)| act(LAB, json!({"action": "lab_take", "i": i}))));
    } else if ["new", "play"].contains(&text(&lab["state"])) {
        let order = mixture(&lab["tries"], list(&rules["names"]).count(), number(&rules["pick"]) as usize);
        moves.extend(order.map(|order| act(LAB, json!({"action": "lab_try", "g": order, "n": list(&lab["tries"]).count()}))));
    }
    if pump["grid"].is_object() && number(&pump["no"]) < number(&pump["max"]) {
        moves.extend(connect(&pump["grid"]).map(|turns| act(PUMP, json!({"action": "pump_done", "no": pump["no"], "r": turns}))));
    }
    moves
}

/// How many are at the right place, and how many are right but at another place.
fn compare(order: &[usize], right: &[usize]) -> (usize, usize) {
    let exact = order.iter().zip(right).filter(|(one, other)| one == other).count();
    (exact, order.iter().filter(|kind| right.contains(kind)).count() - exact)
}

/// The order of `pick` out of so many reagents that tells most, whatever the answer will be. Each of the tries so far has the
/// order, how many were at the right place, and how many were right but at another place.
fn mixture(tries: &Value, kinds: usize, pick: usize) -> Option<Vec<usize>> {
    let mut orders = vec![Vec::new()];
    for _ in 0..pick {
        let longer = |order: &Vec<usize>| (0..kinds).filter(|kind| !order.contains(kind)).map(|kind| [&order[..], &[kind]].concat()).collect::<Vec<_>>();
        orders = orders.iter().flat_map(longer).collect();
    }
    let known: Vec<(Vec<usize>, (usize, usize))> = list(tries)
        .map(|one| (list(&one[0]).map(|kind| number(kind) as usize).collect(), (number(&one[1]) as usize, number(&one[2]) as usize)))
        .collect();
    let possible: Vec<&Vec<usize>> = orders.iter().filter(|order| known.iter().all(|(tried, answer)| compare(tried, order) == *answer)).collect();
    if possible.len() < 3 || possible.len() * orders.len() > GUESSES {
        return possible.first().map(|order| order.to_vec());
    }
    // Every answer leaves some of them. The fewer that are, the better. Best of all is one that can be right itself.
    let left = |order: &&Vec<usize>| {
        let mut answers = vec![0; (pick + 1) * (pick + 1)];
        for right in &possible {
            let (exact, near) = compare(order, right);
            answers[exact * (pick + 1) + near] += 1;
        }
        (answers.iter().map(|count| count * count).sum::<usize>(), answers[pick * (pick + 1)] == 0)
    };
    orders.iter().min_by_key(left).cloned()
}

/// The sides that a pipe is open to before anybody turns it: up, right, down and left are 0 to 3.
fn openings(kind: char) -> &'static [usize] {
    match kind {
        'I' => &[0, 2],
        'L' => &[0, 1],
        'T' => &[0, 1, 3],
        _ => &[],
    }
}

/// How to turn the pipes so that the air gets from the bottom to every opening at the top, with as few turns as possible.
///
/// Goes from pipe to pipe, row by row from the bottom. Of all the ways to turn the pipes so far, only those differ whose ends
/// are open at other places or hang together in another way. The cheapest of each is enough.
fn connect(grid: &Value) -> Option<Vec<usize>> {
    let (width, inn) = (number(&grid["w"]) as usize, number(&grid["inn"]) as usize);
    let kinds: Vec<char> = text(&grid["k"]).chars().collect();
    let now: Vec<usize> = list(&grid["r"]).map(|turn| number(turn) as usize % 4).collect();
    let outs: Vec<usize> = list(&grid["outs"]).map(|out| number(out) as usize).collect();
    if inn >= width || kinds.len() % width != 0 || now.len() != kinds.len() {
        return None;
    }
    // The end at the top of each column, and the one to the right in this row: 0 leads nowhere, 1 has the air, and pipes
    // without it that hang together have another number.
    let mut first = vec![0; width + 1];
    first[inn] = 1;
    let mut stages = vec![BTreeMap::from([(first, (0, vec![], 0))])];
    let places: Vec<usize> = (0..kinds.len() / width).rev().flat_map(|row| row * width..(row + 1) * width).collect();
    for place in &places {
        let (column, is_top) = (place % width, *place < width);
        let is_out = is_top && outs.contains(&column);
        let mut stage: BTreeMap<Vec<usize>, (usize, Vec<usize>, usize)> = BTreeMap::new();
        for (ends, (clicks, ..)) in stages.last()? {
            for turn in 0..4 {
                let is_open = |side: usize| openings(kinds[*place]).iter().any(|open| (open + turn) % 4 == side);
                if is_out && !is_open(0) {
                    continue;
                }
                let joined = [(2, ends[column]), (3, ends[width])].map(|(side, end)| if is_open(side) { end } else { 0 });
                let number = joined.into_iter().filter(|end| *end > 0).min().unwrap_or(usize::MAX);
                let mut after = ends.clone();
                after[column] = if is_open(0) && is_top == is_out { number } else { 0 };
                after[width] = if is_open(1) && column + 1 < width { number } else { 0 };
                for end in after.iter_mut().filter(|end| **end > 0 && joined.contains(end)) {
                    *end = number;
                }
                let after = tidy(&after);
                let away = turn.abs_diff(now[*place]);
                let clicks = clicks + away.min(4 - away);
                if after.contains(&1) && stage.get(&after).is_none_or(|(least, ..)| clicks < *least) {
                    stage.insert(after, (clicks, ends.clone(), turn));
                }
            }
        }
        stages.push(stage);
    }
    let all_out = |ends: &&Vec<usize>| outs.iter().all(|out| ends[*out] == 1);
    let mut ends = stages.last()?.iter().filter(|(ends, _)| all_out(ends)).min_by_key(|(_, (clicks, ..))| *clicks)?.0.clone();
    let mut turns = now;
    for (place, stage) in places.iter().zip(&stages[1..]).rev() {
        let (_, before, turn) = &stage[&ends];
        (turns[*place], ends) = (*turn, before.clone());
    }
    Some(turns)
}

/// Gives the same numbers to all ends that are alike. An end without air leads nowhere if it is the only one of its pipes.
fn tidy(ends: &[usize]) -> Vec<usize> {
    let mut known = vec![1];
    let count = |end: usize| ends.iter().filter(|other| **other == end).count();
    let tidy = ends.iter().map(|end| match end {
        0 => 0,
        end if *end != 1 && count(*end) < 2 => 0,
        end => 1 + known.iter().position(|other| other == end).unwrap_or_else(|| {
            known.push(*end);
            known.len() - 1
        }),
    });
    tidy.collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The rules of the games, as the game sends them.
    pub fn rules() -> Value {
        let names = ["绿萤液", "紫晶粉", "琥珀油", "红磷", "蓝盐", "灰汞"];
        let lab = json!({"names": names, "pick": 4, "tries": 7, "wheel": [4, 2], "gifts": [["fertilizer", 5], ["gold_bait", 3]]});
        let supplies = json!([{"id": "gold_bait", "price": 5}, {"id": "fertilizer", "price": 5}, {"id": "treat", "price": 8}]);
        json!({"supplies": supplies, "zaun": {"lab": lab, "pump": {"coal": 5, "gift": {"silver_wheel": 1}}}})
    }

    /// What the laboratory answers: how many are at the right place, and how many are right but at another place.
    pub fn answer(order: &[usize], right: &[usize]) -> (usize, usize) {
        let exact = order.iter().zip(right).filter(|(one, other)| one == other).count();
        (exact, order.iter().filter(|kind| right.contains(kind)).count() - exact)
    }

    fn orders(kinds: usize, pick: usize) -> Vec<Vec<usize>> {
        let longer = |order: Vec<usize>| (0..kinds).filter(|kind| !order.contains(kind)).map(|kind| [&order[..], &[kind]].concat()).collect::<Vec<_>>();
        (0..pick).fold(vec![vec![]], |orders, _| orders.into_iter().flat_map(longer).collect())
    }

    /// How many tries it takes for each of these orders, after the ones before.
    fn needed(tries: &[Value], possible: Vec<Vec<usize>>) -> Vec<usize> {
        let guess = mixture(&json!(tries), 6, 4).expect("there is something to try");
        let mut answers: BTreeMap<(usize, usize), Vec<Vec<usize>>> = BTreeMap::new();
        for right in possible {
            answers.entry(answer(&guess, &right)).or_default().push(right);
        }
        let after = |((exact, near), left)| match exact {
            4 => vec![tries.len() + 1],
            _ if tries.len() > 8 => panic!("does not come to an end"),
            _ => needed(&[tries, &[json!([guess, exact, near])]].concat(), left),
        };
        answers.into_iter().flat_map(after).collect()
    }

    #[test]
    fn finds_every_mixture_long_before_the_tries_are_used_up() {
        let all = orders(6, 4);
        assert_eq!(all.len(), 360);
        let counts = needed(&[], all);
        assert_eq!((counts.len(), counts.iter().max()), (360, Some(&6)), "the game allows 7");
        assert!(counts.iter().sum::<usize>() < 360 * 41 / 10, "{} tries for all", counts.iter().sum::<usize>());
        // Answers that do not go together mean that the game has other rules now.
        assert_eq!(mixture(&json!([[[0, 1, 2, 3], 0, 0]]), 6, 4), None, "four of six are never all wrong");
    }

    /// Whether the air gets from the bottom to every opening at the top, as the page finds out.
    fn gets_through(grid: &Value, turns: &[usize]) -> bool {
        let (width, height) = (number(&grid["w"]), number(&grid["h"]));
        let kinds: Vec<char> = text(&grid["k"]).chars().collect();
        let open = |cell: i64, side: usize| {
            let sides: &[usize] = match kinds[cell as usize] { 'I' => &[0, 2], 'L' => &[0, 1], _ => &[0, 1, 3] };
            sides.contains(&((side + 8 - turns[cell as usize]) % 4))
        };
        let start = (height - 1) * width + number(&grid["inn"]);
        let mut reached = if open(start, 2) { vec![start] } else { vec![] };
        let mut next = 0;
        while let Some(cell) = reached.get(next).copied() {
            next += 1;
            for (side, (dx, dy)) in [(0, -1), (1, 0), (0, 1), (-1, 0)].into_iter().enumerate() {
                let (x, y) = (cell % width + dx, cell / width + dy);
                let there = y * width + x;
                let inside = (0..width).contains(&x) && (0..height).contains(&y);
                if inside && open(cell, side) && open(there, (side + 2) % 4) && !reached.contains(&there) {
                    reached.push(there);
                }
            }
        }
        list(&grid["outs"]).map(number).all(|out| reached.contains(&out) && open(out, 0))
    }

    /// Lays pipes from the bottom to so many openings on winding ways, fills the rest with any pipes, and turns all of them.
    fn puzzle(seed: u64, width: i64, height: i64, openings: usize) -> Value {
        let mut seed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut random = move |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % below
        };
        loop {
            let inn = random(width as usize) as i64;
            let start = (height - 1) * width + inn;
            let mut sides: BTreeMap<i64, Vec<usize>> = [(start, vec![2])].into();
            let mut outs = Vec::new();
            for way in 0..openings {
                let forks: Vec<i64> = sides.iter().filter(|(_, sides)| sides.len() == 2).map(|(cell, _)| *cell).collect();
                let mut cell = if way == 0 { start } else { forks[random(forks.len())] };
                for _ in 0..200 {
                    let side = [0, 0, 0, 1, 1, 3, 3, 2][random(8)];
                    let (x, y) = (cell % width + [0, 1, 0, -1][side], cell / width + [-1, 0, 1, 0][side]);
                    if y < 0 {
                        sides.get_mut(&cell).unwrap().push(0);
                        outs.push(cell);
                        break;
                    }
                    let there = y * width + x;
                    if (0..width).contains(&x) && y < height && !sides.contains_key(&there) {
                        sides.get_mut(&cell).unwrap().push(side);
                        sides.insert(there, vec![(side + 2) % 4]);
                        cell = there;
                    }
                }
            }
            if outs.len() < openings || sides.values().any(|sides| sides.len() < 2) {
                continue;
            }
            let kind = |cell: i64, random: &mut dyn FnMut(usize) -> usize| match sides.get(&cell).map(|sides| (sides.len(), sides.iter().sum::<usize>())) {
                Some((3, _)) => 'T',
                Some((_, sum)) if sum % 2 == 0 => 'I',
                Some(_) => 'L',
                None => ['I', 'L', 'L', 'T'][random(4)],
            };
            let kinds: String = (0..width * height).map(|cell| kind(cell, &mut random)).collect();
            let turns: Vec<usize> = kinds.chars().map(|_| random(8)).collect();
            return json!({"w": width, "h": height, "k": kinds, "inn": inn, "outs": outs, "r": turns});
        }
    }

    #[test]
    fn turns_the_pipes_until_the_air_gets_through() {
        let small = json!({"w": 2, "h": 2, "k": "LITL", "inn": 0, "outs": [1], "r": [6, 1, 0, 0]});
        let turns = connect(&small).unwrap();
        assert!(gets_through(&small, &turns) && !gets_through(&small, &[2, 1, 0, 0]));
        assert_eq!((turns[0], turns[1] % 2, turns[3]), (2, 0, 3), "nobody turns the first one, which is not needed");
        assert_eq!(connect(&json!({"w": 2, "h": 2, "k": "ILIL", "inn": 0, "outs": [1], "r": [0, 0, 0, 0]})), None, "no way leads there");
        for seed in 0..200 {
            let grid = puzzle(seed, 6, 6 + seed as i64 % 3, 1 + seed as usize % 4);
            let turns = connect(&grid).unwrap_or_else(|| panic!("no way through {grid}"));
            assert!(gets_through(&grid, &turns), "{grid} with {turns:?}");
        }
    }

    #[test]
    fn finds_a_way_whenever_there_is_one_and_turns_as_little_as_possible() {
        let mut found = 0;
        for seed in 0..60 {
            let mut grid = puzzle(seed, 3, 2, 1 + seed as usize % 2);
            grid["outs"] = json!([[0], [1], [2], [0, 1], [0, 2], [1, 2]])[seed as usize % 6].take(); // Mostly somewhere else
            let now: Vec<usize> = list(&grid["r"]).map(|turn| number(turn) as usize % 4).collect();
            let clicks = |turns: &[usize]| turns.iter().zip(&now).map(|(turn, now)| [0, 1, 2, 1][turn.abs_diff(*now)]).sum::<usize>();
            let all = (0..4096).map(|all: usize| (0..6).map(|i| all >> (2 * i) & 3).collect::<Vec<_>>());
            let least = all.filter(|turns| gets_through(&grid, turns)).map(|turns| clicks(&turns)).min();
            let turns = connect(&grid);
            assert_eq!(turns.as_ref().map(|turns| clicks(turns)), least, "{grid}");
            assert!(turns.is_none_or(|turns| gets_through(&grid, &turns)), "{grid}");
            found += least.is_some() as usize;
        }
        assert!((10..50).contains(&found), "{found} of 60 can be solved");
    }

    #[test]
    fn plays_what_is_left_for_today() {
        let grid = json!({"w": 2, "h": 2, "k": "LITL", "inn": 0, "outs": [1], "r": [6, 1, 0, 0]});
        let lab = |state: &str, potion: i64, tries: Value| json!({"state": state, "potion": potion, "tries": tries, "gold": 60, "paid": true, "price": 90});
        let pump = |no: i64, grid: &Value| json!({"no": no, "max": 3, "gold": 20, "paid": true, "grid": grid, "city": {"can": false}});
        let bodies = |zaun: Value| moves(&json!({"zaun": zaun}), &rules()).into_iter().map(|m| (m.name, m.route, m.body)).collect::<Vec<_>>();
        assert_eq!(bodies(json!({"lab": null, "pump": null})), [], "nothing is built yet");
        assert_eq!(bodies(Value::Null), [], "a farm that may not go there yet");
        let both = bodies(json!({"lab": lab("new", 0, json!([])), "pump": pump(1, &grid)}));
        assert_eq!(both.iter().map(|(name, route, _)| (name.as_str(), *route)).collect::<Vec<_>>(), [("炼金实验室", "/act"), ("彭斯卡泵站", "/act")]);
        assert_eq!((&both[0].2["action"], &both[0].2["n"], list(&both[0].2["g"]).count()), (&json!("lab_try"), &json!(0), 4));
        assert_eq!((&both[1].2["action"], &both[1].2["no"], &both[1].2["r"][3]), (&json!("pump_done"), &json!(1), &json!(3)));
        // The game counts the tries, so that none is made twice.
        let second = bodies(json!({"lab": lab("play", 0, json!([[[0, 1, 2, 3], 1, 2]]))}));
        assert_eq!((second.len(), &second[0].2["n"]), (1, &json!(1)));
        assert_ne!(second[0].2["g"], json!([0, 1, 2, 3]));
        // A potion has to be taken before the next mixture. The fertilizer is worth more.
        let take = json!({"action": "lab_take", "i": 0});
        assert_eq!(bodies(json!({"lab": lab("new", 1, json!([]))})).pop().unwrap().2, take);
        assert_eq!(bodies(json!({"lab": lab("won", 1, json!([[[0, 1, 2, 3], 4, 0]]))})).pop().unwrap().2, take);
        for state in ["won", "lost", "bought"] {
            assert_eq!(bodies(json!({"lab": lab(state, 0, json!([])), "pump": pump(3, &Value::Null)})), [], "all done for today");
        }
    }
}

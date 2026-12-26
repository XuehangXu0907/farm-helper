//! Dives for sea finds on the real farm page.
//!
//! The page swims to whatever is clicked and picks it up. This module only decides what to click
//! next, so that the diver is back at the surface before the air runs out.

use crate::browser::{with_page, Browser, GAME};
use crate::menu::{is_true, list, number, text};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

const LOAD_LIMIT: Duration = Duration::from_secs(45);
const TOTAL_LIMIT: Duration = Duration::from_secs(240);
const MAX_CLICKS: u32 = 15; // To get into the water
const PICK_TIME: f64 = 0.8; // Seconds to pick something up
const SPARE_AIR: f64 = 4.0; // Seconds left at the surface, for the time the way up takes the game
const STING: f64 = 5.0; // Seconds of air a jellyfish or an eel costs
const STING_RANGE: f64 = 16.0;

fn cues() -> String {
    let water = r"
    const dive = game?.dive?.();
    if (dive?.player && dive.cameras.main.worldView.width) {
        const bar = document.querySelector('.fg-dive-bar');
        const things = [...dive.nodes.values()].map(t => ({
            id: t.n.i, kind: t.n.kind, item: t.n.item, zone: t.n.zone, x: t.img.x, y: t.img.y,
            at: place(dive, t.img.x, t.img.y),
        }));
        return { dive: {
            air: parseInt(bar?.querySelector('.fg-dive-sec')?.innerText), busy: dive.busy, done: dive.done,
            x: dive.player.x, y: dive.player.y, top: dive.TOP, speed: dive.SPEED, deep: dive.deep, things,
            foes: dive.foes.map(f => ({ kind: f.f.kind, x: f.f.x, y: f.f.y, range: f.f.range })),
        } };
    }";
    let shore = r"
    const button = [...document.querySelectorAll('.fg-btn-wide')].find(b => b.innerText.startsWith('下水'));
    if (button) {
        const box = button.getBoundingClientRect();
        return { start: { x: box.x + box.width / 2, y: box.y + box.height / 2 } };
    }
    if (!game?.rectOf || !game.cameras.main.worldView.width) return {};
    const hut = game.rectOf({ kind: 'dive' });
    return { hut: place(game, hut.x + hut.w / 2, hut.y + hut.h / 2), popup };";
    format!("(() => {{{GAME}{water}{shore}}})()")
}

const GO_UP: &str = "[...document.querySelectorAll('.fg-dive-bar .fg-btn')].pop()?.click()";

/// What the things in the sea sell for.
pub type Prices = HashMap<String, f64>;

struct Water {
    x: f64,
    y: f64,
    top: f64,
    speed: f64,
    air: f64,
}

/// What something is worth, in gold.
fn worth(thing: &Value, prices: &Prices) -> f64 {
    let price = prices.get(text(&thing["item"])).copied();
    match text(&thing["kind"]) {
        "bubble" => 12.0, // More air is time for one or two more finds
        "sand" => 4.0,    // Often empty
        "chest" => price.unwrap_or(25.0),
        "giant" => price.unwrap_or(30.0),
        "clam" => price.unwrap_or(15.0),
        "school" => price.unwrap_or(3.0) * 2.0,
        _ => price.unwrap_or(5.0),
    }
}

/// Whether the straight way passes close to where a jellyfish or an eel moves.
fn meets_foe(from: (f64, f64), to: (f64, f64), foes: &Value) -> bool {
    list(foes).any(|foe| {
        let part = |name: &str| foe[name].as_f64().unwrap_or(0.0);
        let (wide, high) = if foe["kind"] == "eel" { (part("range"), 3.0) } else { (6.0, part("range")) };
        (0..=20).any(|step| {
            let share = f64::from(step) / 20.0;
            let (x, y) = (from.0 + (to.0 - from.0) * share, from.1 + (to.1 - from.1) * share);
            let (dx, dy) = ((x - part("x")).abs() - wide, (y - part("y")).abs() - high);
            dx.max(0.0).hypot(dy.max(0.0)) < STING_RANGE
        })
    })
}

/// The find that pays best for its time and still leaves enough air for the way up.
fn next_find<'a>(water: &Water, things: &'a Value, foes: &Value, deep: i64, prices: &Prices) -> Option<&'a Value> {
    let score = |thing: &Value| {
        let (x, y) = (thing["x"].as_f64()?, thing["y"].as_f64()?);
        let mut time = (x - water.x).hypot(y - water.y) / water.speed + PICK_TIME;
        if meets_foe((water.x, water.y), (x, y), foes) {
            time += STING;
        }
        let way_up = (y - water.top).max(0.0) / water.speed + if meets_foe((x, y), (x, water.top), foes) { STING } else { 0.0 };
        (time + way_up + SPARE_AIR <= water.air).then(|| worth(thing, prices) / time)
    };
    list(things)
        .filter(|t| number(&t["zone"]) <= deep && is_true(&t["at"]["clear"]))
        .filter_map(|t| Some((score(t)?, t)))
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, thing)| thing)
}

/// Makes one dive. Returns whether the air ran out.
pub fn play(url: &str, profile: &Path, prices: &Prices) -> Result<bool, String> {
    with_page(url, profile, |browser| dive(browser, prices))
}

/// The dive as the log tells it.
pub fn outcome(brought: &[String], late: bool) -> String {
    let found = if brought.is_empty() { "什么也没捞到".to_owned() } else { format!("捞到 {}", brought.join("、")) };
    if late { format!("{found}，氧气用完了，丢了一半") } else { found }
}

fn point(at: &Value) -> (f64, f64) {
    (at["x"].as_f64().unwrap_or(0.0), at["y"].as_f64().unwrap_or(0.0))
}

fn dive(browser: &mut Browser, prices: &Prices) -> Result<bool, String> {
    browser.show_all()?;
    let cues = cues();
    let started = Instant::now();
    let (mut clicks, mut under, mut late) = (0, false, false);
    while started.elapsed() < TOTAL_LIMIT {
        let seen = browser.evaluate(&cues)?;
        let water = &seen["dive"];
        if water.is_object() {
            let part = |name: &str| water[name].as_f64().unwrap_or(0.0);
            under = true;
            late = water["air"].as_f64().map_or(late, |air| air <= 0.0);
            if !is_true(&water["busy"]) && !is_true(&water["done"]) && part("air") > 0.0 {
                let now = Water { x: part("x"), y: part("y"), top: part("top"), speed: part("speed").max(1.0), air: part("air") };
                match next_find(&now, &water["things"], &water["foes"], number(&water["deep"]), prices) {
                    Some(thing) => browser.click(point(&thing["at"]))?,
                    None => drop(browser.evaluate(GO_UP)?),
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            std::thread::sleep(Duration::from_millis(60));
            continue;
        }
        if under {
            return Ok(late); // Back on the shore
        }
        let target = if seen["start"].is_object() { &seen["start"] } else { &seen["hut"] };
        if !target.is_object() {
            if started.elapsed() > LOAD_LIMIT {
                return Err("网页打开太慢".into());
            }
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        clicks += 1;
        if clicks > MAX_CLICKS {
            return Err("下不了水".into());
        }
        if seen["hut"].is_object() && is_true(&seen["popup"]) {
            browser.escape()?;
        } else {
            browser.click(point(target))?;
        }
        std::thread::sleep(Duration::from_millis(if seen["start"].is_object() { 2500 } else { 700 }));
    }
    Err("潜得太久了".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn thing(id: i64, item: &str, x: f64, y: f64) -> Value {
        json!({"id": id, "kind": "item", "item": item, "zone": 1, "x": x, "y": y, "at": {"clear": true}})
    }

    fn sea(prices: &[(&str, f64)]) -> Prices {
        prices.iter().map(|(id, price)| (id.to_string(), *price)).collect()
    }

    fn choice(air: f64, things: Value, foes: Value) -> Option<i64> {
        let prices = sea(&[("shell", 2.0), ("pearl", 47.0)]);
        let water = Water { x: 160.0, y: 50.0, top: 40.0, speed: 48.0, air };
        next_find(&water, &things, &foes, 2, &prices).map(|t| number(&t["id"]))
    }

    #[test]
    fn picks_the_best_find_that_leaves_air_for_the_way_up() {
        let things = json!([thing(1, "shell", 160.0, 100.0), thing(2, "pearl", 160.0, 400.0)]);
        assert_eq!(choice(45.0, things.clone(), json!([])), Some(2));
        assert_eq!(choice(15.0, things.clone(), json!([])), Some(1), "the pearl is too deep for this little air");
        assert_eq!(choice(5.0, things.clone(), json!([])), None);
        let mut deep = thing(3, "pearl", 160.0, 400.0);
        deep["zone"] = json!(3);
        assert_eq!(choice(45.0, json!([deep]), json!([])), None, "the suit does not stand that depth");
    }

    #[test]
    fn swims_around_jellyfish_when_it_can() {
        let things = json!([thing(1, "shell", 60.0, 150.0), thing(2, "shell", 260.0, 150.0)]);
        let jelly = json!([{"kind": "jelly", "x": 210.0, "y": 100.0, "range": 20.0}]);
        assert!(meets_foe((160.0, 50.0), (260.0, 150.0), &jelly));
        assert_eq!(choice(45.0, things, jelly), Some(1));
        let eel = json!([{"kind": "eel", "x": 160.0, "y": 200.0, "range": 60.0}]);
        assert!(meets_foe((160.0, 50.0), (160.0, 300.0), &eel));
        assert!(!meets_foe((160.0, 50.0), (160.0, 150.0), &eel));
    }

    /// Plays against a local copy of the farm page. Needs the test server.
    #[test]
    #[ignore]
    fn dives_on_a_copy_of_the_page() {
        let server = std::env::var("FARM_TEST_SERVER").unwrap();
        let folder = std::path::PathBuf::from(std::env::var("FARM_TEST_PROFILES").unwrap());
        let runs = [81, 82].map(|farm| {
            let (server, profile) = (server.clone(), folder.join(format!("dive{farm}")));
            let prices = sea(&[("nautilus", 23.0), ("pearl", 47.0), ("conch", 10.0), ("red_coral", 10.0), ("urchin", 8.0)]);
            std::thread::spawn(move || {
                let started = Instant::now();
                let late = play(&format!("{server}/farm/dive{farm}"), &profile, &prices).unwrap();
                println!("dive{farm} took {}s", started.elapsed().as_secs());
                assert!(!late, "the air ran out");
            })
        });
        let failed = runs.into_iter().filter_map(|run| run.join().err()).count();
        assert_eq!(failed, 0);
    }
}

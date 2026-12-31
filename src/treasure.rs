//! The treasure contest: where on the island to dig for the first chest, and how to get there.
//!
//! Everybody looks for their own chests. A pit shows a red flag when a chest is right beside it, a yellow one when a chest is
//! near, and none otherwise. The first points are enough for the prize that everybody gets for taking part. The places are for
//! those who dig themselves, so the app goes home then and knows nothing about digging on. It only comes back for the last
//! minute, when all dig for one big chest together and a few strikes bring everybody a coin.

use crate::menu::{grouped, is_true, list, number, text};
use crate::walk::{face, Ground, Walk};
use serde_json::{json, Value};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

/// The farm comes to the island this many seconds before it can dig there, so that the first dig is in time.
pub const AHEAD: f64 = 30.0;

const COLUMNS: i32 = 50; // Of cells that can be dug, 16 pixels wide
const ROWS: i32 = 40;
const CELLS: usize = (COLUMNS * ROWS) as usize;
const STAY: f64 = AHEAD + 15.0; // Nobody goes home when the big chest comes up this soon
const NEED: i64 = 3; // Strikes that the big chest asks from everybody, unless the game says something else
const LANDING: (f64, f64) = (400.0, 536.0); // Where everybody comes ashore
const MIDDLE: (f64, f64) = (400.0, 312.0); // The big chest of the last minute
const GAP: f64 = 1.2; // Seconds between two strikes, unless the game says something else
const LAST_MINUTE: f64 = 60.0; // How long everybody digs for the big chest, unless the game says something else
const SLACK: f64 = 0.03; // The game must never think that two strikes came too fast
const MORE_SLACK: f64 = 0.05; // Added each time that it did
const MOST_SLACK: f64 = 1.5;
const MOMENT: f64 = 0.1; // The clock of the game is only known about as well as this, in seconds
const AGAIN: f64 = 0.4; // Before asking again whether the contest has gone on
const ANSWER: f64 = 0.45; // The game mostly answers within this time
const REPORT: f64 = 1.0; // On a longer way the game hears about every second where the figure is
const SILENCE: f64 = 3.0; // And otherwise after this time
/// One cell can be refused, because the map is not quite right. After this many in a row something else is wrong.
const REFUSALS: usize = 12;

const NEAR: usize = 2; // How many columns or rows a yellow flag probably tells about. The game does not say it
const ROUNDS: usize = 6; // Then the chances of the cells hardly change any more
const FIRST_CHESTS: f64 = 5.0; // About how many are hidden at a time, until the flags tell more
const NEWS_WORTH: f64 = 0.5; // What it is worth to know more, compared with a chest
const GROUND_WORTH: f64 = 0.08; // And for each cell that no flag has told about yet
const LATE: f64 = 25.0; // In the last seconds there is no time to use what is learned
const WHIM: f64 = 0.02; // How much luck adds to a cell at most. It only decides between cells that are about as good as each other

/// The land of the island, as the page draws it.
struct Island {
    soil: Vec<bool>,
    ground: Ground,
    /// The places to stand for each cell, and for the big chest.
    beside: Vec<Vec<usize>>,
    middle: Vec<usize>,
}

/// The file has the cells, an empty line, and the places to stand on, which are half as wide.
static ISLAND: LazyLock<Island> = LazyLock::new(|| {
    let rows: Vec<&str> = include_str!("island.txt").lines().collect();
    let (soil, ground) = rows.split_at(ROWS as usize);
    let soil: Vec<bool> = soil.iter().flat_map(|row| row.bytes()).map(|sign| sign == b'.').collect();
    let ground = Ground::read(&ground[1..]);
    let beside = (0..CELLS).map(|cell| {
        let (x, y) = center(cell);
        if soil[cell] { ground.places(|a, b| (7.0..=19.0).contains(&(a - x).hypot(b - y))) } else { vec![] }
    });
    let beside = beside.collect();
    let middle = ground.places(|x, y| ((x - MIDDLE.0) / 44.0).powi(2) + ((y - MIDDLE.1) / 20.0).powi(2) < 1.0);
    Island { soil, ground, beside, middle }
});

/// The middle of a cell.
fn center(cell: usize) -> (f64, f64) {
    let (column, row) = (cell as i32 % COLUMNS, cell as i32 / COLUMNS);
    (f64::from(column * 16 + 8), f64::from(row * 16 + 8))
}

/// How many columns or rows two cells are apart, whichever is more.
fn apart(one: usize, other: usize) -> usize {
    let columns = COLUMNS as usize;
    (one % columns).abs_diff(other % columns).max((one / columns).abs_diff(other / columns))
}

/// The cells around one, up to so many columns and rows away.
fn around(cell: usize, reach: usize) -> impl Iterator<Item = usize> {
    let (column, row, reach) = (cell as i32 % COLUMNS, cell as i32 / COLUMNS, reach as i32);
    let rows = (row - reach).max(0)..=(row + reach).min(ROWS - 1);
    let columns = (column - reach).max(0)..=(column + reach).min(COLUMNS - 1);
    rows.flat_map(move |r| columns.clone().map(move |c| (r * COLUMNS + c) as usize)).filter(move |other| *other != cell)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Pit {
    /// Nobody has dug here.
    Closed,
    /// It tells nothing, because a chest was here or the game does not let anybody dig.
    Blank,
    /// No chest is near, one is near, and one is right beside it.
    Gray,
    Yellow,
    Red,
}

impl Pit {
    fn read(color: &str) -> Self {
        match color {
            "" => Pit::Closed,
            "gray" => Pit::Gray,
            "yellow" => Pit::Yellow,
            "red" => Pit::Red,
            _ => Pit::Blank,
        }
    }
}

/// A number from 0 to 1 for each cell, which another farm most likely has for another cell.
fn whim(luck: u64, cell: usize) -> f64 {
    let mut hasher = DefaultHasher::new();
    (luck, cell).hash(&mut hasher);
    hasher.finish() as f64 / u64::MAX as f64
}

/// What the flags tell about the chests that are still hidden.
struct Clues {
    pits: Vec<Pit>,
    /// How likely a chest is in a cell that nothing is known about, and in each cell.
    density: f64,
    chance: Vec<f64>,
}

impl Clues {
    fn new() -> Self {
        let soil = ISLAND.soil.iter().filter(|soil| **soil).count();
        Self { pits: vec![Pit::Closed; CELLS], density: FIRST_CHESTS / soil as f64, chance: vec![0.0; CELLS] }
    }

    /// Works out how likely a chest is in each cell. Every flag makes the cells more likely that it can mean, again and again
    /// until all flags agree.
    fn weigh(&mut self) {
        // A chest can be wherever nobody has dug yet, but not beside a pit without a red flag.
        let mut open: Vec<bool> = (0..CELLS).map(|cell| ISLAND.soil[cell] && self.pits[cell] == Pit::Closed).collect();
        for pit in (0..CELLS).filter(|pit| [Pit::Gray, Pit::Yellow].contains(&self.pits[*pit])) {
            around(pit, 1).for_each(|cell| open[cell] = false);
        }
        // The logarithms of the odds, and what each flag adds to them.
        let mut odds = vec![(self.density / (1.0 - self.density)).ln(); CELLS];
        let mut flags: Vec<Vec<(usize, f64)>> = Vec::new();
        for pit in 0..CELLS {
            let reach = match self.pits[pit] {
                Pit::Red => 1,
                Pit::Yellow => NEAR,
                _ => continue,
            };
            flags.push(around(pit, reach).filter(|cell| open[*cell]).map(|cell| (cell, 0.0)).collect());
        }
        for _ in 0..ROUNDS {
            for flag in &mut flags {
                let empty: Vec<f64> = flag.iter().map(|(cell, added)| 1.0 / (1.0 + (odds[*cell] - added).exp())).collect();
                let all: f64 = empty.iter().product();
                for ((cell, added), empty) in flag.iter_mut().zip(empty) {
                    let others = all / empty.max(1e-9); // How likely no other cell has the chest of this flag
                    let new = 0.5 * *added - 0.5 * (1.0 - others + 2e-3).ln();
                    odds[*cell] += new - *added;
                    *added = new;
                }
            }
        }
        for (cell, chance) in self.chance.iter_mut().enumerate() {
            *chance = if open[cell] { 1.0 / (1.0 + (-odds[cell]).exp()) } else { 0.0 };
        }
        let soil = ISLAND.soil.iter().filter(|soil| **soil).count() as f64;
        self.density += 0.1 * ((self.chance.iter().sum::<f64>() + 1.0) / soil - self.density);
    }

    /// The cell that brings most for the time it takes to dig there. `seconds` tells how long that is for each cell, and `left`
    /// how long the contest still runs. With another `luck` it is another one of several good cells.
    fn best(&self, seconds: &[f64], left: f64, luck: u64) -> Option<usize> {
        let mut seen = vec![false; CELLS];
        for pit in (0..CELLS).filter(|pit| self.pits[*pit] >= Pit::Gray) {
            around(pit, NEAR).for_each(|cell| seen[cell] = true);
        }
        let surprise = |chance: f64| if chance > 1e-12 { -chance * chance.ln() } else { 0.0 };
        let worth = |cell: usize| {
            let (mut beside, mut far, mut ground) = (1.0, 1.0, 0);
            for other in around(cell, NEAR) {
                let empty = 1.0 - self.chance[other];
                if apart(cell, other) == 1 { beside *= empty } else { far *= empty }
                ground += i32::from(ISLAND.soil[other] && !seen[other]);
            }
            let (chest, none) = (self.chance[cell], 1.0 - self.chance[cell]);
            let news = surprise(chest) + surprise(none * (1.0 - beside)) + surprise(none * beside * (1.0 - far)) + surprise(none * beside * far);
            let use_of_news = NEWS_WORTH * (left / LATE).min(1.0);
            // The first minutes are for all of the ground, the last ones for what is known.
            let use_of_ground = GROUND_WORTH * left / 540.0;
            (chest + use_of_news * news + use_of_ground * f64::from(ground)) / (seconds[cell] + 0.3)
        };
        let cells = (0..CELLS).filter(|cell| ISLAND.soil[*cell] && self.pits[*cell] == Pit::Closed && seconds[*cell] <= left);
        cells.map(|cell| (cell, worth(cell) * (1.0 + WHIM * whim(luck, cell)))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(cell, _)| cell)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Wait,
    Play,
    /// The last minute, when all dig for one big chest.
    Boss,
    Done,
}

/// What to do next in the contest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Tell the game where the figure is, and hear what is new.
    Look,
    /// Dig in this cell, or for the big chest in the middle.
    Dig(Option<usize>),
    /// What the figure came for is there, or the contest is over.
    Leave,
}

/// When a contest begins, when its last minute begins, and when it ends.
pub fn times(contest: &Value, rules: &Value) -> Option<[f64; 3]> {
    let (start, end) = contest["start"].as_f64().zip(contest["end"].as_f64())?;
    Some([start, end - rules["final"].as_f64().unwrap_or(LAST_MINUTE), end])
}

/// One visit to the island, for the first points or for the big chest of the last minute. All times are those of the game.
pub struct Hunt {
    luck: u64,
    start: f64,
    last_minute: f64,
    end: f64,
    gap: f64,
    phase: Phase,
    clues: Clues,
    walk: Walk,
    target: Option<usize>,
    /// The game takes no strike before this.
    ready: f64,
    slack: f64,
    looked: f64,
    /// The last news from the island, from the people there and from the whole world that this farm has heard.
    heard: Value,
    people: Value,
    world: Value,
    refused: usize,
    digs: usize,
    score: i64,
    /// The points from an earlier visit.
    before: Option<i64>,
    /// How many strikes the big chest needs, how many the game has counted, and how many of them are from this visit.
    need: i64,
    counted: i64,
    struck: i64,
}

impl Hunt {
    /// `contest` tells when it is, and `rules` how it goes. `luck` is any number, best another one at each farm.
    pub fn new(contest: &Value, rules: &Value, luck: u64) -> Self {
        let [start, last_minute, end] = times(contest, rules).unwrap_or_default();
        Self {
            luck,
            start,
            last_minute,
            end,
            gap: rules["gap"].as_f64().unwrap_or(GAP),
            phase: Phase::Wait,
            clues: Clues::new(),
            walk: Walk::new(&ISLAND.ground, LANDING),
            target: None,
            ready: start,
            slack: SLACK,
            looked: 0.0,
            heard: Value::Null,
            people: json!(0),
            world: json!(0),
            refused: 0,
            digs: 0,
            score: 0,
            before: None,
            need: rules["need"].as_i64().unwrap_or(NEED),
            counted: 0,
            struck: 0,
        }
    }

    /// What to do next, and when.
    pub fn next(&mut self, now: f64) -> (f64, Step) {
        // A step that is due when the next part of the contest begins waits for the game to say so.
        let looked = self.looked;
        let ask = |since: f64| (now.max(since + MOMENT).max(looked + AGAIN), Step::Look);
        let wait = |until: f64| (now.max((looked + SILENCE).min(until + MOMENT)), Step::Look);
        match self.phase {
            Phase::Done => (now, Step::Leave),
            _ if self.strikes() >= self.need => (now, Step::Leave),
            Phase::Wait | Phase::Play if self.score > 0 && now < self.last_minute - STAY => (now, Step::Leave),
            _ if self.looked == 0.0 => (now, Step::Look),
            Phase::Wait if now >= self.start => ask(self.start),
            Phase::Wait => {
                self.aim(now); // So the first dig needs no walk
                wait(self.start)
            }
            Phase::Play if now >= self.last_minute => ask(self.last_minute),
            Phase::Play if self.score > 0 => {
                self.go_to_the_middle(now); // And neither does the first strike
                wait(self.last_minute)
            }
            Phase::Play => {
                self.aim(now);
                let at = self.ready.max(self.walk.end().time);
                let late = self.target.is_none() || at > self.last_minute - MOMENT;
                let (at, step) = if late { ask(self.last_minute) } else { (at, Step::Dig(self.target)) };
                self.or_report(now, at, step)
            }
            Phase::Boss => {
                let at = self.ready.max(self.walk.end().time);
                if at > self.end - MOMENT { (now, Step::Leave) } else { self.or_report(now, at, Step::Dig(None)) }
            }
        }
    }

    /// The game hears now and then where the figure is, as long as that does not hold it up.
    fn or_report(&self, now: f64, at: f64, step: Step) -> (f64, Step) {
        let silence = if at - now > REPORT + ANSWER { REPORT } else { SILENCE };
        let report = now.max(self.looked + silence);
        if report + ANSWER < at { (report, Step::Look) } else { (now.max(at), step) }
    }

    /// The strikes at the big chest so far. If the game does not count them, the figure does.
    fn strikes(&self) -> i64 {
        self.counted.max(self.struck)
    }

    /// Sets out for the big chest, unless the figure is there or on its way.
    fn go_to_the_middle(&mut self, now: f64) {
        if !ISLAND.middle.contains(&ISLAND.ground.place_at(self.walk.end().at)) {
            self.walk.turn(now, |ways| ways.nearest(&ISLAND.middle));
        }
    }

    /// Chooses the next cell and sets out for it.
    fn aim(&mut self, now: f64) {
        if self.target.is_some() {
            return;
        }
        self.clues.weigh();
        let (clues, left, wait) = (&self.clues, self.last_minute - now.max(self.start), (self.ready - now).max(0.0));
        let mut target = None;
        self.walk.turn(now, |ways| {
            let seconds: Vec<f64> = ISLAND.beside.iter().map(|places| ways.nearest(places).map_or(f64::MAX, |place| ways.seconds[place].max(wait))).collect();
            let best = clues.best(&seconds, left, self.luck)?;
            target = Some(best);
            ways.nearest(&ISLAND.beside[best])
        });
        self.target = target;
    }

    /// The route and the body for a step at this time.
    pub fn request(&mut self, now: f64, step: Step) -> (&'static str, Value) {
        let ((x, y), direction) = self.walk.at(now);
        let goal = match step {
            Step::Dig(None) => MIDDLE,
            _ => self.target.map_or(MIDDLE, center),
        };
        let direction = direction.unwrap_or((goal.0 - x, goal.1 - (y - 6.0)));
        let round = |pixels: f64| (pixels * 10.0).round() / 10.0;
        let mut body = json!({"dseq": self.heard, "x": round(x), "y": round(y), "face": face(direction), "moving": self.walk.end().time > now});
        match step {
            Step::Dig(cell) => {
                if let Some(cell) = cell {
                    body["cell"] = json!(cell);
                }
                self.ready = now + self.gap + self.slack;
                ("/dig", body)
            }
            _ => {
                (body["at"], body["since"], body["world"]) = (json!("dig"), self.people.clone(), self.world.clone());
                ("/presence", body)
            }
        }
    }

    /// Takes in the answer to a step. An error means that it makes no sense to go on.
    pub fn told(&mut self, now: f64, step: Step, reply: &Value) -> Result<(), String> {
        let (fine, error) = (is_true(&reply["ok"]), text(&reply["error"]));
        if step == Step::Look {
            self.looked = now;
            if !fine {
                // The page also leaves then, and asks again after any other trouble.
                self.phase = if error == "arena_closed" { Phase::Done } else { self.phase };
                return if error == "arena_closed" { Ok(()) } else { self.refuse(reply) };
            }
            (self.people, self.world) = (reply["seq"].clone(), reply["wseq"].clone());
            self.hear(now, &reply["dig"]);
            return Ok(());
        }
        let Step::Dig(target) = step else { return Ok(()) };
        self.target = None;
        if fine {
            match target {
                Some(_) => self.digs += 1,
                None => self.struck += 1,
            }
            self.refused = 0;
            self.hear(now, &reply["dig"]);
            // The news of the island should tell what came to light. If they do not, the answer itself does.
            if let Some(cell) = target.filter(|cell| self.clues.pits[*cell] == Pit::Closed) {
                self.clues.pits[cell] = Pit::read(text(&reply["color"])).max(Pit::Blank);
            }
            return Ok(());
        }
        match error {
            "too_fast" => {
                self.slack = (self.slack + MORE_SLACK).min(MOST_SLACK);
                Ok(())
            }
            // The next part of the contest has begun.
            "over" => {
                self.ready = now;
                self.looked = 0.0;
                self.refuse(reply)
            }
            _ => {
                if let Some(cell) = target {
                    self.clues.pits[cell] = Pit::Blank;
                }
                // Somebody else was faster there. However often that happens, nothing is wrong.
                if error == "dug" { Ok(()) } else { self.refuse(reply) }
            }
        }
    }

    fn refuse(&mut self, reply: &Value) -> Result<(), String> {
        self.refused += 1;
        if self.refused < REFUSALS { Ok(()) } else { Err(text(&reply["msg"]).to_owned()) }
    }

    /// Nobody knows whether the game got the last request. The next news will tell.
    pub fn lost(&mut self, _now: f64) {
        self.target = None;
        self.looked = 0.0;
    }

    fn hear(&mut self, now: f64, news: &Value) {
        if !news.is_object() {
            return;
        }
        self.heard = news["seq"].clone();
        let before = self.phase;
        self.phase = match text(&news["phase"]) {
            "wait" => Phase::Wait,
            "play" => Phase::Play,
            "boss" => Phase::Boss,
            _ => Phase::Done,
        };
        if is_true(&news["whole"]) {
            self.clues.pits.fill(Pit::Closed);
        }
        for pit in list(&news["pits"]) {
            if let Some(cell) = pit[0].as_u64().map(|cell| cell as usize).filter(|cell| *cell < CELLS) {
                self.clues.pits[cell] = Pit::read(text(&pit[1]));
            }
        }
        if self.target.is_some_and(|target| self.clues.pits[target] != Pit::Closed) {
            self.target = None;
        }
        if news["me"].is_object() {
            self.score = number(&news["me"]["score"]);
        }
        self.before.get_or_insert(self.score);
        if news["boss"].is_object() {
            self.counted = number(&news["boss"]["mine"]);
        }
        if self.phase == Phase::Boss && before != Phase::Boss {
            self.target = None;
            self.go_to_the_middle(now);
        }
    }

    /// How it goes, in a few words.
    pub fn standing(&self, now: f64) -> String {
        if now < self.start {
            return "挖宝大赛马上开始".into();
        }
        let left = (self.end - now).max(0.0) as i64;
        format!("挖宝大赛进行中，还剩 {} 分 {} 秒", left / 60, left % 60)
    }

    /// What came of this visit. Nothing if the figure never dug. The place is not known before the contest is over.
    pub fn summary(&self) -> Option<String> {
        let (dug, struck, points) = (self.digs > 0, self.struck > 0, self.score - self.before.unwrap_or(0));
        let words = [
            dug.then(|| format!("挖了 {} 下", self.digs)),
            struck.then(|| format!("大宝箱挖了 {} 铲", self.strikes())),
            (struck && self.strikes() < self.need).then(|| format!("没挖满 {} 铲", self.need)),
            (points > 0 || dug && !struck).then(|| format!("得 {points} 分")),
        ];
        (dug || struck).then(|| words.into_iter().flatten().collect::<Vec<String>>().join("，"))
    }
}

/// What the game gives to somebody in the contest, to go behind the place. Whoever wins no gold gets something for taking part,
/// and everybody who has helped with the big chest gets a coin.
pub fn prize(me: &Value, catalog: &Value) -> String {
    let (gold, coins, join) = (number(&me["gold"]), number(&me["coin"]), &catalog["dig"]["join"]);
    let name = |id: &Value| {
        let mut items = ["supplies", "items", "props"].iter().flat_map(|kind| list(&catalog[kind]));
        items.find(|item| item["id"] == *id).map(|item| text(&item["name"]))
    };
    let prize = match name(&join[0]) {
        _ if gold > 0 => Some(format!("奖 {} 金币", grouped(gold))),
        item => item.map(|item| format!("参与奖 {item} ×{}", number(&join[1]))),
    };
    let coin = name(&catalog["event_token"]["dig"]).filter(|_| coins > 0).map(|coin| format!("{coin} ×{coins}"));
    let all: Vec<String> = prize.into_iter().chain(coin).collect();
    if all.is_empty() { String::new() } else { format!("，{}", all.join("，")) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const SIZES: [(&str, i64); 3] = [("small", 3), ("mid", 5), ("big", 10)];

    /// Plays the game's part in a contest with one visitor, and fails when that one does what the page would not do.
    pub(crate) struct Host {
        pub contest: Value,
        pub rules: Value,
        start: f64,
        last_minute: f64,
        end: f64,
        gap: f64,
        near: fn(usize, usize) -> bool,
        seed: u64,
        chests: Vec<usize>,
        pits: BTreeMap<usize, &'static str>,
        /// Everything that changed on the island, in order.
        news: Vec<(usize, &'static str)>,
        struck: f64,
        seen: Option<(f64, f64, f64)>,
        looked: f64,
        pub hasty: usize,
        pub digs: usize,
        pub found: i64,
        pub score: i64,
        pub mine: i64,
        pub left: bool,
        /// The game refuses digging here, whatever the map says.
        pub shut: Vec<usize>,
        /// The color of a new pit stands only in the answer to the dig, not in the news of the island.
        pub mute: bool,
        /// The longest time without a word from the figure on the island.
        pub silence: f64,
        /// How many pixels further than expected the figure may be, because requests take different times.
        pub blur: f64,
        /// When all together have opened the big chest. Whoever has not dug enough yet can go on.
        burst: f64,
    }

    impl Host {
        /// `near` tells for the larger and the smaller distance whether a yellow flag still tells about a chest there.
        pub fn new(start: f64, [play, boss]: [f64; 2], gap: f64, chests: usize, near: fn(usize, usize) -> bool, seed: u64) -> Self {
            let (last_minute, end) = (start + play, start + play + boss);
            let contest = json!({"open": true, "from": start - 300.0, "start": start, "end": end, "until": end + 60.0});
            let points: serde_json::Map<String, Value> = SIZES.iter().map(|(size, points)| (size.to_string(), json!(points))).collect();
            let rules = json!({"final": boss, "gap": gap, "points": points, "need": 3, "boss": 10, "join": ["fertilizer", 3]});
            let mut host = Self {
                contest, rules, start, last_minute, end, gap, near, seed: seed * 2 + 1, chests: vec![], pits: BTreeMap::new(), news: vec![],
                struck: 0.0, seen: None, looked: start, hasty: 0, digs: 0, found: 0, score: 0, mine: 0, left: false, shut: vec![], mute: false, silence: 0.0, blur: 8.0, burst: f64::MAX,
            };
            (0..chests).for_each(|_| host.hide());
            host
        }

        /// Lets the last minute begin at this time.
        pub fn big_chest_at(&mut self, time: f64) {
            self.end += time - self.last_minute;
            self.last_minute = time;
            (self.contest["end"], self.contest["until"]) = (json!(self.end), json!(self.end + 60.0));
        }

        fn random(&mut self, below: usize) -> usize {
            self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.seed >> 33) as usize) % below
        }

        /// Puts a chest where no other one is.
        fn hide(&mut self) {
            let soil: Vec<usize> = include_str!("island.txt").lines().take(40).flat_map(|line| line.bytes()).enumerate().filter(|(_, sign)| *sign == b'.').map(|(cell, _)| cell).collect();
            loop {
                let cell = soil[self.random(soil.len())];
                if !self.chests.contains(&cell) {
                    return self.chests.push(cell);
                }
            }
        }

        fn color(&self, cell: usize) -> &'static str {
            let apart = |other: &usize| {
                let (x, y) = ((cell % 50).abs_diff(other % 50), (cell / 50).abs_diff(other / 50));
                (x.max(y), x.min(y))
            };
            let far: Vec<(usize, usize)> = self.chests.iter().map(apart).collect();
            let near = |(most, least): &(usize, usize)| (self.near)(*most, *least);
            if far.iter().any(|(most, _)| *most < 2) { "red" } else if far.iter().any(near) { "yellow" } else { "gray" }
        }

        /// What happened on the island since the visitor heard of it.
        fn island(&self, now: f64, heard: &Value) -> Value {
            let phase = if now < self.start { "wait" } else if now < self.last_minute { "play" } else if now < self.end { "boss" } else { "done" };
            let since = heard.as_u64().map_or(0, |seq| seq as usize);
            let whole = heard.is_null();
            let mut pits: Vec<(usize, &str)> = if whole { self.pits.iter().map(|(cell, color)| (*cell, *color)).collect() } else { self.news[since..].to_vec() };
            if phase != "play" {
                pits.clear(); // Only the big chest counts in the end
            }
            let boss = if phase == "boss" { json!({"hp": 50 - 10 * self.mine, "max": 50, "open": now >= self.burst, "mine": self.mine}) } else { Value::Null };
            let me = json!({"score": self.score, "chests": self.found, "rank": if self.score > 0 { json!(2) } else { Value::Null }});
            json!({"game": "g1", "seq": self.news.len(), "whole": whole, "phase": phase, "start": self.start, "final": self.last_minute, "end": self.end, "pits": pits, "boss": boss, "me": me, "top": []})
        }

        /// The figure cannot be somewhere else than it can walk to.
        fn watch(&mut self, now: f64, body: &Value) -> (f64, f64) {
            let (x, y) = (body["x"].as_f64().unwrap(), body["y"].as_f64().unwrap());
            assert!(["up", "down", "left", "right"].contains(&body["face"].as_str().unwrap()) && body["moving"].is_boolean(), "{body}");
            let (at, was_x, was_y) = self.seen.unwrap_or((now, 400.0, 536.0));
            let way = (x - was_x).hypot(y - was_y);
            assert!(way <= 72.0 * (now - at) + self.blur, "{way} px in {} s", now - at);
            if self.seen.is_some() {
                self.silence = self.silence.max(now - self.looked);
            }
            self.seen = Some((now, x, y));
            (x, y)
        }

        pub fn answer(&mut self, now: f64, route: &str, body: &Value) -> Value {
            if body["leave"] == true {
                (self.left, self.seen) = (true, None); // Whoever comes back lands where everybody does
                return json!({"ok": true, "now": now});
            }
            if now < self.start - 300.0 || now >= self.end + 60.0 {
                return json!({"ok": false, "error": "arena_closed", "msg": "岛关门了", "now": now});
            }
            let (x, y) = self.watch(now, body);
            if route == "/presence" {
                assert_eq!(body["at"], "dig");
                assert!(body["since"].is_number() && body["world"].is_number() && body.get("dseq").is_some(), "{body}");
                self.looked = now;
                return json!({"ok": true, "at": "dig", "people": [], "dig": self.island(now, &body["dseq"]), "seq": 5, "wseq": 7, "now": now});
            }
            assert_eq!(route, "/dig");
            assert_eq!(body["moving"], false, "nobody digs while walking");
            let refuse = |error: &str, msg: &str| json!({"ok": false, "error": error, "msg": msg, "now": now});
            if now < self.start || now >= self.end {
                return refuse("over", "没在比赛");
            }
            if now - self.struck < self.gap - 0.005 {
                self.hasty += 1;
                return refuse("too_fast", "慢点");
            }
            let heard = &body["dseq"];
            let Some(cell) = body["cell"].as_u64().map(|cell| cell as usize) else {
                assert!(((x - 400.0) / 45.0).powi(2) + ((y - 312.0) / 21.0).powi(2) <= 1.0, "{body} is too far from the big chest");
                if now < self.last_minute {
                    return refuse("early", "大宝箱还没出来");
                }
                assert!(self.mine < 3, "it has dug enough there");
                self.struck = now;
                self.mine += 1;
                let gain = if self.mine == 3 { 10 } else { 0 };
                self.score += gain;
                return json!({"ok": true, "kind": "boss", "gain": gain, "dig": self.island(now, heard), "now": now});
            };
            let far = (x - (cell % 50 * 16 + 8) as f64).hypot(y - (cell / 50 * 16 + 8) as f64);
            assert!((6.9..=19.1).contains(&far), "{far} px from the cell");
            if now >= self.last_minute {
                return refuse("boss", "去挖大宝箱");
            }
            assert!(!self.pits.contains_key(&cell), "it has dug in cell {cell} before");
            if self.shut.contains(&cell) {
                return refuse("bad_cell", "这里挖不了");
            }
            self.struck = now;
            self.digs += 1;
            let Some(chest) = self.chests.iter().position(|chest| *chest == cell) else {
                let color = self.color(cell);
                self.pits.insert(cell, color);
                if !self.mute {
                    self.news.push((cell, color));
                }
                return json!({"ok": true, "kind": "pit", "color": color, "dig": self.island(now, heard), "now": now});
            };
            self.chests.swap_remove(chest);
            let luck = self.random(10);
            let (size, points) = SIZES[if luck < 6 { 0 } else if luck < 9 { 1 } else { 2 }];
            (self.found, self.score) = (self.found + 1, self.score + points);
            self.pits.insert(cell, "hole");
            self.news.push((cell, "hole"));
            json!({"ok": true, "kind": "chest", "size": size, "gain": points, "dig": self.island(now, heard), "now": now})
        }
    }

    const FAR_WAY: f64 = 0.135; // Seconds that a request needs to the game

    /// Plays a whole contest in no time.
    fn play(host: &mut Host) -> Hunt {
        let from = host.start - 25.0;
        visit(host, from).0
    }

    /// Goes to the island at this time. Tells what came of it, and when the figure left again.
    fn visit(host: &mut Host, from: f64) -> (Hunt, f64) {
        host.seen = None; // It comes ashore
        let mut hunt = Hunt::new(&host.contest, &host.rules, host.seed);
        let mut now = from;
        for _ in 0..3000 {
            let (at, step) = hunt.next(now);
            assert!(at >= now, "{step:?} should have been done {} s ago", now - at);
            now = at;
            if step == Step::Leave {
                return (hunt, now);
            }
            let (route, body) = hunt.request(now, step);
            let reply = host.answer(now + FAR_WAY, route, &body);
            now += 2.0 * FAR_WAY;
            hunt.told(now, step, &reply).unwrap();
        }
        panic!("it never comes back");
    }

    fn square(reach: usize) -> fn(usize, usize) -> bool {
        match reach {
            2 => |most, _| most <= 2,
            3 => |most, _| most <= 3,
            _ => |most, _| most <= 4,
        }
    }

    fn host(chests: usize, near: fn(usize, usize) -> bool, seed: u64) -> Host {
        Host::new(1000.0, [540.0, 60.0], 1.2, chests, near, seed)
    }

    #[test]
    fn goes_home_with_the_first_points() {
        let mut host = host(8, square(3), 7);
        let summary = play(&mut host).summary().unwrap();
        assert_eq!((host.found, host.mine), (1, 0), "chests, and strikes at the big one");
        assert_eq!(summary, format!("挖了 {} 下，得 {} 分", host.digs, host.score));
        // Neither does it dig on when the app starts again during the contest.
        let mut again = Hunt::new(&host.contest, &host.rules, 1);
        let news = host.island(1300.0, &Value::Null);
        again.told(1300.0, Step::Look, &json!({"ok": true, "seq": 5, "wseq": 7, "dig": news})).unwrap();
        assert_eq!((again.next(1300.0).1, again.summary()), (Step::Leave, None));
    }

    #[test]
    fn finds_a_chest_soon_wherever_the_game_hides_them_and_however_far_the_flags_tell() {
        let digs = |chests: usize, near: fn(usize, usize) -> bool| {
            let one = |seed| {
                let mut host = host(chests, near, seed);
                play(&mut host);
                host.digs
            };
            (1..=12).map(one).sum::<usize>() / 12
        };
        let round = |most: usize, least: usize| most * most + least * least <= 9;
        // Without any flags, some 130 digs find one of 8 chests.
        let worlds = [(1, square(2), 65), (3, square(2), 55), (8, square(2), 42), (8, square(3), 36), (15, square(3), 45), (8, square(4), 48), (8, round, 43)];
        let results = worlds.map(|(chests, near, most)| (chests, digs(chests, near), most));
        assert!(results.iter().all(|(_, digs, most)| digs <= most), "chests, digs until the first one, at most: {results:?}");
    }

    #[test]
    fn whoever_finds_no_chest_gets_points_from_the_big_one_of_the_last_minute() {
        let mut host = host(0, square(3), 7);
        let hunt = play(&mut host);
        assert_eq!((host.found, host.mine, host.score), (0, 3, 10));
        assert_eq!(host.hasty, 0, "never faster than the game allows");
        assert!(host.silence < 6.0, "the game hears from the figure at least every few seconds: {}", host.silence);
        assert_eq!(hunt.summary().unwrap(), format!("挖了 {} 下，大宝箱挖了 3 铲，得 10 分", host.digs));
    }

    #[test]
    fn comes_back_for_the_big_chest_of_the_last_minute_and_digs_nowhere_else() {
        let mut host = host(8, square(3), 7);
        host.score = 3; // From the first visit
        let (hunt, left) = visit(&mut host, 1540.0 - AHEAD);
        assert_eq!((host.digs, host.mine, host.score, host.hasty), (0, 3, 13, 0), "digs elsewhere, strikes at the big one, points, too fast");
        assert!((1542.0..1544.0).contains(&left), "it waits beside the place where the chest comes up, and leaves after the last strike: {left}");
        assert!(host.silence < 6.0, "the game hears from the figure at least every few seconds: {}", host.silence);
        assert_eq!(hunt.summary().unwrap(), "大宝箱挖了 3 铲，得 10 分");
        // Nothing is left to do when the app starts again after that.
        let (hunt, left) = visit(&mut host, 1570.0);
        assert!(left < 1571.0 && hunt.summary().is_none(), "{left}");
    }

    #[test]
    fn gets_its_share_of_the_big_chest_even_when_the_others_were_faster() {
        let mut host = host(8, square(3), 7);
        host.burst = 1541.0;
        visit(&mut host, 1565.0); // The app was started late
        assert_eq!((host.digs, host.mine, host.score), (0, 3, 10));
        // Now it is too late for three strikes.
        (host.mine, host.score) = (0, 3);
        let (hunt, left) = visit(&mut host, 1594.5);
        assert!((1..3).contains(&host.mine) && left < 1600.0, "{} strikes until {left}", host.mine);
        assert_eq!(hunt.summary().unwrap(), format!("大宝箱挖了 {} 铲，没挖满 3 铲", host.mine));
    }

    #[test]
    fn several_farms_do_not_dig_in_the_same_places() {
        let host = host(8, square(3), 7);
        // All of them come to the island at the same time, and nothing is known about any place yet.
        let first_cells = |luck: u64| {
            let mut hunt = Hunt::new(&host.contest, &host.rules, luck);
            let (mut now, mut cells) = (990.0, vec![]);
            while cells.len() < 5 {
                let (at, step) = hunt.next(now);
                let (_, body) = hunt.request(at, step);
                now = at + 0.27;
                let phase = if now < 1000.0 { "wait" } else { "play" };
                let news = json!({"seq": 1, "whole": cells.is_empty(), "phase": phase, "pits": []});
                cells.extend(body["cell"].as_u64());
                hunt.told(now, step, &json!({"ok": true, "seq": 1, "wseq": 1, "color": "gray", "dig": news})).unwrap();
            }
            cells
        };
        let farms = [1, 2, 123_456_789].map(first_cells);
        let same = |one: usize, other: usize| farms[one].iter().zip(&farms[other]).filter(|(one, other)| one == other).count();
        assert_eq!([same(0, 1), same(0, 2), same(1, 2)], [0, 0, 0], "{farms:?}");
    }

    #[test]
    fn goes_on_elsewhere_when_others_were_faster() {
        let host = host(8, square(3), 7);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        let (mut now, mut cells) = (1001.0, vec![]);
        while cells.len() < 30 {
            let (at, step) = hunt.next(now);
            let (_, body) = hunt.request(at, step);
            now = at + 0.27;
            let news = json!({"seq": 1, "whole": cells.is_empty(), "phase": "play", "pits": []});
            let refused = json!({"ok": false, "error": "dug", "msg": "这里挖过了"});
            cells.extend(body["cell"].as_u64());
            let reply = if step == Step::Look { json!({"ok": true, "seq": 1, "wseq": 1, "dig": news}) } else { refused };
            hunt.told(now, step, &reply).unwrap();
        }
        let different: std::collections::BTreeSet<&u64> = cells.iter().collect();
        assert_eq!(different.len(), cells.len(), "{cells:?}");
    }

    #[test]
    fn joins_a_contest_that_runs_already() {
        let mut host = host(0, square(3), 3);
        let mut dig = |from: f64, until: f64| {
            host.seen = None; // It comes ashore
            let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
            let (mut now, before) = (from, host.digs);
            while now < until {
                let (at, step) = hunt.next(now);
                let (route, body) = hunt.request(at, step);
                let reply = host.answer(at + FAR_WAY, route, &body);
                now = at + 2.0 * FAR_WAY;
                hunt.told(now, step, &reply).unwrap();
            }
            host.digs - before
        };
        assert!(dig(990.0, 1200.0) > 80);
        // The app was started again. The game still knows all pits.
        assert!(dig(1230.0, 1330.0) > 40);
    }

    #[test]
    fn digs_nowhere_twice_when_only_the_answer_tells_the_color() {
        for seed in 1..=4 {
            let digs = [false, true].map(|mute| {
                let mut host = host(8, square(3), seed);
                host.mute = mute;
                play(&mut host);
                (host.found, host.digs)
            });
            assert_eq!(digs[0], digs[1], "the colors show the way all the same");
        }
    }

    #[test]
    fn leaves_out_what_the_game_refuses_and_gives_up_when_it_refuses_everything() {
        let mut host = host(8, square(3), 5);
        host.shut = (0..2000).filter(|cell| cell % 3 == 0 && !host.chests.contains(cell)).collect();
        play(&mut host);
        assert_eq!(host.found, 1);

        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        let answer = |phase: &str| json!({"ok": true, "at": "dig", "seq": 1, "wseq": 1, "dig": {"game": "g1", "seq": 0, "whole": true, "phase": phase, "pits": [], "boss": null, "me": null, "top": []}});
        let (mut now, mut refused) = (1100.0, 0);
        let error = loop {
            let (at, step) = hunt.next(now);
            now = at + 0.27;
            let reply = if step == Step::Look { answer("play") } else { json!({"ok": false, "error": "sick", "msg": "先去看病"}) };
            refused += usize::from(step != Step::Look);
            match hunt.told(now, step, &reply) {
                Err(error) => break error,
                Ok(()) => assert!(refused < 40, "it goes on and on"),
            }
        };
        assert_eq!(error, "先去看病");
        assert!(refused > 5, "one cell that is refused does not mean much");
    }

    #[test]
    fn slows_down_when_the_game_says_so() {
        let mut host = host(0, square(3), 5);
        host.gap = 1.35; // More than the game told
        play(&mut host);
        assert!((1..12).contains(&host.hasty), "{} times too fast", host.hasty);
        assert!(host.digs > 200, "{}", host.digs);
    }

    #[test]
    fn an_answer_that_got_lost_changes_nothing() {
        for (chests, points) in [(8, 3..11), (0, 10..11)] {
            let mut host = host(chests, square(3), 9);
            let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
            let (mut now, mut asked) = (990.0, 0);
            loop {
                let (at, step) = hunt.next(now);
                if step == Step::Leave {
                    break;
                }
                let (route, body) = hunt.request(at, step);
                let reply = host.answer(at + FAR_WAY, route, &body);
                asked += 1;
                now = at + 2.0 * FAR_WAY;
                if asked % 3 == 0 {
                    now += 3.0;
                    hunt.lost(now);
                } else {
                    hunt.told(now, step, &reply).unwrap();
                }
            }
            assert!(points.contains(&host.score) && host.found <= 1, "{} points, {} chests", host.score, host.found);
        }
    }

    #[test]
    fn leaves_when_the_island_is_closed() {
        let host = host(8, square(3), 5);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        assert_eq!(hunt.next(1700.0), (1700.0, Step::Look));
        hunt.told(1700.3, Step::Look, &json!({"ok": false, "error": "arena_closed", "msg": "岛关门了"})).unwrap();
        assert_eq!(hunt.next(1700.3).1, Step::Leave);
        assert_eq!(hunt.summary(), None);
    }

    #[test]
    fn tells_how_the_contest_goes() {
        let host = host(8, square(3), 5);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        assert_eq!(hunt.standing(990.0), "挖宝大赛马上开始");
        let news = |me: Value| json!({"ok": true, "dig": {"game": "g1", "seq": 0, "whole": true, "phase": "play", "pits": [], "boss": null, "me": me, "top": []}});
        hunt.told(1010.0, Step::Look, &news(json!({"score": 0, "chests": 0, "rank": null}))).unwrap();
        assert_eq!(hunt.standing(1010.0), "挖宝大赛进行中，还剩 9 分 50 秒");
        assert_eq!(hunt.standing(1288.4), "挖宝大赛进行中，还剩 5 分 11 秒");
    }
}

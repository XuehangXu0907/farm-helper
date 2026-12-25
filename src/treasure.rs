//! The treasure contest: where on the island to dig next, and how to get there.
//!
//! Everybody looks for their own chests. A pit shows a red flag when a chest is right beside it, a yellow one when a chest is
//! near, and none otherwise. For each chest that is opened, the game hides another one.

use crate::menu::{grouped, is_true, list, number, text};
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

const COLUMNS: i32 = 50; // Of cells that can be dug, 16 pixels wide
const ROWS: i32 = 40;
const CELLS: usize = (COLUMNS * ROWS) as usize;
const WALK_COLUMNS: i32 = 100; // The figure walks on a grid half as wide
const WALK_ROWS: i32 = 80;
const SPEED: f64 = 72.0; // Pixels a second
const LANDING: (f64, f64) = (400.0, 536.0); // Where everybody comes ashore
const MIDDLE: (f64, f64) = (400.0, 312.0); // The big chest of the last minute
const GAP: f64 = 1.2; // Seconds between two strikes, unless the game says something else
const STRIKES: i64 = 3; // That everybody has to do at the big chest
const SLACK: f64 = 0.03; // The game must never think that two strikes came too fast
const MORE_SLACK: f64 = 0.05; // Added each time that it did
const MOST_SLACK: f64 = 1.5;
const MOMENT: f64 = 0.1; // The clock of the game is only known about as well as this, in seconds
const AGAIN: f64 = 0.4; // Before asking again whether the contest has gone on
const ANSWER: f64 = 0.45; // The game mostly answers within this time
const REPORT: f64 = 1.0; // On a longer way the game hears about every second where the figure is
const SILENCE: f64 = 3.0; // And otherwise after this time
const SIZES: [&str; 3] = ["big", "mid", "small"];
/// One cell can be refused, because the map is not quite right. After this many in a row something else is wrong.
const REFUSALS: usize = 12;

const FAR: usize = 7; // No flag tells about a chest so far away
const GUESS: usize = 2; // How far a yellow flag probably tells, until the chests show it
const ROUNDS: usize = 6; // Then the chances of the cells hardly change any more
const FIRST_CHESTS: f64 = 5.0; // About how many are hidden at a time, until the flags tell more
const NEWS_WORTH: f64 = 0.5; // What it is worth to know more, compared with a chest
const GROUND_WORTH: f64 = 0.08; // And for each cell that no flag has told about yet
const LATE: f64 = 25.0; // In the last seconds there is no time to use what is learned
const TRUST: f64 = 0.85; // How likely old pits also tell about chests that are hidden later, before the game shows it
const WHIM: f64 = 0.02; // How much luck adds to a cell at most. It only decides between cells that are about as good as each other

/// The land of the island, as the page draws it.
struct Island {
    soil: Vec<bool>,
    free: Vec<bool>,
    /// The places to stand for each cell, and for the big chest.
    beside: Vec<Vec<usize>>,
    middle: Vec<usize>,
}

static ISLAND: LazyLock<Island> = LazyLock::new(|| {
    let mut rows = include_str!("island.txt").lines();
    let mut read = |count: i32| rows.by_ref().take(count as usize).flat_map(str::bytes).map(|sign| sign == b'.').collect::<Vec<bool>>();
    let soil = read(ROWS);
    read(1);
    let free = read(WALK_ROWS);
    let places = |fits: &dyn Fn(f64, f64) -> bool| (0..free.len()).filter(|place| free[*place] && fits(spot(*place).0, spot(*place).1)).collect::<Vec<usize>>();
    let beside = (0..CELLS).map(|cell| {
        let (x, y) = center(cell);
        if soil[cell] { places(&|a, b| (7.0..=19.0).contains(&(a - x).hypot(b - y))) } else { vec![] }
    });
    let beside = beside.collect();
    let middle = places(&|x, y| ((x - MIDDLE.0) / 44.0).powi(2) + ((y - MIDDLE.1) / 20.0).powi(2) < 1.0);
    Island { soil, free, beside, middle }
});

/// The middle of a cell, and where the figure stands on a place of the walking grid.
fn center(cell: usize) -> (f64, f64) {
    let (column, row) = (cell as i32 % COLUMNS, cell as i32 / COLUMNS);
    (f64::from(column * 16 + 8), f64::from(row * 16 + 8))
}

fn spot(place: usize) -> (f64, f64) {
    let (column, row) = (place as i32 % WALK_COLUMNS, place as i32 / WALK_COLUMNS);
    (f64::from(column * 8 + 4), f64::from(row * 8 + 5))
}

fn place_at((x, y): (f64, f64)) -> usize {
    ((y / 8.0) as i32 * WALK_COLUMNS + (x / 8.0) as i32) as usize
}

/// How many columns and rows two cells are apart, the larger number first.
fn apart(one: usize, other: usize) -> (usize, usize) {
    let columns = COLUMNS as usize;
    let (x, y) = ((one % columns).abs_diff(other % columns), (one / columns).abs_diff(other / columns));
    (x.max(y), x.min(y))
}

/// The cells around one, up to so many columns and rows away.
fn around(cell: usize, reach: usize) -> impl Iterator<Item = usize> {
    let (column, row, reach) = (cell as i32 % COLUMNS, cell as i32 / COLUMNS, reach as i32);
    let rows = (row - reach).max(0)..=(row + reach).min(ROWS - 1);
    let columns = (column - reach).max(0)..=(column + reach).min(COLUMNS - 1);
    rows.flat_map(move |r| columns.clone().map(move |c| (r * COLUMNS + c) as usize)).filter(move |other| *other != cell)
}

/// The shortest ways from one place to all others.
struct Ways {
    seconds: Vec<f64>,
    before: Vec<usize>,
}

impl Ways {
    fn from(start: usize) -> Self {
        const STRAIGHT: u32 = 111; // Milliseconds for a step of 8 pixels
        const SLANTING: u32 = 157;
        let island = &*ISLAND;
        let mut ways = Self { seconds: vec![f64::MAX; island.free.len()], before: vec![start; island.free.len()] };
        let mut next = BinaryHeap::from([Reverse((0, start))]);
        ways.seconds[start] = 0.0;
        while let Some(Reverse((time, place))) = next.pop() {
            if f64::from(time) / 1000.0 > ways.seconds[place] {
                continue;
            }
            let (column, row) = (place as i32 % WALK_COLUMNS, place as i32 / WALK_COLUMNS);
            let free = |c: i32, r: i32| {
                let inside = (0..WALK_COLUMNS).contains(&c) && (0..WALK_ROWS).contains(&r);
                inside && island.free[(r * WALK_COLUMNS + c) as usize]
            };
            for (x, y) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                // Nobody squeezes through between two corners.
                if !free(column + x, row + y) || !free(column + x, row) || !free(column, row + y) {
                    continue;
                }
                let there = ((row + y) * WALK_COLUMNS + column + x) as usize;
                let time = time + if x != 0 && y != 0 { SLANTING } else { STRAIGHT };
                if f64::from(time) / 1000.0 < ways.seconds[there] {
                    (ways.seconds[there], ways.before[there]) = (f64::from(time) / 1000.0, place);
                    next.push(Reverse((time, there)));
                }
            }
        }
        ways
    }

    /// The nearest of these places.
    fn nearest(&self, places: &[usize]) -> Option<usize> {
        let nearest = places.iter().copied().min_by(|a, b| self.seconds[*a].total_cmp(&self.seconds[*b]));
        nearest.filter(|place| self.seconds[*place] < f64::MAX)
    }

    fn to(&self, place: usize) -> Vec<usize> {
        let mut way = vec![place];
        while self.before[way[way.len() - 1]] != way[way.len() - 1] {
            way.push(self.before[way[way.len() - 1]]);
        }
        way.reverse();
        way
    }
}

/// Where the figure is at some time. It walks straight from one stop to the next.
#[derive(Clone, Copy)]
struct Stop {
    time: f64,
    at: (f64, f64),
}

struct Walk(Vec<Stop>);

impl Walk {
    /// When it arrives, and where.
    fn end(&self) -> Stop {
        self.0[self.0.len() - 1]
    }

    /// Where the figure is, and which way it goes while it walks.
    fn at(&self, now: f64) -> ((f64, f64), Option<(f64, f64)>) {
        let Some(next) = self.0.iter().position(|stop| stop.time > now) else { return (self.end().at, None) };
        let to = self.0[next];
        let Some(from) = next.checked_sub(1).map(|i| self.0[i]) else { return (to.at, None) };
        let part = (now - from.time) / (to.time - from.time);
        let (x, y) = (to.at.0 - from.at.0, to.at.1 - from.at.1);
        ((from.at.0 + x * part, from.at.1 + y * part), Some((x, y)))
    }

    /// Goes on to another place. In the middle of a step the figure ends that first.
    fn turn(&mut self, now: f64, to: impl FnOnce(&Ways) -> Option<usize>) {
        let next = self.0.iter().find(|stop| stop.time > now).copied();
        let mut stops = vec![Stop { time: now, at: self.at(now).0 }];
        stops.extend(next);
        let ways = Ways::from(place_at(stops[stops.len() - 1].at));
        for place in to(&ways).into_iter().flat_map(|place| ways.to(place)) {
            let (last, at) = (stops[stops.len() - 1], spot(place));
            let seconds = (at.0 - last.at.0).hypot(at.1 - last.at.1) / SPEED;
            if seconds > 0.0 {
                stops.push(Stop { time: last.time + seconds, at });
            }
        }
        self.0 = stops;
    }
}

/// The way that somebody faces who looks in this direction.
fn face((x, y): (f64, f64)) -> &'static str {
    match (x.abs() > y.abs(), x > 0.0, y > 0.0) {
        (true, true, _) => "right",
        (true, false, _) => "left",
        (false, _, true) => "down",
        (false, _, false) => "up",
    }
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
    /// Whether a yellow flag surely tells about a chest that is so many columns and rows away, the larger number first. The game
    /// does not say it, but every chest that is opened shows more of it.
    tells: [[bool; FAR]; FAR],
    /// How likely a chest is in a cell that nothing is known about, and in each cell.
    density: f64,
    chance: Vec<f64>,
    /// The chests that were opened so far, and how many it were when each pit was dug.
    opened: usize,
    dug: Vec<usize>,
    /// How likely it is that old pits also tell about chests that were hidden later.
    trust: f64,
    /// The share of the ground where a pit has shown that there is no chest.
    ruled_out: f64,
    /// A flag went out when its chest was opened.
    go_out: bool,
}

impl Clues {
    fn new() -> Self {
        let mut tells = [[false; FAR]; FAR];
        tells[1] = [true; FAR];
        let soil = ISLAND.soil.iter().filter(|soil| **soil).count();
        Self { pits: vec![Pit::Closed; CELLS], tells, density: FIRST_CHESTS / soil as f64, chance: vec![0.0; CELLS], opened: 0, dug: vec![0; CELLS], trust: TRUST, ruled_out: 0.0, go_out: false }
    }

    /// A flag that tells about a chest so far away also tells about all that are nearer.
    fn learn(&mut self, (most, least): (usize, usize)) {
        for x in 1..=most {
            for y in 0..=x.min(least) {
                self.tells[x][y] = true;
            }
        }
    }

    /// Whether a yellow flag probably tells about a chest there.
    fn may_tell(&self, (most, least): (usize, usize)) -> bool {
        self.tells[most][least] || most <= GUESS
    }

    /// Takes in what is new. `chest` is the cell where one was just opened.
    fn told(&mut self, chest: Option<usize>, news: &[(usize, Pit)]) {
        if let Some(chest) = chest {
            let others = news.iter().filter(|(pit, _)| *pit != chest);
            let (mut appeared, mut stayed) = (false, around(chest, 1).any(|pit| self.pits[pit] == Pit::Red));
            for (pit, now) in others {
                let went_out = *now == Pit::Gray && self.pits[*pit] > Pit::Gray;
                if went_out && apart(*pit, chest).0 < FAR {
                    self.learn(apart(*pit, chest));
                }
                self.go_out |= went_out;
                appeared |= self.pits[*pit] >= Pit::Gray && *now > self.pits[*pit];
            }
            stayed &= !self.go_out;
            // The next chest was hidden at once. If old pits tell about it, one of them did so unless it is far from all.
            let silent = self.trust * (1.0 - self.ruled_out);
            self.trust = if appeared { 1.0 } else if stayed { 0.0 } else { silent / (silent + 1.0 - self.trust) };
            if stayed {
                // These flags told about the chest that is gone.
                for pit in around(chest, FAR - 1).filter(|pit| self.may_tell(apart(*pit, chest))).collect::<Vec<_>>() {
                    self.pits[pit] = if self.pits[pit] > Pit::Gray { Pit::Blank } else { self.pits[pit] };
                }
            }
            self.opened += 1;
        }
        for (cell, pit) in news {
            (self.pits[*cell], self.dug[*cell]) = (*pit, self.opened);
        }
    }

    /// Works out how likely a chest is in each cell. Every flag makes the cells more likely that it can mean, again and again
    /// until all flags agree.
    fn weigh(&mut self) {
        // When a pit last showed that there is no chest in a cell.
        let mut empty: Vec<Option<usize>> = vec![None; CELLS];
        for pit in 0..CELLS {
            let reach = if self.pits[pit] == Pit::Gray { FAR - 1 } else { 1 };
            if [Pit::Gray, Pit::Yellow].contains(&self.pits[pit]) {
                let sure = around(pit, reach).filter(|cell| { let (x, y) = apart(pit, *cell); self.tells[x][y] });
                sure.for_each(|cell| empty[cell] = empty[cell].max(Some(self.dug[pit])));
            }
        }
        let closed: Vec<usize> = (0..CELLS).filter(|cell| ISLAND.soil[*cell] && self.pits[*cell] == Pit::Closed).collect();
        let ground = closed.len().max(1) as f64;
        self.ruled_out = closed.iter().filter(|cell| empty[**cell].is_some()).count() as f64 / ground;
        let mut chance = vec![0.0; CELLS];
        for cell in closed {
            // One of the chests that were hidden since then can be there, if the pit does not tell about it.
            let hidden = empty[cell].map(|then| (1.0 - self.trust) * (self.opened - then) as f64 / ground);
            chance[cell] = hidden.map_or(self.density, |chance: f64| chance.min(self.density));
        }
        let open: Vec<bool> = chance.iter().map(|chance| *chance > 0.0).collect();
        // The logarithms of the odds, and what each flag adds to them.
        let mut odds: Vec<f64> = chance.iter().map(|chance| (chance / (1.0 - chance)).ln()).collect();
        let mut flags: Vec<Vec<(usize, f64)>> = Vec::new();
        for pit in 0..CELLS {
            let cells: Vec<(usize, f64)> = match self.pits[pit] {
                Pit::Red => around(pit, 1).filter(|cell| open[*cell]).map(|cell| (cell, 0.0)).collect(),
                Pit::Yellow => around(pit, FAR - 1).filter(|cell| open[*cell] && self.may_tell(apart(pit, *cell))).map(|cell| (cell, 0.0)).collect(),
                _ => continue,
            };
            flags.push(cells);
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
        let reach = FAR as i32 - 1;
        let tells = |x: i32, y: i32| self.may_tell((x.abs().max(y.abs()) as usize, x.abs().min(y.abs()) as usize));
        let ring: Vec<(i32, i32)> = (-reach..=reach).flat_map(|y| (-reach..=reach).map(move |x| (x, y))).filter(|(x, y)| (*x, *y) != (0, 0) && tells(*x, *y)).collect();
        let near = |cell: usize| {
            let (column, row) = (cell as i32 % COLUMNS, cell as i32 / COLUMNS);
            let inside = move |(x, y): &&(i32, i32)| (0..COLUMNS).contains(&(column + x)) && (0..ROWS).contains(&(row + y));
            ring.iter().filter(inside).map(move |(x, y)| ((row + y) * COLUMNS + column + x) as usize)
        };
        let mut seen = vec![false; CELLS];
        for pit in (0..CELLS).filter(|pit| self.pits[*pit] >= Pit::Gray) {
            near(pit).for_each(|cell| seen[cell] = true);
        }
        let surprise = |chance: f64| if chance > 1e-12 { -chance * chance.ln() } else { 0.0 };
        let worth = |cell: usize| {
            let (mut beside, mut far, mut ground) = (1.0, 1.0, 0);
            for other in near(cell) {
                let empty = 1.0 - self.chance[other];
                if apart(cell, other).0 == 1 { beside *= empty } else { far *= empty }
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
    /// There is nothing more to win.
    Leave,
}

/// One contest from landing on the island to leaving it. All times are those of the game.
pub struct Hunt {
    /// Go home with the first points. Everybody who has some gets the prize for taking part.
    pub join: bool,
    luck: u64,
    start: f64,
    last_minute: f64,
    end: f64,
    gap: f64,
    strikes: i64,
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
    /// The strikes at the big chest, and whether it is open.
    boss: (i64, bool),
    digs: usize,
    sizes: [usize; 3],
    score: i64,
    rank: i64,
}

impl Hunt {
    /// `contest` tells when it is, and `rules` how it goes. `luck` is any number, best another one at each farm.
    pub fn new(contest: &Value, rules: &Value, luck: u64) -> Self {
        let time = |name: &str| contest[name].as_f64().unwrap_or(0.0);
        Self {
            join: false,
            luck,
            start: time("start"),
            last_minute: time("end") - rules["final"].as_f64().unwrap_or(60.0),
            end: time("end"),
            gap: rules["gap"].as_f64().unwrap_or(GAP),
            strikes: rules["need"].as_i64().unwrap_or(STRIKES),
            phase: Phase::Wait,
            clues: Clues::new(),
            walk: Walk(vec![Stop { time: 0.0, at: LANDING }]),
            target: None,
            ready: time("start"),
            slack: SLACK,
            looked: 0.0,
            heard: Value::Null,
            people: json!(0),
            world: json!(0),
            refused: 0,
            boss: (0, false),
            digs: 0,
            sizes: [0; 3],
            score: 0,
            rank: 0,
        }
    }

    /// What to do next, and when.
    pub fn next(&mut self, now: f64) -> (f64, Step) {
        // A step that is due when the next part of the contest begins waits for the game to say so.
        let looked = self.looked;
        let ask = |since: f64| (now.max(since + MOMENT).max(looked + AGAIN), Step::Look);
        match self.phase {
            Phase::Done => (now, Step::Leave),
            _ if self.join && self.score > 0 => (now, Step::Leave),
            _ if self.looked == 0.0 => (now, Step::Look),
            Phase::Wait if now >= self.start => ask(self.start),
            Phase::Wait => {
                self.aim(now); // So the first dig needs no walk
                (now.max((self.looked + SILENCE).min(self.start + MOMENT)), Step::Look)
            }
            Phase::Play if now >= self.last_minute => ask(self.last_minute),
            Phase::Play => {
                self.aim(now);
                let at = self.ready.max(self.walk.end().time);
                let late = self.target.is_none() || at > self.last_minute - MOMENT;
                let (at, step) = if late { ask(self.last_minute) } else { (at, Step::Dig(self.target)) };
                self.or_report(now, at, step)
            }
            Phase::Boss => {
                let at = self.ready.max(self.walk.end().time);
                if self.boss.0 >= self.strikes && self.boss.1 || at > self.end - MOMENT {
                    return (now, Step::Leave);
                }
                self.or_report(now, at, Step::Dig(None))
            }
        }
    }

    /// The game hears now and then where the figure is, as long as that does not hold it up.
    fn or_report(&self, now: f64, at: f64, step: Step) -> (f64, Step) {
        let silence = if at - now > REPORT + ANSWER { REPORT } else { SILENCE };
        let report = now.max(self.looked + silence);
        if report + ANSWER < at { (report, Step::Look) } else { (now.max(at), step) }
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
            self.digs += 1;
            self.refused = 0;
            self.hear(now, &reply["dig"]);
            // The news of the island should tell what came to light. If they do not, the answer itself does.
            if let Some(cell) = target.filter(|cell| self.clues.pits[*cell] == Pit::Closed) {
                self.clues.told(None, &[(cell, Pit::read(text(&reply["color"])).max(Pit::Blank))]);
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
        let cell = |value: &Value| value.as_u64().map(|cell| cell as usize).filter(|cell| *cell < CELLS);
        let opened: Vec<usize> = list(&news["opens"]).filter_map(|open| cell(&open["cell"])).collect();
        for size in list(&news["opens"]).filter_map(|open| SIZES.iter().position(|size| open["size"] == *size)) {
            self.sizes[size] += 1;
        }
        let pits: Vec<(usize, Pit)> = list(&news["pits"]).filter_map(|pit| Some((cell(&pit[0])?, Pit::read(text(&pit[1]))))).collect();
        // After a lost answer several chests can be new. Then nobody knows which flag belonged to which.
        let chest = opened.first().copied().filter(|_| opened.len() == 1 && !is_true(&news["whole"]));
        self.clues.told(chest, &pits);
        if self.target.is_some_and(|target| self.clues.pits[target] != Pit::Closed) {
            self.target = None;
        }
        if news["boss"].is_object() {
            self.boss = (number(&news["boss"]["mine"]), is_true(&news["boss"]["open"]));
        }
        if news["me"].is_object() {
            (self.score, self.rank) = (number(&news["me"]["score"]), number(&news["me"]["rank"]));
        }
        if self.phase == Phase::Boss && before != Phase::Boss {
            self.target = None;
            self.walk.turn(now, |ways| ways.nearest(&ISLAND.middle));
        }
    }

    /// How it goes, in a few words.
    pub fn standing(&self, now: f64) -> String {
        if now < self.start {
            return "挖宝大赛马上开始".into();
        }
        let left = (self.end - now).max(0.0) as i64;
        let left = format!("还剩 {} 分 {} 秒", left / 60, left % 60);
        if self.rank > 0 { format!("挖宝 {} 分，第 {} 名，{left}", self.score, self.rank) } else { format!("挖宝大赛进行中，{left}") }
    }

    /// What came of it. Nothing if the figure never dug.
    pub fn summary(&self) -> Option<String> {
        let [big, mid, small] = self.sizes;
        // Whoever goes home early does not know the place yet.
        let rank = if self.rank > 0 && !self.join { format!("，第 {} 名", self.rank) } else { String::new() };
        let opened = big + mid + small;
        let text = format!("挖了 {} 下，开了 {opened} 个宝箱（大 {big} 个，中 {mid} 个，小 {small} 个），得 {} 分{rank}", self.digs, self.score);
        (self.digs > 0).then_some(text)
    }
}

/// What the game gives to somebody in the contest, to go behind the place. Whoever wins no gold gets something for taking part.
pub fn prize(me: &Value, catalog: &Value) -> String {
    let (gold, join) = (number(&me["gold"]), &catalog["dig"]["join"]);
    if gold > 0 {
        return format!("，奖 {} 金币", grouped(gold));
    }
    let item = ["supplies", "items"].iter().flat_map(|kind| list(&catalog[kind])).find(|item| item["id"] == join[0]);
    item.map(|item| format!("，参与奖 {} ×{}", text(&item["name"]), number(&join[1]))).unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const SIZES: [(&str, i64); 3] = [("small", 3), ("mid", 5), ("big", 10)];

    /// What the pretended game does with the flags on older pits.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum Flags {
        /// They always tell the truth.
        Follow,
        /// They go out with the chest that they told about, but do not tell about new ones.
        GoOut,
        /// They stay what they were.
        Stay,
    }

    /// Plays the game's part in a contest, and fails when the visitor does what the page would not do.
    pub(crate) struct Host {
        pub contest: Value,
        pub rules: Value,
        start: f64,
        last_minute: f64,
        end: f64,
        gap: f64,
        near: fn(usize, usize) -> bool,
        flags: Flags,
        seed: u64,
        chests: Vec<usize>,
        pits: BTreeMap<usize, &'static str>,
        /// Everything that changed on the island, in order.
        news: Vec<(usize, &'static str)>,
        opened: Vec<(usize, usize, &'static str)>,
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
    }

    impl Host {
        /// `near` tells for the larger and the smaller distance whether a yellow flag still tells about a chest there.
        pub fn new(start: f64, [play, boss]: [f64; 2], gap: f64, chests: usize, near: fn(usize, usize) -> bool, flags: Flags, seed: u64) -> Self {
            let (last_minute, end) = (start + play, start + play + boss);
            let contest = json!({"open": true, "from": start - 300.0, "start": start, "end": end, "until": end + 60.0});
            let points: serde_json::Map<String, Value> = SIZES.iter().map(|(size, points)| (size.to_string(), json!(points))).collect();
            let rules = json!({"final": boss, "gap": gap, "points": points, "need": 3, "boss": 10});
            let mut host = Self {
                contest, rules, start, last_minute, end, gap, near, flags, seed: seed * 2 + 1, chests: vec![], pits: BTreeMap::new(), news: vec![], opened: vec![],
                struck: 0.0, seen: None, looked: start, hasty: 0, digs: 0, found: 0, score: 0, mine: 0, left: false, shut: vec![], mute: false, silence: 0.0, blur: 8.0,
            };
            (0..chests).for_each(|_| host.hide());
            host
        }

        fn random(&mut self, below: usize) -> usize {
            self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.seed >> 33) as usize) % below
        }

        /// Puts a chest where nobody has dug yet.
        fn hide(&mut self) {
            let soil: Vec<usize> = include_str!("island.txt").lines().take(40).flat_map(|line| line.bytes()).enumerate().filter(|(_, sign)| *sign == b'.').map(|(cell, _)| cell).collect();
            loop {
                let cell = soil[self.random(soil.len())];
                if !self.pits.contains_key(&cell) && !self.chests.contains(&cell) && !self.shut.contains(&cell) {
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
            let opens: Vec<Value> = self.opened.iter().filter(|(seq, ..)| !whole && *seq > since).map(|(_, cell, size)| json!({"cell": cell, "size": size})).collect();
            let boss = if phase == "boss" { json!({"hp": 50 - 10 * self.mine, "max": 50, "open": self.mine > 4, "mine": self.mine}) } else { Value::Null };
            let me = json!({"score": self.score, "chests": self.found, "rank": if self.score > 0 { json!(2) } else { Value::Null }});
            json!({"game": "g1", "seq": self.news.len(), "whole": whole, "phase": phase, "start": self.start, "final": self.last_minute, "end": self.end, "pits": pits, "opens": opens, "boss": boss, "me": me, "top": []})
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
                self.left = true;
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
            if self.pits.contains_key(&cell) {
                return refuse("dug", "挖过了");
            }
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
            let rank = |color: &str| ["gray", "yellow", "red"].iter().position(|c| *c == color);
            let changed = |host: &Self, up: bool| -> Vec<(usize, &'static str)> {
                let old = host.pits.iter().filter(|(_, color)| **color != "hole");
                old.map(|(pit, color)| (*pit, *color, host.color(*pit))).filter(|(_, old, new)| if up { rank(new) > rank(old) } else { rank(new) < rank(old) }).map(|(pit, _, new)| (pit, new)).collect()
            };
            let mut news = if self.flags == Flags::Stay { vec![] } else { changed(self, false) };
            self.hide();
            if self.flags == Flags::Follow {
                news.iter_mut().for_each(|(pit, color)| *color = self.color(*pit));
                news.extend(changed(self, true).into_iter().filter(|(pit, _)| !news.iter().any(|(other, _)| other == pit)).collect::<Vec<_>>());
            }
            for (pit, color) in news {
                self.pits.insert(pit, color);
                self.news.push((pit, color));
            }
            self.opened.push((self.news.len(), cell, size));
            json!({"ok": true, "kind": "chest", "size": size, "gain": points, "dig": self.island(now, heard), "now": now})
        }
    }

    const FAR_WAY: f64 = 0.135; // Seconds that a request needs to the game

    /// Plays a whole contest in no time.
    pub(crate) fn play(host: &mut Host) -> Hunt {
        take_part(host, false)
    }

    fn take_part(host: &mut Host, join: bool) -> Hunt {
        let mut hunt = Hunt::new(&host.contest, &host.rules, host.seed);
        hunt.join = join;
        let mut now = host.start - 25.0;
        for _ in 0..3000 {
            let (at, step) = hunt.next(now);
            assert!(at >= now, "{step:?} should have been done {} s ago", now - at);
            now = at;
            if step == Step::Leave {
                return hunt;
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

    /// The chests that are found on average.
    fn found(chests: usize, near: fn(usize, usize) -> bool, flags: Flags) -> i64 {
        let one = |seed| {
            let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, chests, near, flags, seed);
            play(&mut host);
            host.found
        };
        (1..=4).map(one).sum::<i64>() / 4
    }

    #[test]
    fn finds_chests_wherever_the_game_hides_them_and_however_far_the_flags_tell() {
        let round = |most: usize, least: usize| most * most + least * least <= 9;
        let worlds = [(1, square(2), 75), (3, square(2), 95), (8, square(2), 140), (8, square(3), 145), (15, square(3), 175), (8, square(4), 145), (8, round, 140)];
        let results = worlds.map(|(chests, near, least)| (chests, found(chests, near, Flags::Follow), least));
        assert!(results.iter().all(|(_, found, least)| found >= least), "chests at once, found, at least: {results:?}");
    }

    #[test]
    fn goes_on_when_old_flags_do_not_tell_the_truth() {
        // Without help from old flags, some 9 digs find one of 8 chests, and some 20 digs one of 3.
        let worlds = [(8, Flags::GoOut, 45), (8, Flags::Stay, 25), (3, Flags::GoOut, 20), (3, Flags::Stay, 12)];
        let results = worlds.map(|(chests, flags, least)| (chests, flags, found(chests, square(2), flags), least));
        assert!(results.iter().all(|(_, _, found, least)| found >= least), "chests at once, flags, found, at least: {results:?}");
    }

    #[test]
    fn digs_for_the_big_chest_in_the_last_minute() {
        let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 7);
        let hunt = play(&mut host);
        assert_eq!(host.mine, 5, "until it is open");
        assert_eq!(host.hasty, 0, "never faster than the game allows");
        assert!(host.silence < 6.0, "the game hears from the figure at least every few seconds: {}", host.silence);
        let summary = hunt.summary().unwrap();
        assert!(summary.starts_with(&format!("挖了 {} 下，开了 {} 个宝箱（大 ", host.digs + host.mine as usize, host.found)), "{summary}");
        assert!(summary.ends_with(&format!("得 {} 分，第 2 名", host.score)), "{summary}");
    }

    #[test]
    fn goes_home_with_the_first_points_if_they_are_enough() {
        let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 7);
        let summary = take_part(&mut host, true).summary().unwrap();
        assert_eq!((host.found, host.mine), (1, 0), "chests, and strikes at the big one");
        assert!(summary.ends_with(&format!("，得 {} 分", host.score)), "nobody knows the place before the end: {summary}");

        // If no chest was found, the big one of the last minute gives them.
        let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, 0, square(3), Flags::Follow, 7);
        take_part(&mut host, true);
        assert_eq!((host.found, host.mine, host.score), (0, 3, 10));
    }

    #[test]
    fn several_farms_do_not_dig_in_the_same_places() {
        let host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 7);
        // All of them come to the island at the same time, and nothing is known about any place yet.
        let first_cells = |luck: u64| {
            let mut hunt = Hunt::new(&host.contest, &host.rules, luck);
            let (mut now, mut cells) = (990.0, vec![]);
            while cells.len() < 5 {
                let (at, step) = hunt.next(now);
                let (_, body) = hunt.request(at, step);
                now = at + 0.27;
                let phase = if now < 1000.0 { "wait" } else { "play" };
                let news = json!({"seq": 1, "whole": cells.is_empty(), "phase": phase, "pits": [], "opens": []});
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
        let host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 7);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        let (mut now, mut cells) = (1001.0, vec![]);
        while cells.len() < 30 {
            let (at, step) = hunt.next(now);
            let (_, body) = hunt.request(at, step);
            now = at + 0.27;
            let news = json!({"seq": 1, "whole": cells.is_empty(), "phase": "play", "pits": [], "opens": []});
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
        let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 3);
        play(&mut host);
        // The app was started again. The game still knows all pits.
        let before = host.digs;
        (host.end, host.last_minute, host.seen) = (host.end + 600.0, host.last_minute + 600.0, None);
        host.contest["end"] = json!(host.end);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        let mut now = host.end - 400.0;
        while now < host.end - 300.0 {
            let (at, step) = hunt.next(now);
            let (route, body) = hunt.request(at, step);
            let reply = host.answer(at + FAR_WAY, route, &body);
            assert_ne!(reply["error"], "dug", "it knows what was dug before");
            now = at + 2.0 * FAR_WAY;
            hunt.told(now, step, &reply).unwrap();
        }
        assert!(host.digs > before + 40, "{} more", host.digs - before);
    }

    #[test]
    fn digs_nowhere_twice_when_only_the_answer_tells_the_color() {
        let mut host = Host::new(1000.0, [100.0, 20.0], 1.2, 8, |most, _| most <= 3, Flags::Follow, 6);
        host.mute = true;
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        let (mut now, mut refused) = (995.0, 0);
        loop {
            let (at, step) = hunt.next(now);
            if step == Step::Leave {
                break;
            }
            let (route, body) = hunt.request(at, step);
            let reply = host.answer(at, route, &body);
            refused += (reply["error"] == "dug") as usize;
            now = at + 0.25;
            hunt.told(now, step, &reply).unwrap();
        }
        assert_eq!(refused, 0, "of {} digs", host.digs);
        assert!(host.found > 8, "{} chests: the colors still show the way", host.found);
    }

    #[test]
    fn leaves_out_what_the_game_refuses_and_gives_up_when_it_refuses_everything() {
        let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 5);
        host.shut = (0..2000).filter(|cell| cell % 7 == 0 && !host.chests.contains(cell)).collect();
        play(&mut host);
        assert!(host.found > 90, "{}", host.found);

        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        let answer = |phase: &str| json!({"ok": true, "at": "dig", "seq": 1, "wseq": 1, "dig": {"game": "g1", "seq": 0, "whole": true, "phase": phase, "pits": [], "opens": [], "boss": null, "me": null, "top": []}});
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
        let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 5);
        host.gap = 1.35; // More than the game told
        play(&mut host);
        assert!((1..12).contains(&host.hasty), "{} times too fast", host.hasty);
        assert!(host.found > 110, "{}", host.found);
    }

    #[test]
    fn an_answer_that_got_lost_changes_nothing() {
        let mut host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 9);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        let (mut now, mut asked) = (990.0, 0);
        loop {
            let (at, step) = hunt.next(now);
            if step == Step::Leave {
                break;
            }
            let (route, body) = hunt.request(at, step);
            let reply = host.answer(at + FAR_WAY, route, &body);
            assert_ne!(reply["error"], "dug", "the news tell about it later");
            asked += 1;
            now = at + 2.0 * FAR_WAY;
            if asked % 10 == 0 {
                now += 3.0;
                hunt.lost(now);
            } else {
                hunt.told(now, step, &reply).unwrap();
            }
        }
        assert!(host.found > 90, "{}", host.found);
    }

    #[test]
    fn leaves_when_the_island_is_closed() {
        let host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 5);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        assert_eq!(hunt.next(1700.0), (1700.0, Step::Look));
        hunt.told(1700.3, Step::Look, &json!({"ok": false, "error": "arena_closed", "msg": "岛关门了"})).unwrap();
        assert_eq!(hunt.next(1700.3).1, Step::Leave);
        assert_eq!(hunt.summary(), None);
    }

    #[test]
    fn tells_how_the_contest_goes() {
        let host = Host::new(1000.0, [540.0, 60.0], 1.2, 8, square(3), Flags::Follow, 5);
        let mut hunt = Hunt::new(&host.contest, &host.rules, 1);
        assert_eq!(hunt.standing(990.0), "挖宝大赛马上开始");
        let news = |me: Value| json!({"ok": true, "dig": {"game": "g1", "seq": 0, "whole": true, "phase": "play", "pits": [], "opens": [], "boss": null, "me": me, "top": []}});
        hunt.told(1010.0, Step::Look, &news(json!({"score": 0, "chests": 0, "rank": null}))).unwrap();
        assert_eq!(hunt.standing(1010.0), "挖宝大赛进行中，还剩 9 分 50 秒");
        hunt.told(1288.0, Step::Look, &news(json!({"score": 312, "chests": 70, "rank": 4}))).unwrap();
        assert_eq!(hunt.standing(1288.4), "挖宝 312 分，第 4 名，还剩 5 分 11 秒");
    }
}

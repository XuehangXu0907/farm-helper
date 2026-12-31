//! Walking through places of the game the way its page does: around everything that stands there, and at its speed.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

const SPEED: f64 = 72.0; // Pixels a second
const SIDE: usize = 8; // The figure goes from one place to the next one, which is so many pixels away

/// The places of a map where the figure can stand.
pub struct Ground {
    columns: usize,
    free: Vec<bool>,
}

impl Ground {
    /// Reads a map that has a dot for each free place.
    pub fn read(rows: &[&str]) -> Self {
        Self { columns: rows[0].len(), free: rows.iter().flat_map(|row| row.bytes()).map(|sign| sign == b'.').collect() }
    }

    /// Where the figure stands on a place.
    fn spot(&self, place: usize) -> (f64, f64) {
        ((place % self.columns * SIDE + 4) as f64, (place / self.columns * SIDE + 5) as f64)
    }

    pub fn place_at(&self, (x, y): (f64, f64)) -> usize {
        y as usize / SIDE * self.columns + x as usize / SIDE
    }

    #[cfg(test)]
    pub fn is_free(&self, at: (f64, f64)) -> bool {
        self.free[self.place_at(at)]
    }

    /// All free places that fit.
    pub fn places(&self, fits: impl Fn(f64, f64) -> bool) -> Vec<usize> {
        let fits = |place: &usize| {
            let (x, y) = self.spot(*place);
            self.free[*place] && fits(x, y)
        };
        (0..self.free.len()).filter(fits).collect()
    }

    /// The free places around one, and whether the step there is a slanting one.
    fn around(&self, place: usize) -> impl Iterator<Item = (usize, bool)> + '_ {
        let (columns, rows) = (self.columns as i32, (self.free.len() / self.columns) as i32);
        let (column, row) = (place as i32 % columns, place as i32 / columns);
        let free = move |x: i32, y: i32| {
            let (c, r) = (column + x, row + y);
            (0..columns).contains(&c) && (0..rows).contains(&r) && self.free[(r * columns + c) as usize]
        };
        let steps = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];
        // Nobody squeezes through between two corners.
        let open = steps.into_iter().filter(move |(x, y)| free(*x, *y) && free(*x, 0) && free(0, *y));
        open.map(move |(x, y)| (((row + y) * columns + column + x) as usize, x != 0 && y != 0))
    }
}

/// The shortest ways from one place to all others.
pub struct Ways {
    pub seconds: Vec<f64>,
    before: Vec<usize>,
}

impl Ways {
    fn from(ground: &Ground, start: usize) -> Self {
        const STRAIGHT: u32 = 111; // Milliseconds for a step
        const SLANTING: u32 = 157;
        let mut ways = Self { seconds: vec![f64::MAX; ground.free.len()], before: vec![start; ground.free.len()] };
        let mut next = BinaryHeap::from([Reverse((0, start))]);
        ways.seconds[start] = 0.0;
        while let Some(Reverse((time, place))) = next.pop() {
            if f64::from(time) / 1000.0 > ways.seconds[place] {
                continue;
            }
            for (there, slanting) in ground.around(place) {
                let time = time + if slanting { SLANTING } else { STRAIGHT };
                if f64::from(time) / 1000.0 < ways.seconds[there] {
                    (ways.seconds[there], ways.before[there]) = (f64::from(time) / 1000.0, place);
                    next.push(Reverse((time, there)));
                }
            }
        }
        ways
    }

    /// The nearest of these places.
    pub fn nearest(&self, places: &[usize]) -> Option<usize> {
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
pub struct Stop {
    pub time: f64,
    pub at: (f64, f64),
}

pub struct Walk {
    ground: &'static Ground,
    stops: Vec<Stop>,
}

impl Walk {
    pub fn new(ground: &'static Ground, at: (f64, f64)) -> Self {
        Self { ground, stops: vec![Stop { time: 0.0, at }] }
    }

    /// When it arrives, and where.
    pub fn end(&self) -> Stop {
        self.stops[self.stops.len() - 1]
    }

    /// Where the figure is, and which way it goes while it walks.
    pub fn at(&self, now: f64) -> ((f64, f64), Option<(f64, f64)>) {
        let Some(next) = self.stops.iter().position(|stop| stop.time > now) else { return (self.end().at, None) };
        let to = self.stops[next];
        let Some(from) = next.checked_sub(1).map(|i| self.stops[i]) else { return (to.at, None) };
        let part = (now - from.time) / (to.time - from.time);
        let (x, y) = (to.at.0 - from.at.0, to.at.1 - from.at.1);
        ((from.at.0 + x * part, from.at.1 + y * part), Some((x, y)))
    }

    /// Goes on to another place. In the middle of a step the figure ends that first.
    pub fn turn(&mut self, now: f64, to: impl FnOnce(&Ways) -> Option<usize>) {
        let next = self.stops.iter().find(|stop| stop.time > now).copied();
        let mut stops = vec![Stop { time: now, at: self.at(now).0 }];
        stops.extend(next);
        let ways = Ways::from(self.ground, self.ground.place_at(stops[stops.len() - 1].at));
        for place in to(&ways).into_iter().flat_map(|place| ways.to(place)) {
            let (last, at) = (stops[stops.len() - 1], self.ground.spot(place));
            let seconds = (at.0 - last.at.0).hypot(at.1 - last.at.1) / SPEED;
            if seconds > 0.0 {
                stops.push(Stop { time: last.time + seconds, at });
            }
        }
        self.stops = stops;
    }
}

/// The way that somebody faces who looks in this direction.
pub fn face((x, y): (f64, f64)) -> &'static str {
    match (x.abs() > y.abs(), x > 0.0, y > 0.0) {
        (true, true, _) => "right",
        (true, false, _) => "left",
        (false, _, true) => "down",
        (false, _, false) => "up",
    }
}

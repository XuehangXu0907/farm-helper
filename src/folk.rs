//! The people of the towns: the small errands that they pay for, a word, and a gift.
//!
//! Some of them are in town today. Each one likes a word and a gift a day, which makes friends of them, and friends give
//! supplies and shards of their hero. Some ask for goods, for things that lie about in town, or have a message for somebody.

use crate::bot::Config;
use crate::eta;
use crate::market::is_missing_in_museum;
use crate::menu::{is_true, item_info, list, number, text};
use crate::plan::{hoarded, is_rare, needed, reserved, stock_of, Outlook};
use crate::walk::{face, Ground, Walk};
use crate::worth::Worth;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Gold that a point towards a friendship is worth at least. 35 of them bring supplies and three shards, which is one more
/// level of a hero.
const POINT: f64 = 8.0;
const MARGIN: f64 = 120.0; // An errand has to be done this many seconds before the day ends
const REPORT: f64 = 1.0; // Seconds after which the page tells again where the figure is
const REACH: f64 = 14.0; // The figure picks something up from this many pixels away. The page lets it do so a little sooner

/// The two towns. The game calls the first one just the town.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Town {
    Demacia,
    Zaun,
}

impl Town {
    pub const ALL: [Self; 2] = [Self::Demacia, Self::Zaun];

    /// Who is there, what they ask for, and how well they know the farm.
    pub fn folk(self, game: &Value) -> &Value {
        match self {
            Self::Demacia => &game["me"]["folk"],
            Self::Zaun => &game["zaun"]["folk"],
        }
    }

    pub fn rules(self, catalog: &Value) -> &Value {
        match self {
            Self::Demacia => &catalog["folk"],
            Self::Zaun => &catalog["zaun"]["folk"],
        }
    }

    /// What the game calls it where figures walk.
    pub fn place(self) -> &'static str {
        match self {
            Self::Demacia => "town",
            Self::Zaun => "zaun",
        }
    }

    /// A request about somebody who lives here.
    pub fn act(self, action: &str, who: &str) -> Value {
        let mut body = json!({"action": action, "who": who});
        if self == Self::Zaun {
            body["city"] = json!("zaun");
        }
        body
    }

    pub fn name<'a>(self, catalog: &'a Value, who: &'a str) -> &'a str {
        self.rules(catalog)["list"][who]["name"].as_str().unwrap_or(who)
    }

    /// Everybody who is there today. The host and the dealer of the inn come when it is built.
    fn people<'a>(self, game: &'a Value, catalog: &'a Value) -> Vec<&'a str> {
        let folk = self.folk(game);
        let at_the_inn = [&folk["host"], &folk["dealer"]].into_iter().filter_map(Value::as_str);
        let always = self.rules(catalog)["fixed"].as_object().filter(|_| folk.is_object());
        list(&folk["today"]).map(text).chain(at_the_inn).chain(always.into_iter().flatten().map(|(who, _)| who.as_str())).collect()
    }

    /// Where the figure can walk, as the page draws the town.
    fn ground(self) -> &'static Ground {
        static GROUNDS: LazyLock<[Ground; 2]> =
            LazyLock::new(|| [include_str!("town.txt"), include_str!("zaun.txt")].map(|map| Ground::read(&map.lines().collect::<Vec<_>>())));
        match self {
            Self::Demacia => &GROUNDS[0],
            Self::Zaun => &GROUNDS[1],
        }
    }

    /// Where everybody comes in.
    fn entry(self) -> (f64, f64) {
        match self {
            Self::Demacia => (6.0, 372.0),
            Self::Zaun => (6.0, 446.0),
        }
    }
}

/// Something that somebody pays for.
pub struct Errand<'a> {
    pub town: Town,
    pub who: &'a str,
    pub job: &'a Value,
    /// The gold that it leaves after the goods for it.
    pub gain: f64,
}

impl<'a> Errand<'a> {
    pub fn is_taken(&self) -> bool {
        is_true(&self.job["on"])
    }

    /// The goods that it asks for.
    pub fn goods(&self) -> Option<(&'a str, i64)> {
        (self.job["k"] == "bring").then(|| (text(&self.job["item"]), number(&self.job["n"])))
    }

    /// What still lies about.
    pub fn things(&self) -> Vec<Thing> {
        let found = |thing: &&Value| list(&self.job["got"]).any(|number| *number == thing[0]);
        let spots = list(&self.job["spots"]).filter(|thing| !found(thing));
        spots.map(|thing| (number(&thing[0]), (thing[1].as_f64().unwrap_or(0.0), thing[2].as_f64().unwrap_or(0.0)))).collect()
    }
}

/// What the people of both towns ask for today, with what the farm took or did already.
pub fn jobs(game: &Value) -> impl Iterator<Item = (Town, &str, &Value)> {
    Town::ALL.into_iter().flat_map(|town| town.folk(game)["jobs"].as_object().into_iter().flatten().map(move |(who, job)| (town, who.as_str(), job)))
}

/// How many more errands the game allows today.
pub fn errands_left(game: &Value, catalog: &Value) -> usize {
    let taken = jobs(game).filter(|(_, _, job)| is_true(&job["on"])).count();
    (number(&catalog["folk"]["jobs_day"]) as usize).saturating_sub(taken)
}

/// How many seconds it takes until the goods of an errand are there, and what they are worth together with the plots and
/// machines they take. None if they cannot be had.
pub fn goods(game: &Value, catalog: &Value, config: &Config, job: &Value) -> Option<(f64, f64)> {
    eta::alone(game, catalog, config, text(&job["item"]), number(&job["n"]))
}

/// How much gold an errand leaves, or why the app does not do it.
pub fn judge(game: &Value, catalog: &Value, config: &Config, job: &Value) -> Result<f64, &'static str> {
    let (seconds, cost) = match text(&job["k"]) {
        "bring" => goods(game, catalog, config, job).ok_or("弄不到")?,
        "find" | "word" => (0.0, 0.0),
        _ => return Err("还不会"), // Something new
    };
    let gain = job["gold"].as_f64().unwrap_or(0.0) - cost;
    let time_left = game["day_end"].as_f64().unwrap_or(f64::INFINITY) - game["now"].as_f64().unwrap_or(0.0) - MARGIN;
    match gain > 0.0 {
        false => Err("不划算"),
        true if seconds > time_left => Err("今天来不及"),
        true => Ok(gain),
    }
}

/// Every errand that leaves some gold, the best ones first. What is taken already comes before the others.
pub fn worthwhile<'a>(game: &'a Value, catalog: &Value, config: &Config) -> Vec<Errand<'a>> {
    let judged = |(town, who, job): (Town, &'a str, &'a Value)| judge(game, catalog, config, job).ok().map(|gain| Errand { town, who, job, gain });
    let mut open: Vec<Errand> = jobs(game).filter(|(_, _, job)| !is_true(&job["done"])).filter_map(judged).collect();
    open.sort_by(|a, b| b.is_taken().cmp(&a.is_taken()).then(b.gain.total_cmp(&a.gain)));
    open
}

/// The errands to do today. The game only allows a few of them a day.
pub fn errands<'a>(game: &'a Value, catalog: &Value, config: &Config) -> Vec<Errand<'a>> {
    let mut open = worthwhile(game, catalog, config);
    let taken = open.iter().filter(|errand| errand.is_taken()).count();
    open.truncate(taken + errands_left(game, catalog));
    open
}

/// What to do for somebody who is in town today.
pub struct Visit<'a> {
    pub town: Town,
    pub who: &'a str,
    pub talk: bool,
    pub gift: Option<&'a str>,
}

/// Whom to talk to, and what to give them. Best friends expect nothing more.
pub fn visits<'a>(game: &'a Value, catalog: &'a Value, config: &Config, outlook: &Outlook<'a>) -> Vec<Visit<'a>> {
    let me = &game["me"];
    let mut visits = Vec::new();
    for town in Town::ALL {
        let (folk, best) = (town.folk(game), list(&town.rules(catalog)["hearts"]).last().map_or(0, number));
        for who in town.people(game, catalog).into_iter().filter(|who| number(&folk["p"][who]) < best) {
            visits.push(Visit { town, who, talk: !list(&folk["talk"]).any(|other| other == who), gift: None });
        }
    }
    let (worth, keep) = (Worth::new(me, catalog, config), reserved(me, catalog, outlook));
    let spare = |(item, count): (&&'a str, &i64)| {
        let one = i64::from(is_rare(catalog, item) || is_missing_in_museum(me, item));
        let own_use = needed(me, catalog, config, item, false).max(hoarded(me, catalog, item)).max(outlook.for_ship(item));
        let left = count - stock_of(&keep, item) - own_use.max(one);
        (left > 0 && number(&item_info(catalog, item)["base"]) > 0).then_some((*item, left))
    };
    let mut spare: HashMap<&str, i64> = outlook.stock.iter().filter_map(spare).collect();
    // Every gift that is worth more than the shop would pay for it. The best ones come first.
    let mut gifts: Vec<(f64, usize, &str)> = Vec::new();
    for (i, visit) in visits.iter().enumerate() {
        let (folk, rules) = (visit.town.folk(game), visit.town.rules(catalog));
        if list(&folk["gift"]).any(|other| other == visit.who) {
            continue;
        }
        for item in spare.keys().filter(|item| list(&rules["gifts"]).any(|kind| *kind == item_info(catalog, item)["kind"])) {
            let liked = list(&rules["list"][visit.who]["likes"]).any(|other| other == item);
            let points = rules["add"][if liked { "love" } else { "ok" }].as_f64().unwrap_or(0.0);
            let gain = points * POINT - worth.price(item).max(worth.product(item).0);
            if gain > 0.0 {
                gifts.push((gain, i, item));
            }
        }
    }
    gifts.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(b.2)));
    for (_, i, item) in gifts {
        let left = spare.entry(item).or_default();
        if *left > 0 && visits[i].gift.is_none() {
            *left -= 1;
            visits[i].gift = Some(item);
        }
    }
    visits.retain(|visit| visit.talk || visit.gift.is_some());
    visits
}

/// Whether anybody may still want something from the farm today.
pub fn is_waiting(game: &Value, catalog: &Value) -> bool {
    Town::ALL.into_iter().any(|town| {
        let folk = town.folk(game);
        let met = |who: &str| ["talk", "gift"].iter().all(|list_name| list(&folk[list_name]).any(|other| other == who));
        let open = folk["jobs"].as_object().into_iter().flatten().any(|(_, job)| !is_true(&job["done"]));
        open || town.people(game, catalog).into_iter().any(|who| !met(who))
    })
}

/// What came of several visits.
#[derive(Default)]
pub struct Tale {
    talks: usize,
    points: i64,
    given: Vec<(String, i64)>,
    received: Vec<(String, i64)>,
}

impl Tale {
    /// Notes the answer to a word, or to a gift with this name.
    pub fn add(&mut self, gift: Option<String>, reply: &Value) {
        fn count(goods: &mut Vec<(String, i64)>, name: &str, more: i64) {
            match goods.iter_mut().find(|(known, _)| known == name) {
                Some((_, count)) => *count += more,
                None => goods.push((name.to_owned(), more)),
            }
        }
        match gift {
            Some(item) => count(&mut self.given, &item, 1),
            None => self.talks += 1,
        }
        for event in list(&reply["events"]).filter(|event| event["type"] == "folk") {
            self.points += number(&event["add"]);
            for thing in list(&event["got"]).map(text) {
                let (name, more) = thing.rsplit_once(" ×").and_then(|(name, more)| Some((name, more.parse().ok()?))).unwrap_or((thing, 1));
                count(&mut self.received, name, more);
            }
        }
    }

    pub fn summary(&self) -> Option<String> {
        let goods = |goods: &[(String, i64)]| goods.iter().map(|(name, count)| format!("{name} ×{count}")).collect::<Vec<_>>().join("、");
        let words = [
            (self.talks > 0).then(|| format!("跟 {} 个人说了话", self.talks)),
            (!self.given.is_empty()).then(|| format!("送了 {}", goods(&self.given))),
            (self.points > 0).then(|| format!("好感 +{}", self.points)),
            (!self.received.is_empty()).then(|| format!("得 {}", goods(&self.received))),
        ];
        (self.talks > 0 || !self.given.is_empty()).then(|| words.into_iter().flatten().collect::<Vec<_>>().join("，"))
    }
}

/// Something that lies about: its number, and where.
pub type Thing = (i64, (f64, f64));

/// A walk through a town. The game hears about it the way it does from the page.
pub struct Stroll {
    town: Town,
    walk: Walk,
    facing: &'static str,
    /// The last news from the people there and from the whole world that this farm has heard.
    people: Value,
    world: Value,
}

impl Stroll {
    pub fn new(town: Town) -> Self {
        Self { town, walk: Walk::new(town.ground(), town.entry()), facing: "right", people: json!(0), world: json!(0) }
    }

    /// Goes to the nearest of these things, and tells which one that is.
    pub fn go(&mut self, now: f64, things: &[Thing]) -> Option<Thing> {
        let beside = |(_, (x, y)): &Thing| self.town.ground().places(|a, b| (a - x).hypot(b - y) <= REACH);
        let beside: Vec<Vec<usize>> = things.iter().map(beside).collect();
        let mut nearest = None;
        self.walk.turn(now, |ways| {
            let ways_there = things.iter().zip(&beside).filter_map(|(thing, places)| Some((thing, ways.nearest(places)?)));
            let (thing, place) = ways_there.min_by(|a, b| ways.seconds[a.1].total_cmp(&ways.seconds[b.1]))?;
            nearest = Some(*thing);
            Some(place)
        });
        nearest
    }

    /// When the figure is there.
    pub fn arrives(&self) -> f64 {
        self.walk.end().time
    }

    /// When the game should hear about the figure again.
    pub fn next_report(&self, now: f64) -> f64 {
        self.arrives().min(now + REPORT)
    }

    /// What the game hears about the figure.
    pub fn report(&mut self, now: f64) -> Value {
        let ((x, y), direction) = self.walk.at(now);
        self.facing = direction.map_or(self.facing, face);
        let round = |pixels: f64| (pixels * 10.0).round() / 10.0;
        json!({"at": self.town.place(), "since": self.people, "world": self.world, "x": round(x), "y": round(y),
            "face": self.facing, "moving": self.arrives() > now})
    }

    /// Notes what the game has told, so that it does not tell it again.
    pub fn told(&mut self, reply: &Value) {
        for (known, new) in [(&mut self.people, &reply["seq"]), (&mut self.world, &reply["wseq"])] {
            if new.is_number() {
                *known = new.clone();
            }
        }
    }

    pub fn leave(&self) -> Value {
        json!({"leave": true, "at": self.town.place()})
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::plan::{self, outlook};
    use serde_json::json;

    pub fn catalog() -> Value {
        let person = |name: &str, likes: &[&str]| json!({"name": name, "hero": "x", "likes": likes});
        let add = json!({"talk": 1, "love": 3, "ok": 1, "job": 4});
        let hearts = json!([4, 12, 22, 35, 50]);
        let reward = json!([[["fertilizer", 3]], [["shard", 1]], [["treat", 5], ["gold_bait", 3]], [["shard", 2]], [["figure", 1]]]);
        let gifts = json!(["crop", "product", "goods", "forage"]);
        json!({
            "items": [
                {"id": "wheat", "name": "小麦", "kind": "crop", "base": 1, "today": 1},
                {"id": "pumpkin", "name": "南瓜", "kind": "crop", "base": 5, "today": 5},
                {"id": "egg", "name": "鸡蛋", "kind": "product", "base": 12, "today": 12},
                {"id": "cake", "name": "蛋糕", "kind": "goods", "base": 100, "today": 100},
                {"id": "coal", "name": "煤", "kind": "ore", "base": 1, "today": 1},
            ],
            "supplies": [{"id": "fertilizer", "name": "肥料", "price": 5}, {"id": "treat", "name": "动物零食", "price": 8}, {"id": "gold_bait", "name": "金鱼饵", "price": 5}],
            "crops": [
                {"id": "wheat", "level": 1, "minutes": 10, "yield": 2, "seed": 1},
                {"id": "pumpkin", "level": 1, "minutes": 60, "yield": 4, "seed": 2},
            ],
            "folk": {
                "jobs_day": 3, "hearts": hearts, "reward": reward, "gifts": gifts, "add": add, "host": "xinzhao", "dealer": "sylas",
                "list": {
                    "xinzhao": person("赵信", &["egg"]), "sylas": person("塞拉斯", &["coal", "pearl"]),
                    "lux": person("拉克丝", &["pumpkin"]), "galio": person("加里奥", &["cake"]), "fiora": person("菲奥娜", &["egg"]),
                },
            },
            "zaun": {"folk": {
                "jobs_day": 3, "hearts": hearts, "reward": reward, "gifts": gifts, "add": add, "host": "zac", "dealer": "twitch", "fixed": {"singed": "z_lab"},
                "list": {"zac": person("扎克", &["cake"]), "ekko": person("艾克", &["pumpkin"]), "singed": person("辛吉德", &["coal"])},
            }},
        })
    }

    /// A farm with this in its barn, five hours before the day ends.
    pub fn farm(barn: Value, jobs: Value) -> Value {
        let here = json!({"today": ["lux", "galio"], "host": "xinzhao", "dealer": "sylas", "talk": [], "gift": [], "jobs": jobs, "p": {}});
        json!({"now": 0.0, "day_end": 18_000.0, "gold": 1000,
            "me": {"level": 8, "barn": barn, "plots": [null, null, null, null], "folk": here},
            "zaun": {"folk": {"today": ["ekko"], "host": null, "dealer": null, "talk": [], "gift": [], "jobs": {}, "p": {}}}})
    }

    pub fn job(kind: &str, gold: i64) -> Value {
        json!({"k": kind, "gold": gold, "xp": 1, "on": false, "done": false})
    }

    pub fn bring(item: &str, count: i64, gold: i64) -> Value {
        let mut job = job("bring", gold);
        (job["item"], job["n"]) = (json!(item), json!(count));
        job
    }

    fn chosen(game: &Value) -> Vec<(&str, f64)> {
        errands(game, &catalog(), &Config::default()).iter().map(|errand| (errand.who, errand.gain)).collect()
    }

    #[test]
    fn does_the_errands_that_leave_most_gold() {
        let mut game = farm(json!({"pumpkin": 30}), json!({"galio": bring("pumpkin", 20, 150), "lux": job("find", 95), "xinzhao": job("word", 90)}));
        assert_eq!(chosen(&game), [("lux", 95.0), ("xinzhao", 90.0), ("galio", 50.0)], "the pumpkins would bring 100");
        // Three a day in both towns together.
        game["zaun"]["folk"]["jobs"] = json!({"ekko": job("word", 80)});
        assert_eq!(chosen(&game), [("lux", 95.0), ("xinzhao", 90.0), ("ekko", 80.0)]);
        // What is taken already comes first, and what is done still counts.
        game["me"]["folk"]["jobs"]["galio"]["on"] = json!(true);
        assert_eq!(chosen(&game), [("galio", 50.0), ("lux", 95.0), ("xinzhao", 90.0)]);
        (game["me"]["folk"]["jobs"]["lux"]["on"], game["me"]["folk"]["jobs"]["lux"]["done"]) = (json!(true), json!(true));
        assert_eq!(chosen(&game), [("galio", 50.0), ("xinzhao", 90.0)]);
    }

    #[test]
    fn leaves_errands_that_cost_more_than_they_pay_or_take_too_long() {
        let game = |job: Value, day_end: f64| {
            let mut game = farm(json!({}), json!({"galio": job}));
            game["day_end"] = json!(day_end);
            game
        };
        assert_eq!(chosen(&game(bring("pumpkin", 4, 150), 18_000.0)).len(), 1, "they grow in time");
        assert!(chosen(&game(bring("pumpkin", 4, 150), 1800.0)).is_empty(), "the day is over before they are ripe");
        assert!(chosen(&game(bring("pumpkin", 4, 15), 18_000.0)).is_empty(), "the shop pays 20 for them");
        assert!(chosen(&game(bring("egg", 1, 500), 18_000.0)).is_empty(), "no hen");
        assert!(chosen(&game(job("dance", 500), 18_000.0)).is_empty(), "nobody knows how that goes");
        assert!(chosen(&json!({"now": 0.0, "me": {"level": 1}})).is_empty(), "a farm that knows nobody yet");
        // The page tells why.
        let reason = |job: Value, day_end: f64| judge(&game(job.clone(), day_end), &catalog(), &Config::default(), &job).err();
        assert_eq!(reason(bring("pumpkin", 4, 150), 18_000.0), None);
        assert_eq!(reason(bring("pumpkin", 4, 150), 1800.0), Some("今天来不及"));
        assert_eq!(reason(bring("pumpkin", 4, 15), 1800.0), Some("不划算"), "more time would not help");
        assert_eq!(reason(bring("egg", 1, 500), 18_000.0), Some("弄不到"));
        assert_eq!(reason(job("dance", 500), 18_000.0), Some("还不会"));
    }

    /// Who gets what, and who hears a word.
    fn plan(game: &Value) -> Vec<String> {
        let (catalog, config) = (catalog(), Config { towns: true, ..Default::default() });
        let word = |v: &Visit| format!("{}{}{}", v.who, if v.talk { " talk" } else { "" }, v.gift.map(|item| format!(" {item}")).unwrap_or_default());
        visits(game, &catalog, &config, &outlook(game, &catalog, &config)).iter().map(word).collect()
    }

    #[test]
    fn talks_to_everybody_and_gives_what_they_like_if_it_is_cheap() {
        let game = farm(json!({"wheat": 9, "pumpkin": 1, "egg": 1, "cake": 5, "coal": 9}), json!({}));
        // A cake is too dear for a friendship, coal is no gift, and there is only one pumpkin.
        assert_eq!(plan(&game), ["lux talk pumpkin", "galio talk wheat", "xinzhao talk egg", "sylas talk wheat", "ekko talk wheat", "singed talk wheat"]);
        let empty = farm(json!({}), json!({}));
        assert_eq!(plan(&empty)[..2], ["lux talk", "galio talk"], "words cost nothing");
    }

    #[test]
    fn visits_nobody_twice_a_day_and_no_best_friend() {
        let mut game = farm(json!({"wheat": 9}), json!({}));
        (game["me"]["folk"]["talk"], game["me"]["folk"]["gift"]) = (json!(["lux", "galio"]), json!(["lux", "xinzhao"]));
        game["me"]["folk"]["p"] = json!({"sylas": 50, "xinzhao": 49});
        game["zaun"]["folk"]["talk"] = json!(["ekko", "singed"]);
        assert_eq!(plan(&game), ["galio wheat", "xinzhao talk", "ekko wheat", "singed wheat"]);
        // Without the inn there is no host.
        game["me"]["folk"]["host"] = Value::Null;
        assert_eq!(plan(&game), ["galio wheat", "ekko wheat", "singed wheat"]);
    }

    #[test]
    fn gives_nothing_away_that_the_farm_needs() {
        let mut game = farm(json!({"pumpkin": 6}), json!({}));
        game["me"]["orders"] = json!([{"slot": 0, "ready": true, "value": 40, "gold": 90, "items": {"pumpkin": 5}}]);
        assert_eq!(plan(&game).iter().filter(|visit| visit.ends_with("pumpkin")).count(), 1, "the order takes the others");
        game["me"]["orders"] = json!([]);
        game["me"]["folk"]["jobs"] = json!({"lux": bring("pumpkin", 6, 150)});
        assert!(!plan(&game).iter().any(|visit| visit.ends_with("pumpkin")), "an errand needs all of them");
        game["me"]["folk"]["jobs"] = json!({});
        game["me"]["barn"] = json!({"pumpkin": 1});
        game["me"]["museum"] = json!({"sets": [{"items": [{"item": "pumpkin", "have": false}]}]});
        assert!(!plan(&game).iter().any(|visit| visit.ends_with("pumpkin")), "the museum waits for one");
    }

    #[test]
    fn keeps_and_grows_what_an_errand_needs() {
        let config = |towns: bool| Config { towns, sell_spare: true, plant_for_orders: true, crop: "wheat".into(), ..Default::default() };
        let game = |pumpkins: i64| farm(json!({"pumpkin": pumpkins}), json!({"galio": bring("pumpkin", 20, 150)}));
        let ready = |pumpkins: i64| outlook(&game(pumpkins), &catalog(), &config(true)).errands.len();
        assert_eq!([ready(20), ready(19)], [1, 0]);
        let planted = |towns: bool| plan::planting(&game(12), &catalog(), &config(towns)).unwrap();
        let plant = |plot: Value, crop: &str| json!({"action": "plant", "plot": plot, "crop": crop});
        assert_eq!(planted(true), [plant(json!(0), "pumpkin"), plant(json!(1), "pumpkin"), plant(json!("all"), "wheat")], "four on each plot");
        assert_eq!(planted(false), [plant(json!("all"), "wheat")]);
        let sells = |towns: bool| plan::automatic(&game(20), &catalog(), &config(towns)).iter().any(|request| request.body["action"] == "sell");
        assert_eq!([sells(true), sells(false)], [false, true], "the shop does not get them");
    }

    #[test]
    fn tells_all_visits_in_one_sentence() {
        let reply = |add: i64, got: Value| json!({"ok": true, "events": [{"type": "folk", "add": add, "got": got}]});
        let mut tale = Tale::default();
        assert_eq!(tale.summary(), None);
        (0..3).for_each(|_| tale.add(None, &reply(1, json!([]))));
        assert_eq!(tale.summary().unwrap(), "跟 3 个人说了话，好感 +3");
        for (item, got) in [("小麦", json!(["肥料 ×3"])), ("洋葱", json!([])), ("小麦", json!(["肥料 ×3", "小摆件"]))] {
            tale.add(Some(item.into()), &reply(3, got));
        }
        assert_eq!(tale.summary().unwrap(), "跟 3 个人说了话，送了 小麦 ×2、洋葱 ×1，好感 +12，得 肥料 ×6、小摆件 ×1");
    }

    #[test]
    fn walks_around_everything_that_stands_in_the_towns() {
        // The first ones lay about on the first day.
        let demacia = [(620, 150), (388, 700), (172, 310), (70, 525), (420, 440), (700, 820), (540, 800), (396, 658), (100, 412)];
        let zaun = [(480, 520), (100, 740), (850, 420), (300, 340), (600, 760)];
        for (town, places, entry) in [(Town::Demacia, &demacia[..], (6.0, 372.0)), (Town::Zaun, &zaun[..], (6.0, 446.0))] {
            let mut things: Vec<Thing> = places.iter().enumerate().map(|(i, (x, y))| (i as i64, (f64::from(*x), f64::from(*y)))).collect();
            let mut stroll = Stroll::new(town);
            let (mut now, mut at) = (1000.0, entry);
            while !things.is_empty() {
                let (number, (x, y)) = stroll.go(now, &things).expect("a way there");
                while now < stroll.arrives() {
                    let next = (now + 1.0_f64).min(stroll.arrives());
                    let body = stroll.report(next);
                    assert_eq!((&body["at"], &body["moving"]), (&json!(town.place()), &json!(next < stroll.arrives())));
                    assert!(["up", "down", "left", "right"].contains(&body["face"].as_str().unwrap()));
                    let here = (body["x"].as_f64().unwrap(), body["y"].as_f64().unwrap());
                    let way = (here.0 - at.0).hypot(here.1 - at.1);
                    assert!(way <= 72.0 * (next - now) + 0.2, "{way} px in {} s", next - now);
                    assert!(town.ground().is_free(here), "{here:?} in {town:?}");
                    (now, at) = (next, here);
                }
                assert!((at.0 - x).hypot(at.1 - y) <= 14.2, "it stands beside thing {number}");
                things.retain(|thing| thing.0 != number);
            }
            assert!(now < 1000.0 + 90.0, "{town:?} took {} s", now - 1000.0);
        }
    }

    #[test]
    fn nothing_can_be_reached_behind_the_walls() {
        assert_eq!(Stroll::new(Town::Zaun).go(1000.0, &[(1, (480.0, 100.0))]), None);
    }
}

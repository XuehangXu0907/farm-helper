//! Plays 峡谷狂潮 on the real farm page, a battle of a quarter of an hour against ever more foes.
//!
//! The page counts everything itself and tells the game. The script in wild.js only walks with the mouse and chooses cards with
//! the keys, like a player.

use crate::bot;
use crate::browser::{with_blind_page, Browser};
use crate::menu::{grouped, is_true, list, number, text};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCRIPT: &str = include_str!("wild.js");
/// Akali wins most often: neither foes nor shots reach her in her smoke.
pub const HERO: &str = "akali";
/// The heroes by the names that the page shows. The game tells the app only some of them.
const NAMES: [(&str, &str); 21] = [
    ("garen", "盖伦"), ("darius", "德莱厄斯"), ("yasuo", "亚索"), ("lux", "拉克丝"), ("annie", "安妮"), ("veigar", "维迦"), ("zed", "劫"),
    ("akali", "阿卡丽"), ("katarina", "卡特琳娜"), ("leesin", "李青"), ("amumu", "阿木木"), ("rumble", "兰博"), ("ahri", "阿狸"),
    ("orianna", "奥莉安娜"), ("ziggs", "吉格斯"), ("masteryi", "易"), ("diana", "黛安娜"), ("ekko", "艾克"), ("draven", "德莱文"),
    ("sivir", "希维尔"), ("jinx", "金克丝"),
];
/// Her skills, which can be made stronger for all battles.
pub const SKILLS: [(&str, &str); 4] = [("akali_q", "寒影"), ("akali_w", "霞阵"), ("akali_e", "隼舞"), ("akali_r", "表里杀缭乱")];
const START_LIMIT: Duration = Duration::from_secs(90); // Until the battle has begun
const STUCK_LIMIT: Duration = Duration::from_secs(90); // The clock of the battle stands still while cards are chosen
const END_LIMIT: Duration = Duration::from_secs(60); // To leave a battle and hear what it brought
/// How long before a contest no battle begins any more, because nobody can be at two places. Few take longer than that, and one
/// that does is left in time.
pub const LONGEST: Duration = Duration::from_secs(30 * 60);

const TRIES: u32 = 12; // Battles a day of the hero above
const HERO_TRIES: u32 = 6; // Battles a day of each hero that has not won yet
const LEFT_BEHIND: f64 = 180.0; // The page settles a battle that nobody has reported for 150 seconds

const PLAYER_REST: Duration = Duration::from_secs(10 * 60); // After a battle of the player, who may want to go on
const FAILED_REST: Duration = Duration::from_secs(10 * 60); // After the first failure, and three times as long after each further one

/// How a battle ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ending {
    pub won: bool,
    /// Seconds of the battle.
    pub time: f64,
    pub level: i64,
    /// What lay in its chests besides gold and marks.
    pub loot: Vec<String>,
}

/// The battles of a day so far.
#[derive(Clone, Default)]
pub struct Today {
    /// How many each hero has fought.
    pub tries: HashMap<String, u32>,
}

impl Today {
    fn tries(&self, hero: &str) -> u32 {
        self.tries.get(hero).copied().unwrap_or(0)
    }
}

/// A battle that can begin.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// As the game calls the hero.
    pub hero: String,
    /// Counted from 1.
    pub difficulty: usize,
}

/// The next battle. `None` means that there is nothing more to do today.
/// The first difficulty is enough for the gold and the marks of the day, and for a hero that has not won yet. With `heroes` each of
/// those has its turn before that.
pub fn next_battle(me: &Value, catalog: &Value, today: &Today, heroes: bool) -> Option<Plan> {
    let (wild, rules) = (&me["wild"], &catalog["wild"]);
    let possible = wild.is_object() && list(&rules["diff"]).count() > 0 && number(&me["level"]) >= number(&rules["level"]);
    if !possible || wild["cur"].is_object() {
        return None;
    }
    let easy = |hero: &str| Some(Plan { hero: hero.to_owned(), difficulty: 1 });
    if heroes {
        // After a defeat the others come first.
        let rested = missing(me, catalog).into_iter().filter(|hero| today.tries(hero) < HERO_TRIES).min_by_key(|hero| today.tries(hero));
        if let Some(hero) = rested {
            return easy(hero);
        }
    }
    let paid = number(&wild["gold"]) >= number(&wild["gold_max"]) && number(&wild["mark"]) >= number(&rules["mark_day"]);
    if paid || today.tries(HERO) >= TRIES { None } else { easy(HERO) }
}

/// All heroes that can fight, as the game calls them. Only those whose name is known can be found on the page.
pub fn heroes(catalog: &Value) -> Vec<&str> {
    list(&catalog["wild"]["heroes"]).map(text).filter(|hero| !hero_name(catalog, hero).is_empty()).collect()
}

/// The heroes that have not won a battle yet, at any difficulty.
pub fn missing<'a>(me: &Value, catalog: &'a Value) -> Vec<&'a str> {
    heroes(catalog).into_iter().filter(|hero| number(&me["wild"]["wins"][hero]) == 0).collect()
}

/// How the page calls a hero.
pub fn hero_name<'a>(catalog: &'a Value, hero: &str) -> &'a str {
    let places = [&catalog["champs"], &catalog["folk"]["list"], &catalog["zaun"]["folk"]["list"]];
    let told = || places.map(|heroes| text(&heroes[hero]["name"])).into_iter().find(|name| !name.is_empty()).unwrap_or("");
    NAMES.iter().find(|(id, _)| *id == hero).map_or_else(told, |(_, name)| name)
}

/// The battle that is open in the game, and whether everybody has left it.
pub fn open_battle(me: &Value, now: f64) -> Option<(&Value, bool)> {
    let battle = &me["wild"]["cur"];
    battle.is_object().then(|| (&battle["id"], now > battle["seen"].as_f64().unwrap_or(0.0) + LEFT_BEHIND))
}

/// What came on top of a number that the game counts from 0 again each day.
pub fn added(before: i64, after: i64) -> i64 {
    if after < before { after } else { after - before }
}

/// The name of a difficulty.
pub fn name(catalog: &Value, difficulty: usize) -> &str {
    difficulty.checked_sub(1).map_or("", |at| text(&catalog["wild"]["diff"][at]["name"]))
}

/// What a battle brought, as the end of a sentence. Nothing once the rewards of the day are full.
pub fn gains(before: &Value, after: &Value, loot: &[String]) -> String {
    let more = |part: &str| Some(added(number(&before[part]), number(&after[part]))).filter(|more| *more > 0);
    let gold = more("gold").map(|gold| format!("{} 金币", grouped(gold)));
    let marks = more("mark").map(|marks| format!("{marks} 枚徽记"));
    let all: Vec<String> = gold.into_iter().chain(marks).chain(loot.iter().cloned()).collect();
    if all.is_empty() { String::new() } else { format!("，得 {}", all.join("、")) }
}

/// The battle as the log tells it. `before` and `after` are what the game says about this mode.
pub fn outcome(ending: &Ending, plan: &Plan, catalog: &Value, before: &Value, after: &Value) -> String {
    let time = match (ending.time as i64 / 60, ending.time as i64 % 60) {
        (0, seconds) => format!("{seconds} 秒"),
        (minutes, seconds) => format!("{minutes} 分 {seconds} 秒"),
    };
    let wins = |wild: &Value| number(&wild["wins"][&plan.hero]);
    // The game knows only one battle at a time. It forgets this one if the player begins another on the page.
    let counted = !ending.won || !after["wins"].is_object() || wins(after) > wins(before);
    let won = match gains(before, after, &ending.loot) {
        _ if !counted => "，但游戏没有记上".into(),
        none if none.is_empty() => "，今天的奖励已经领满".into(),
        gains => gains,
    };
    let (hero, level) = (hero_name(catalog, &plan.hero), name(catalog, plan.difficulty));
    let mut told = if ending.won { format!("用{hero}打赢{level}{won}，用时 {time}") } else { format!("用{hero}在{level}坚持了 {time}{won}") };
    if wins(before) == 0 && wins(after) > 0 {
        let all = heroes(catalog);
        let won = all.iter().filter(|hero| number(&after["wins"][hero]) > 0).count();
        told += &format!("，通关的英雄 {won}/{}", all.len());
    }
    let best = number(&after["best"]["score"]);
    if best > number(&before["best"]["score"]) {
        told += &format!("，最高分 {}", grouped(best));
    }
    told
}

/// What is needed for one battle.
#[derive(Clone, Debug)]
pub struct Order {
    pub url: String,
    pub profile: PathBuf,
    /// The names of the hero and the difficulty on the page.
    pub hero: String,
    pub level: String,
}

/// How a battle went or why it could not be fought, which one it was, and what the game said about this mode before it.
pub type Ended = (Result<Ending, String>, Plan, Value);

/// Plays a battle to its end, or until the flag is set.
type Player = dyn Fn(&Order, &AtomicBool) -> Result<Ending, String> + Send + Sync;

/// The battles of one farm, one after the other. Each takes a quarter of an hour, so it has a thread of its own.
pub struct Fighter {
    play: Arc<Player>,
    battle: Option<Battle>,
    /// When the day of the game ends, and what has happened in it so far.
    day: (f64, Today),
    /// None begins before this.
    next: Instant,
    failures: u32,
}

struct Battle {
    plan: Plan,
    /// What the game said about this mode before it began.
    before: Value,
    stop: Arc<AtomicBool>,
    ended: Receiver<Result<Ending, String>>,
}

fn battle(browser: &mut Browser, order: &Order, stop: &AtomicBool) -> Result<Ending, String> {
    let begin = format!("{SCRIPT};farmBattle.begin({}, {})", json!(order.hero), json!(order.level));
    let started = Instant::now();
    let (mut time, mut moved, mut stopped) = (0.0, started, None);
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let seen = browser.evaluate("window.farmBattle?.tell() ?? null")?;
        if seen.is_null() {
            browser.evaluate(&begin)?; // The page is still loading, or has loaded again
        }
        if let Some(error) = seen["error"].as_str() {
            return Err(error.to_owned());
        }
        let now = seen["time"].as_f64().unwrap_or(0.0);
        if seen["step"] == "over" {
            let loot = list(&seen["loot"]).map(|thing| text(thing).to_owned()).collect();
            return Ok(Ending { won: is_true(&seen["won"]), time: now, level: number(&seen["level"]), loot });
        }
        if now > time {
            (time, moved) = (now, Instant::now());
        }
        let patience = if time > 0.0 { STUCK_LIMIT } else { START_LIMIT };
        if moved.elapsed() > patience {
            return Err(if time > 0.0 { "网页停住了" } else { "网页打开太慢" }.into());
        }
        if stopped.is_none() && (stop.load(SeqCst) || started.elapsed() > LONGEST) {
            browser.evaluate("farmBattle.stop()")?;
            stopped = Some(Instant::now());
        }
        if stopped.is_some_and(|since| since.elapsed() > END_LIMIT) {
            return Err("这一局没能结束".into());
        }
    }
}

impl Drop for Fighter {
    fn drop(&mut self) {
        self.stop(); // The farm was removed
    }
}

fn play(order: &Order, stop: &AtomicBool) -> Result<Ending, String> {
    with_blind_page(&order.url, &order.profile, |browser| battle(browser, order, stop))
}

impl Default for Fighter {
    fn default() -> Self {
        Self::with(Arc::new(play))
    }
}

impl Fighter {
    pub fn with(play: Arc<Player>) -> Self {
        Self { play, battle: None, day: (0.0, Today::default()), next: Instant::now(), failures: 0 }
    }

    /// A battle that can begin now.
    pub fn next(&mut self, me: &Value, catalog: &Value, day_end: &Value, heroes: bool) -> Option<Plan> {
        let end = day_end.as_f64().unwrap_or(0.0);
        if end != self.day.0 {
            self.day = (end, Today::default());
        }
        if self.battle.is_none() && me["wild"]["cur"].is_object() {
            self.next = self.next.max(Instant::now() + PLAYER_REST);
        }
        let free = self.battle.is_none() && Instant::now() >= self.next;
        next_battle(me, catalog, &self.day.1, heroes).filter(|_| free)
    }

    /// Returns whether it began.
    pub fn begin(&mut self, order: Order, plan: Plan, before: Value) -> bool {
        if self.battle.is_some() {
            return false;
        }
        *self.day.1.tries.entry(plan.hero.clone()).or_default() += 1;
        let (tell, ended) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.battle = Some(Battle { plan, before, stop: stop.clone(), ended });
        let play = self.play.clone();
        std::thread::spawn(move || {
            let _ = tell.send(play(&order, &stop));
        });
        true
    }

    pub fn is_fighting(&self) -> bool {
        self.battle.is_some()
    }

    /// Leaves the battle early. The page still tells the game what was reached.
    pub fn stop(&self) {
        if let Some(battle) = &self.battle {
            battle.stop.store(true, SeqCst);
        }
    }

    /// The battle that is over. `None` while it goes on. With `wait` this returns only once it is over.
    pub fn ended(&mut self, wait: bool) -> Option<Ended> {
        let battle = self.battle.as_ref()?;
        let ending = if wait { battle.ended.recv().map_err(|_| TryRecvError::Disconnected) } else { battle.ended.try_recv() };
        let ending = match ending {
            Ok(ending) => ending,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("程序出错了".into()),
        };
        self.failures = if ending.is_ok() { 0 } else { self.failures + 1 };
        // Something that changed on the page does not repair itself so soon.
        self.next = Instant::now() + match self.failures {
            0 => Duration::from_secs(bot::between(2.0 * 60.0, 5.0 * 60.0) as u64),
            many => FAILED_REST * 3_u32.pow(many.min(4) - 1),
        };
        let Battle { plan, before, .. } = self.battle.take()?;
        Some((ending, plan, before))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Sender;
    use std::sync::Mutex;

    fn catalog() -> Value {
        let names = ["青铜", "白银", "黄金", "钻石", "王者"].map(|name| json!({"name": name}));
        json!({"wild": {"level": 5, "mark_day": 30, "diff": names, "heroes": ["garen", "akali", "jinx"]}})
    }

    /// The battle that Akali fights.
    fn akali() -> Option<Plan> {
        Some(Plan { hero: HERO.into(), difficulty: 1 })
    }

    /// A farm that has won this difficulty and got so much gold and so many marks today.
    fn farm(won: usize, gold: i64, marks: i64) -> Value {
        json!({"level": 19, "wild": {"cur": null, "diff": won, "gold": gold, "gold_max": 1435, "mark": marks}})
    }

    #[test]
    fn stops_when_the_day_brings_nothing_more() {
        let next = |won: usize, gold: i64, marks: i64, tries: u32| {
            let today = Today { tries: [(HERO.to_owned(), tries)].into() };
            next_battle(&farm(won, gold, marks), &catalog(), &today, false)
        };
        assert_eq!(next(0, 0, 0, 0), akali());
        assert_eq!(next(4, 1434, 30, 3), akali(), "the easiest one is enough for the rewards");
        assert_eq!(next(4, 1435, 29, 3), akali());
        assert_eq!(next(4, 1435, 30, 3), None);
        assert_eq!(next(0, 200, 4, TRIES), None, "something is wrong with the rewards");
    }

    #[test]
    fn lets_every_hero_win_once() {
        let next = |won: &[&str], tries: &[(&str, u32)], gold: i64| {
            let mut me = farm(4, gold, 30);
            me["wild"]["wins"] = won.iter().map(|hero| (hero.to_string(), json!(2))).collect::<serde_json::Map<_, _>>().into();
            let today = Today { tries: tries.iter().map(|(hero, many)| (hero.to_string(), *many)).collect() };
            next_battle(&me, &catalog(), &today, true)
        };
        let bronze = |hero: &str| Some(Plan { hero: hero.to_owned(), difficulty: 1 });
        assert_eq!(next(&[], &[], 0), bronze("garen"));
        assert_eq!(next(&["garen"], &[], 0), bronze(HERO));
        assert_eq!(next(&["garen", HERO], &[], 1435), bronze("jinx"), "even when the day pays nothing more");
        // After a defeat the others come first.
        assert_eq!(next(&[], &[("garen", 1)], 0), bronze(HERO));
        assert_eq!(next(&[HERO], &[("garen", 1), ("jinx", 1)], 0), bronze("garen"));
        assert_eq!(next(&[HERO], &[("garen", 2), ("jinx", 1)], 0), bronze("jinx"));
        assert_eq!(next(&["garen", HERO, "jinx"], &[], 0), akali(), "then the best one goes on");
        assert_eq!(next(&["garen", HERO, "jinx"], &[], 1435), None);
        assert_eq!(next(&["garen", HERO], &[("jinx", HERO_TRIES)], 0), akali(), "enough for a day");
    }

    #[test]
    fn leaves_out_a_hero_whose_name_it_does_not_know() {
        let mut catalog = catalog();
        catalog["wild"]["heroes"] = json!(["garen", "somebody", "teemo"]);
        catalog["champs"] = json!({"teemo": {"name": "提莫"}});
        let me = farm(0, 0, 0);
        assert_eq!(missing(&me, &catalog), ["garen", "teemo"], "the page only shows names");
        assert_eq!(["garen", "teemo", "masteryi"].map(|hero| hero_name(&catalog, hero)), ["盖伦", "提莫", "易"]);
    }

    #[test]
    fn plays_only_where_the_mode_exists() {
        let mut young = farm(0, 0, 0);
        young["level"] = json!(4);
        assert_eq!(next_battle(&young, &catalog(), &Today::default(), true), None);
        assert_eq!(next_battle(&json!({"level": 19}), &catalog(), &Today::default(), true), None);
        assert_eq!(next_battle(&farm(0, 0, 0), &json!({}), &Today::default(), true), None);
    }

    #[test]
    fn leaves_a_battle_alone_that_somebody_plays() {
        let mut me = farm(2, 0, 0);
        assert!(open_battle(&me, 5000.0).is_none());
        me["wild"]["cur"] = json!({"id": "w7", "seen": 5000.0});
        assert_eq!(next_battle(&me, &catalog(), &Today::default(), true), None);
        assert_eq!(open_battle(&me, 5100.0), Some((&json!("w7"), false)));
        assert_eq!(open_battle(&me, 5181.0), Some((&json!("w7"), true)), "nobody has reported it for three minutes");
    }

    #[test]
    fn tells_how_a_battle_went() {
        let told = |ending: Ending, before: &Value, after: &Value| outcome(&ending, &akali().unwrap(), &catalog(), &before["wild"], &after["wild"]);
        let won = Ending { won: true, time: 921.4, level: 50, ..Default::default() };
        assert_eq!(told(won.clone(), &farm(0, 100, 4), &farm(1, 1420, 19)), "用阿卡丽打赢青铜，得 1,320 金币、15 枚徽记，用时 15 分 21 秒");
        assert_eq!(told(won.clone(), &farm(1, 1435, 0), &farm(1, 1435, 22)), "用阿卡丽打赢青铜，得 22 枚徽记，用时 15 分 21 秒");
        assert_eq!(told(won.clone(), &farm(1, 1435, 30), &farm(1, 1435, 30)), "用阿卡丽打赢青铜，今天的奖励已经领满，用时 15 分 21 秒");
        let lucky = Ending { loot: ["肥料 ×5", "阿卡丽碎片 ×2"].map(str::to_owned).into(), ..won };
        assert_eq!(told(lucky.clone(), &farm(1, 100, 4), &farm(1, 900, 14)), "用阿卡丽打赢青铜，得 800 金币、10 枚徽记、肥料 ×5、阿卡丽碎片 ×2，用时 15 分 21 秒");
        assert_eq!(told(lucky, &farm(1, 1435, 30), &farm(1, 1435, 30)), "用阿卡丽打赢青铜，得 肥料 ×5、阿卡丽碎片 ×2，用时 15 分 21 秒");
        let lost = Ending { won: false, time: 59.8, level: 6, ..Default::default() };
        assert_eq!(told(lost.clone(), &farm(1, 0, 0), &farm(1, 35, 0)), "用阿卡丽在青铜坚持了 59 秒，得 35 金币");
        // A new day began meanwhile, so the game counts from 0 again.
        assert_eq!(told(lost, &farm(1, 900, 20), &farm(1, 35, 2)), "用阿卡丽在青铜坚持了 59 秒，得 35 金币、2 枚徽记");
    }

    #[test]
    fn tells_how_many_heroes_have_won() {
        let with = |wins: Value| {
            let mut farm = farm(5, 1435, 30);
            farm["wild"]["wins"] = wins;
            farm
        };
        let won = Ending { won: true, time: 915.0, ..Default::default() };
        let plan = Plan { hero: "garen".into(), difficulty: 1 };
        let told = |ending: &Ending, before: Value, after: Value| outcome(ending, &plan, &catalog(), &with(before)["wild"], &with(after)["wild"]);
        let first = told(&won, json!({"akali": 6}), json!({"akali": 6, "garen": 1}));
        assert_eq!(first, "用盖伦打赢青铜，今天的奖励已经领满，用时 15 分 15 秒，通关的英雄 2/3");
        assert_eq!(told(&won, json!({"garen": 1}), json!({"garen": 2})), "用盖伦打赢青铜，今天的奖励已经领满，用时 15 分 15 秒");
        // The player began a battle on the page meanwhile. The game knows only one at a time.
        assert_eq!(told(&won, json!({"akali": 6}), json!({"akali": 6})), "用盖伦打赢青铜，但游戏没有记上，用时 15 分 15 秒");
        let lost = Ending { won: false, time: 300.0, ..Default::default() };
        assert_eq!(told(&lost, json!({}), json!({})), "用盖伦在青铜坚持了 5 分 0 秒，今天的奖励已经领满");
    }

    #[test]
    fn tells_the_points_of_a_new_best_battle() {
        let best = |score: i64| {
            let mut farm = farm(5, 1435, 30);
            farm["wild"]["best"] = json!({"score": score, "diff": 1});
            farm
        };
        let won = Ending { won: true, time: 1081.0, ..Default::default() };
        let told = |before: &Value, after: &Value| outcome(&won, &akali().unwrap(), &catalog(), &before["wild"], &after["wild"]);
        assert_eq!(told(&best(7_973), &best(8_204)), "用阿卡丽打赢青铜，今天的奖励已经领满，用时 18 分 1 秒，最高分 8,204");
        assert_eq!(told(&farm(5, 1435, 30), &best(8_204)), "用阿卡丽打赢青铜，今天的奖励已经领满，用时 18 分 1 秒，最高分 8,204");
        assert_eq!(told(&best(8_204), &best(8_204)), "用阿卡丽打赢青铜，今天的奖励已经领满，用时 18 分 1 秒");
    }

    /// A fighter whose battles end as they are told to, and what is needed to tell them.
    fn fighter() -> (Fighter, Sender<Result<Ending, String>>) {
        let (tell, told) = channel();
        let told = Mutex::new(told);
        let play = move |_: &Order, stop: &AtomicBool| loop {
            match told.lock().unwrap().recv_timeout(Duration::from_millis(5)) {
                Ok(ending) => return ending,
                Err(_) if stop.load(SeqCst) => return Ok(Ending::default()),
                Err(_) => {}
            }
        };
        (Fighter::with(Arc::new(play)), tell)
    }

    fn order() -> Order {
        Order { url: String::new(), profile: PathBuf::new(), hero: "阿卡丽".into(), level: "青铜".into() }
    }

    #[test]
    fn every_farm_fights_one_battle_at_a_time() {
        let (mut first, tell) = fighter();
        let (mut second, _tell) = fighter();
        let (me, day) = (farm(0, 0, 0), json!(9e9));
        let plan = akali().unwrap();
        assert!(first.begin(order(), plan.clone(), me["wild"].clone()) && first.is_fighting());
        assert_eq!(first.next(&me, &catalog(), &day, false), None);
        assert!(!first.begin(order(), plan.clone(), me["wild"].clone()));
        assert_eq!(second.next(&me, &catalog(), &day, false), akali(), "the other farm does not have to wait");
        assert!(second.begin(order(), plan.clone(), me["wild"].clone()) && second.is_fighting());
        assert!(first.ended(false).is_none());
        let won = Ending { won: true, time: 900.0, ..Default::default() };
        tell.send(Ok(won.clone())).unwrap();
        assert_eq!(first.ended(true), Some((Ok(won), plan, me["wild"].clone())));
        assert!(!first.is_fighting() && second.is_fighting());
    }

    #[test]
    fn leaves_the_player_time_for_another_battle() {
        let (mut fighter, _tell) = fighter();
        let (mut me, day) = (farm(0, 0, 0), json!(9e9));
        me["wild"]["cur"] = json!({"id": "w7", "seen": 5000.0});
        assert_eq!(fighter.next(&me, &catalog(), &day, false), None);
        me["wild"]["cur"] = Value::Null;
        assert_eq!(fighter.next(&me, &catalog(), &day, false), None, "whoever plays on the page may want to go on");
        assert_eq!(fighter.next.duration_since(Instant::now()).as_secs() / 60, 9);
        fighter.next = Instant::now();
        assert_eq!(fighter.next(&me, &catalog(), &day, false), akali());
    }

    #[test]
    fn rests_between_battles_and_longer_after_every_failure() {
        let (mut fighter, tell) = fighter();
        let (me, day) = (farm(0, 0, 0), json!(9e9));
        let mut rest_after = |ending: Result<Ending, String>| {
            fighter.next = Instant::now();
            assert_eq!(fighter.next(&me, &catalog(), &day, false), akali());
            assert!(fighter.begin(order(), akali().unwrap(), Value::Null));
            tell.send(ending).unwrap();
            assert!(fighter.ended(true).is_some());
            assert_eq!(fighter.next(&me, &catalog(), &day, false), None);
            fighter.next.duration_since(Instant::now()).as_secs() / 60
        };
        assert!((1..5).contains(&rest_after(Ok(Ending::default()))));
        assert_eq!([(); 4].map(|()| rest_after(Err("没找到".into()))), [9, 29, 89, 269]);
        assert!((1..5).contains(&rest_after(Ok(Ending::default()))), "it works again");
        assert_eq!(rest_after(Err("没找到".into())), 9);
    }

    #[test]
    fn counts_the_battles_of_each_day() {
        let (mut fighter, _tell) = fighter();
        let me = farm(0, 0, 0);
        for _ in 0..TRIES {
            fighter.next = Instant::now();
            assert_eq!(fighter.next(&me, &catalog(), &json!(1000.0), false), akali());
            assert!(fighter.begin(order(), akali().unwrap(), Value::Null));
            fighter.stop();
            assert_eq!(fighter.ended(true).unwrap().0, Ok(Ending::default()));
        }
        fighter.next = Instant::now();
        assert_eq!(fighter.next(&me, &catalog(), &json!(1000.0), false), None);
        assert_eq!(fighter.next(&me, &catalog(), &json!(87400.0), false), akali(), "a new day");
    }

    /// What the script decides in a few invented moments. It runs in an empty page, without the part that needs the farm page.
    const MOMENTS: &str = r"
        const hero = { r: 7, hp: 150, max: 150, haste: 0, guard: 0, inv: 0, hurtT: 0, block: 0, sh: 0, shT: 0 };
        const speed = 78, reach = 35;
        const moment = more => ({
            P: { x: 0, y: 0, ...hero }, hero: { id: 'akali', spd: speed }, st: { spd: 1, armor: 0, pick: 1 }, freeze: 0,
            foes: [], bad: [], haz: [], zones: [], drops: [], wards: [], gems: [], skills: [], gear: [], hits: {}, rolls: 2, bans: 0, ...more,
        });
        // Twenty decisions a second. `each` looks at every one of them.
        const go = (w, seconds, each) => {
            for (let way = [0, 0], i = 0; i < seconds * 20; i += 1) {
                way = script.walk(w, way);
                w.P.x += way[0] * speed / 20;
                w.P.y += way[1] * speed / 20;
                each(i / 20, i);
            }
        };
        const away = (w, thing) => Math.hypot(thing.x - w.P.x, thing.y - w.P.y);
        const follow = (w, foe) => {
            const far = away(w, foe) || 1;
            foe.x += (w.P.x - foe.x) / far * foe.spd / 20;
            foe.y += (w.P.y - foe.y) / far * foe.spd / 20;
        };
        const outside = (w, blow) => Math.hypot(blow.x - w.P.x, (blow.y - w.P.y) * 1.15) - blow.r - hero.r * 0.4;

        let number = 7919;
        const chance = () => (number = (number * 1103515245 + 12345) % 2147483648) / 2147483648;
        const gems = Array.from({ length: 80 }, () => {
            const angle = chance() * 2 * Math.PI, far = 36 + 170 * Math.sqrt(chance());
            return { x: far * Math.cos(angle), y: far * Math.sin(angle), n: 1 };
        });
        const field = moment({ gems });
        go(field, 20, () => gems.forEach(gem => { if (away(field, gem) < reach) gem.got = true; }));

        const foe = { x: 60, y: 10, r: 8, dmg: 20, spd: 60, stun: 0 }, hunted = moment({ foes: [foe] });
        let nearest = 1e9;
        go(hunted, 8, () => {
            follow(hunted, foe);
            nearest = Math.min(nearest, away(hunted, foe) - foe.r - hero.r);
        });

        const pool = { x: 0, y: 0, r: 28, dmg: 30, t: 0, delay: 1, dur: 3 }, warned = moment({ haz: [pool] });
        let burned = false;
        go(warned, 4, time => {
            pool.t = time;
            burned ||= time > pool.delay && time < pool.delay + pool.dur && away(warned, pool) < pool.r;
        });

        // A blow on the ground, and things to collect behind it. She may cross the place, but not a moment too soon.
        const blow = { x: 20, y: 0, r: 44, dmg: 50, t: 0, delay: 0.8, dur: 0 };
        const bait = Array.from({ length: 12 }, (_, i) => ({ x: 130, y: 6 * i - 33, n: 4 })), lured = moment({ haz: [blow], gems: bait });
        let spare = 0;
        go(lured, 4, (_, step) => {
            blow.t = (step + 1) / 20;
            if (step === 15) [spare, lured.haz] = [outside(lured, blow), []];
            bait.forEach(gem => { if (away(lured, gem) < reach) gem.got = true; });
        });

        // A blow comes down on the smoke that hides her, with foes all around it. The touch of a foe would protect her for a
        // moment, but nobody may rely on being hit in time.
        const strike = { x: 0, y: 0, r: 44, dmg: 60, t: 0, delay: 0.8, dur: 0 }, smoke = { k: 'smoke', x: 0, y: 0, r: 55, t: 0, delay: 0, dur: 6 };
        const pack = [0, 1, 2, 3].map(i => ({ x: 75 * Math.cos(i * Math.PI / 2 + 0.2), y: 75 * Math.sin(i * Math.PI / 2 + 0.2), r: 9, dmg: 20, spd: 60, stun: 0 }));
        const lurking = moment({ haz: [strike], zones: [smoke], foes: pack });
        lurking.P.hurtT = 0.5;
        go(lurking, 0.8, (_, step) => {
            strike.t = smoke.t = (step + 1) / 20;
            lurking.P.hurtT -= 1 / 20;
            pack.forEach(foe => follow(lurking, foe));
        });

        // The awakened requiem gathers all the experience by itself. So gems are no reason to leave the smoke, but healing is.
        const strays = (gems, drops) => {
            const cover = { k: 'smoke', x: 0, y: 0, r: 60, t: 0, delay: 0, dur: 9 }, skills = [{ id: 'karthus_r', lv: 5, evo: true }];
            const sated = moment({ zones: [cover], skills, gems, drops });
            sated.P.hp = 60;
            let steps = 0;
            go(sated, 5, (_, step) => {
                cover.t = (step + 1) / 20;
                if (away(sated, cover) > cover.r) steps += 1;
            });
            return steps;
        };
        const riches = Array.from({ length: 40 }, (_, i) => ({ x: 100 + 5 * (i % 8), y: 12 * (i % 5) - 24, n: 4 }));

        // A boss that stands far away, and gems on the other side that never end.
        const lord = { x: 420, y: 0, r: 26, dmg: 30, spd: 0, stun: 0, boss: true }, calm = moment({ foes: [lord] });
        go(calm, 10, () => { calm.gems = [0, 1, 2].map(i => ({ x: calm.P.x - 60, y: calm.P.y + 20 * i - 20, n: 1 })); });

        // The end of a battle. The page puts something empty where a picture will be.
        const end = window.document.createElement('div');
        const line = (count, name, picture) => `<li>${picture}<b>+${count}</b><span>${name}</span></li>`;
        end.innerHTML = `<ul class=wd-got>${line(199, '金币', '<span></span>')}${line(30, '峡谷徽记', '<img>')}${line(3, '阿卡丽碎片', '<span></span>')}</ul>`;

        const card = (k, id, lv = 1) => ({ k, id, lv });
        const strong = moment({ skills: [{ id: 'akali_w', lv: 5 }, { id: 'akali_q', lv: 2 }] });
        const weak = [card('gear', 'edge'), card('gear', 'collector'), card('gear', 'rfc')];
        return {
            collected: gems.filter(gem => gem.got).length,
            nearest,
            burned,
            strays: [strays(riches, []), strays([], [{ k: 'honey', x: 130, y: 0 }]) > 0],
            spare,
            crossed: bait.filter(gem => gem.got).length,
            left: outside(lurking, strike),
            boss: away(calm, lord) - lord.r - hero.r,
            spoils: script.spoils(end),
            smoke: script.choose(moment(), [card('gear', 'boots'), card('skill', 'akali_q'), card('skill', 'akali_w'), card('skill', 'akali_e')]),
            partner: script.choose(strong, [card('gear', 'boots'), card('gear', 'heart'), card('gear', 'mejai')]),
            others: script.choose(moment({ skills: strong.skills }), [card('gear', 'nobody_knows'), card('gear', 'nothing_new')]),
            safe: script.choose(moment(), [card('gear', 'collector'), card('gear', 'mejai'), card('gear', 'cap'), card('gear', 'hurricane')]),
            guest: script.choose(moment(), [card('gear', 'glass'), card('skill', 'yasuo_w'), card('skill', 'masteryi_e')]),
            weak: [[1, 1], [0, 1], [0, 0]].map(([rolls, bans]) => script.choose(moment({ rolls, bans }), weak)),
            good: script.choose(moment({ bans: 1 }), [card('gear', 'collector'), card('gear', 'angel')]),
            gifts: script.choose(moment({ rolls: 0, bans: 1 }), [card('purse'), card('honey')]),
            rune: script.chooseRune(['book', 'conq', 'grasp']),
        };
    ";

    #[test]
    fn walks_and_chooses_like_somebody_who_wants_to_win() {
        let profile = std::env::temp_dir().join("farm-helper-test-moments");
        let run = format!("((document, script) => {{ {MOMENTS} }})(undefined, (document => {SCRIPT})())");
        let seen = with_blind_page("about:blank", &profile, |browser| browser.evaluate(&run)).unwrap();
        assert!(number(&seen["collected"]) >= 40, "it stands still among everything that lies around: {seen}");
        assert!(seen["nearest"].as_f64().is_some_and(|gap| gap > 5.0), "a foe comes too near: {seen}");
        assert_eq!(seen["burned"], false, "it stays where the ground will burn");
        assert_eq!(seen["strays"], json!([0, true]), "with the awakened requiem she only leaves her smoke to heal");
        assert!(seen["spare"].as_f64().is_some_and(|far| far > 0.0), "it steps back into a blow at the last moment: {seen}");
        assert!(seen["left"].as_f64().is_some_and(|far| far > 0.0), "it waits in its smoke until the blow lands: {seen}");
        assert_eq!(seen["crossed"], 12, "it does not go on afterwards: {seen}");
        assert!(seen["boss"].as_f64().is_some_and(|far| (5.0..200.0).contains(&far)), "nobody reaches the boss from there: {seen}");
        assert_eq!(seen["spoils"], json!(["阿卡丽碎片 ×3"]), "without the gold and marks, which the game counts itself");
        assert_eq!(seen["smoke"], json!([null, 2]), "nothing protects like her smoke");
        assert_eq!(seen["partner"], json!([null, 1]), "the gear that awakens a skill at its last level");
        assert_eq!(seen["others"], json!(["刷新"]), "others are dealt when nothing is any good");
        assert_eq!(seen["weak"], json!([["刷新"], ["排除", 1], [null, 0]]), "first others, then another one in place of the worst");
        assert_eq!(seen["good"], json!([null, 1]), "nothing is better than this");
        assert_eq!(seen["gifts"], json!([null, 0]), "only skills and gear can be left out");
        assert_eq!(seen["rune"], 1, "the one that wins most often");
        assert_eq!(seen["safe"], json!([null, 3]), "gear that keeps foes away, not what makes them stronger or only brings coins");
        assert_eq!(seen["guest"], json!([null, 2]), "the skill of another hero that protects best comes before middling gear");
    }

    #[test]
    fn hears_from_the_script_how_a_battle_ended() {
        let profile = std::env::temp_dir().join("farm-helper-test-ended");
        let page = "window.farmBattle = { step: 'over', time: 910, level: 51, won: true, loot: ['肥料 ×5'], tell() { return this; } }; 1";
        let ending = with_blind_page("about:blank", &profile, |browser| {
            browser.evaluate(page)?;
            battle(browser, &order(), &AtomicBool::new(false))
        });
        assert_eq!(ending.unwrap(), Ending { won: true, time: 910.0, level: 51, loot: vec!["肥料 ×5".into()] });
    }

    /// Plays against a local copy of the farm page and leaves after so many seconds. Needs the test server.
    #[test]
    #[ignore]
    fn plays_on_a_copy_of_the_page() {
        let server = std::env::var("FARM_TEST_SERVER").unwrap();
        let folder = std::path::PathBuf::from(std::env::var("FARM_TEST_PROFILES").unwrap());
        let seconds = std::env::var("FARM_TEST_SECONDS").map_or(60, |seconds| seconds.parse().unwrap());
        let farm = std::env::var("FARM_TEST_NAME").unwrap_or("wild1".into());
        let level = std::env::var("FARM_TEST_LEVEL").unwrap_or("青铜".into());
        let hero = std::env::var("FARM_TEST_HERO").unwrap_or("阿卡丽".into());
        let started = Instant::now();
        let order = Order { url: format!("{server}/farm/{farm}"), profile: folder.join(&farm), hero: hero.clone(), level: level.clone() };
        let stop = Arc::new(AtomicBool::new(false));
        let late = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            late.store(true, SeqCst);
        });
        let ending = play(&order, &stop).unwrap();
        println!("{farm}, {hero}, {level}: {ending:?} in {}s", started.elapsed().as_secs());
        assert!(ending.time > 20.0 && ending.level > 1, "it did not really play");
    }
}

//! Background worker: tends the farm, watches neighbours and steals ripe crops.

use crate::bugs;
use crate::costs::{self, Cost};
use crate::income::{self, Count, Income};
use crate::dive::{self, Prices};
use crate::eta;
use crate::folk::{self, Errand, Stroll, Tale, Thing, Visit};
use crate::friends;
use crate::home;
use crate::land;
use crate::menu::{self, Place, Request, Section, RIFT};
use crate::mine;
use crate::news::News;
use crate::plan;
use crate::sail::{self, Move};
use crate::thefts::Theft;
use crate::treasure::{self, prize, Hunt, Step, AHEAD};
use crate::update;
use crate::wild::{self, Fighter};
use crate::zaun;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MAX_FARMS: usize = 6; // Each one asks the game for news twice a minute
pub const GAME: &str = "https://tuoz1bot.com";
const FARM_PREFIX: &str = "https://tuoz1bot.com/farm/";
const CHECK_SECONDS: u64 = 30; // Average time between checks
/// The shortest and the longest time between two looks at a neighbor, in seconds. Shorter than the protection, so every
/// ripe crop is seen in time.
const SCAN_INTERVAL: RangeInclusive<u64> = 5 * 60..=12 * 60;
const SCAN_SHARE: u64 = 12; // Seconds for each neighbor, so that looking at many of them leaves time for the farm
/// After ripening, only the owner can take a crop for this many seconds. The game does not say when that ends.
const GUARD: f64 = 900.0;
const JUST_RIPE: &str = "刚熟"; // The game's reason while a ripe crop is protected
const LOOK_AGAIN: f64 = 3.0; // Between two looks at a crop that is protected for longer than expected
const WATCH_TIME: f64 = 60.0; // Then such a crop is left to the normal checks
/// Stealing starts this many seconds after the protection ends. The first theft follows about a second later,
/// so it lands about 1 to 5 seconds after that.
const STEAL_DELAY: std::ops::Range<f64> = 1.0..3.5;
const BUSY_BEFORE_STEAL: f64 = 20.0; // Do not start fishing this many seconds before the next theft
const STEAL_RETRY: Duration = Duration::from_secs(60); // Wait before revisiting the same farm
/// How long the pause between two thefts can be, in seconds.
pub const STEAL_PAUSE: RangeInclusive<f64> = 1.0..=120.0;
const SLOW_DOWN: Duration = Duration::from_secs(5 * 60); // Pause when the server asks for one
pub const MAX_UPGRADE_COST: i64 = 5000; // Never buy a single upgrade or plot above this price
pub const UPGRADE_RESERVE: i64 = 20_000; // Upgrades, plots and animals never take gold below this
const RIPE_MARGIN: f64 = 2.0; // Harvesting in the exact ripening second can miss plots
const GOLD_BAIT: &str = "gold_bait"; // Makes rare fish more likely
const MAX_FERTILIZER_PRICE: i64 = 10; // Stop buying if a bag costs more than this
const CONTEST_MARGIN: f64 = 180.0; // Stop fishing this many seconds before a contest
const CONTEST_ROUND: Duration = Duration::from_secs(90); // Contest fishing between two looks at the farm
const LAST_CAST: f64 = 8.0; // No contest cast starts this many seconds before the end
const BOAT_PATIENCE: Duration = Duration::from_secs(60); // The farm waits no longer than this for a boat to come to rest,
const BOAT_REST: f64 = 120.0; // and then works for this many seconds before the app looks for the boat again
const REFUSALS: u32 = 5; // In a row. A boat may set off between a look and a cast, and landing a big fish leaves the arena
const ARENA_SHORE: (f64, f64) = (400.0, 440.0); // Where the player stands in the contest arena, at the end of the path from the gate
const ARENA_POND: (i64, i64) = (400, 396); // Water in front of it that counts as the pond
const NO_CHANGE: f64 = 120.0; // No new version takes over this many seconds before it
const FISHING_TIME: f64 = 100.0; // One cast can take this long, because a big fish has to be landed
const PATIENCE: Duration = Duration::from_secs(20); // For an answer of the game
const ISLAND_PATIENCE: Duration = Duration::from_secs(8); // The page does not wait longer there either
const TRACE: &str = "trace";
const TRIP_TIME: f64 = 75.0; // A trip into the mine starts only when nothing else is due this soon, in seconds
const MEAL_TIME: f64 = 8.0; // How much longer a trip takes for each bread, which gives energy for five more hits
const LEAVE_TIME: f64 = 5.0; // The mine is left this many seconds before something else is due
const BUGS_TIME: f64 = 45.0; // The same for catching bugs
const DIVE_TIME: f64 = 100.0; // And for a dive
const BATTLE_MARGIN: f64 = 90.0; // A battle ends this many seconds before a contest
const LONG_TRIP: Duration = Duration::from_secs(8); // The farm gets its turn after a trip that took longer
const JOB_ROUNDS: usize = 4; // Collected goods complete orders, which bring rewards, and so on
const ABANDONED: Duration = Duration::from_secs(600); // Nobody is digging when the mine did not change for this long
const KEPT_ENTRIES: usize = 200; // How much of the log the window can show
/// Why the game does not answer: its author starts it anew with every update, several times on some days.
const AWAY: &str = "游戏在更新";
const NOT_READY: &str = "农场暂时连不上"; // What the game itself says shortly after that
const WORKS: &str = "运行中";
/// Ends the log of a farm that was removed. The next farm may use the same file.
const REMOVED: &str = "已移除这个农场";
/// The choice of a crop that leaves it to the app: whatever earns most in a minute.
pub const AUTO_CROP: &str = "auto";
const REFUSED_WAIT: Duration = Duration::from_secs(10 * 60); // Before repeating a refused automatic request
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const ERRAND_WAIT: Duration = Duration::from_secs(60 * 60); // Before anything in the towns is tried again
const WORD: &str = "folk_talk "; // A visit to the one whose name follows, among what is not tried again soon
const WALK_TIME: f64 = 60.0; // Seconds without a theft or a contest that a walk through a town needs
const WORD_TIME: f64 = 5.0; // And a word with somebody there

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Private link: anyone who has it can play this farm.
    pub farm_url: String,
    pub harvest: bool,
    pub plant: bool,
    pub water: bool,
    /// Only where the time that it saves is worth its price.
    pub fertilize: bool,
    pub buy_fertilizer: bool,
    pub steal: bool,
    /// The shortest and the longest pause between two thefts, in seconds.
    pub steal_pause: [f64; 2],
    /// Neighbor ids whose crops are never taken.
    pub never_steal: BTreeSet<String>,
    pub fish: bool,
    pub land_big_fish: bool,
    pub contest: bool,
    /// Every cast costs bait there.
    pub sea_contest: bool,
    /// The daily contest on the island. The app only wants the prize that everybody gets for taking part.
    pub treasure: bool,
    /// Trades marks and pirate coins for treasure maps, and digs where they lead.
    pub maps: bool,
    pub upgrade: bool,
    pub buy_plots: bool,
    pub claim_rewards: bool,
    /// Gives one of each new find to the museum. The game never gives them back.
    pub donate: bool,
    /// Lets the most useful pet follow for each kind of work, and trains the pets.
    pub pets: bool,
    /// Fills one crate first when a daily task asks for it.
    pub tasks: bool,
    /// Unlocks heroes for their bonus. That cannot be undone.
    pub heroes: bool,
    pub deliver_orders: bool,
    /// Swaps orders that this farm cannot fill, and those that add too little.
    pub skip_orders: bool,
    pub plant_for_orders: bool,
    /// Buys what orders miss from other players, or asks them for it.
    pub market: bool,
    /// Sells what other players ask for when they pay no less than it is worth to the farm.
    pub sell_wanted: bool,
    /// Gives the big order of the server just enough for its prize.
    pub club: bool,
    /// Offers goods of no other use to other players before the shop gets them.
    pub stall: bool,
    pub sell_spare: bool,
    pub tend_animals: bool,
    /// Fond animals more often give one product more.
    pub treats: bool,
    /// Pays off slowly, so it is off until the player wants it.
    pub gym: bool,
    pub buy_animals: bool,
    /// Sells animals to make room for ones that earn much more.
    pub swap_animals: bool,
    pub collect_crafts: bool,
    /// Also collects what is finished, because that frees the machines.
    pub make_goods: bool,
    pub gather: bool,
    /// Waters neighbors' plots while looking at their farms.
    pub help: bool,
    /// Leaves one poop a day at friends' farms, which is fertilizer for them.
    pub poop: bool,
    /// Says yes to people who want to be friends, and asks others.
    pub friends: bool,
    /// Does errands for the people of the towns, talks to them, gives them something small, and plays the games of 祖安.
    pub towns: bool,
    /// Whom the app does not ask to be friends any more. After its own request this is when it was sent, in Unix seconds,
    /// and 0 when there is nothing to take back.
    pub asked: BTreeMap<String, i64>,
    /// People who asked or were friends, and to whom the player said no.
    pub not_friends: BTreeSet<String>,
    pub mine: bool,
    /// Eats spare bread before a trip into the mine.
    pub mine_food: bool,
    pub breed: bool,
    pub bugs: bool,
    pub dive: bool,
    /// Fights battles for the rewards of each day.
    pub wild: bool,
    /// Lets every hero win once.
    pub wild_heroes: bool,
    /// The switches that were on before the player turned all of them at once.
    pub chosen: Option<BTreeSet<String>>,
    /// The player has read that better animals are possible now.
    pub raptor_notice_read: bool,
    /// Grows wherever nothing else is needed, see `AUTO_CROP`.
    pub crop: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            farm_url: String::new(),
            harvest: true,
            plant: true,
            water: true,
            fertilize: true,
            buy_fertilizer: false,
            steal: true,
            steal_pause: [4.0, 8.0],
            never_steal: BTreeSet::new(),
            fish: false,
            land_big_fish: false,
            contest: false,
            sea_contest: false,
            treasure: false,
            maps: false,
            upgrade: false,
            buy_plots: false,
            claim_rewards: false,
            donate: false,
            pets: false,
            tasks: false,
            heroes: false,
            deliver_orders: false,
            skip_orders: false,
            plant_for_orders: false,
            market: false,
            sell_wanted: false,
            club: false,
            stall: false,
            sell_spare: false,
            tend_animals: false,
            treats: false,
            gym: false,
            buy_animals: false,
            swap_animals: false,
            collect_crafts: false,
            make_goods: false,
            gather: false,
            help: false,
            poop: false,
            friends: false,
            towns: false,
            asked: BTreeMap::new(),
            not_friends: BTreeSet::new(),
            mine: false,
            mine_food: true,
            breed: false,
            bugs: false,
            dive: false,
            wild: false,
            wild_heroes: false,
            chosen: None,
            raptor_notice_read: false,
            crop: AUTO_CROP.into(),
        }
    }
}

#[derive(Clone, Default)]
pub struct Crop {
    pub id: String,
    pub name: String,
    pub level: i64,
    /// Gold a minute of a plot with it.
    pub rate: f64,
}

#[derive(Clone, Default)]
pub struct Plot {
    pub crop: Option<String>,
    pub planted_at: f64,
    pub ready_at: f64,
}

#[derive(Clone, Default)]
pub struct Neighbor {
    pub pid: String,
    /// The author of the game does not count, who is everybody's friend.
    pub friend: bool,
    pub name: String,
    /// The name with that of the farm.
    pub label: String,
    pub level: i64,
    pub dog: bool,
    pub stealable: i64,
}

#[derive(Default)]
pub struct Shared {
    /// Which of the player's farms this is, counted from 0. Decides the names of its files.
    pub slot: usize,
    pub config: Config,
    /// The name of the farm in the game.
    pub name: String,
    pub status: String,
    pub gold: i64,
    pub level: i64,
    pub fertilizer: i64,
    pub fertilizer_price: i64,
    pub fertilizer_pack: i64,
    pub plots: Vec<Plot>,
    /// Price and farm level needed for the next plot.
    pub next_plot: Option<(i64, i64)>,
    pub crops: Vec<Crop>,
    pub neighbors: Vec<Neighbor>,
    /// When the next crop of each neighbor can be taken.
    pub next_free: HashMap<String, Option<f64>>,
    /// The pet that follows the player, and all pets they have.
    pub pet: String,
    pub pets: Vec<String>,
    pub casts_left: i64,
    /// How many plots of neighbors can still be watered today.
    pub help_left: i64,
    /// How many more poops the game allows today.
    pub poop_left: i64,
    /// A hooked big fish that has to be landed on the farm page.
    pub big_fish: bool,
    /// The app is playing that fight right now.
    pub landing: bool,
    pub fish_caught: i64,
    /// The player's standing while a contest runs.
    pub contest: String,
    /// What the game tells about the next and the last treasure contest.
    pub treasure: Value,
    /// The hero and the difficulty of the battle that the app fights now, and when it began.
    pub battle: Option<(String, i64)>,
    pub upgrades: String,
    /// What a plot, a machine and a pen usually earn in a minute.
    pub income: String,
    /// What is left of the daily limit for orders.
    pub limit: String,
    /// The gold for each point of it that an order has to add to be kept for the next day.
    pub wait_worth: f64,
    pub stolen: i64,
    pub bitten: i64,
    /// Every successful theft in the farm's log, oldest first.
    pub thefts: Vec<Theft>,
    /// Everything that the farm paid for according to its log, oldest first.
    pub costs: Vec<Cost>,
    /// Everything that came in according to its log, oldest first.
    pub incomes: Vec<Income>,
    /// What the game counted itself when the app looked last.
    pub count: Count,
    /// What lies on the farm's stall for other players.
    pub stall: Value,
    pub log: VecDeque<String>,
    pub pens: Vec<Place>,
    pub machines: Vec<Place>,
    /// Everything the player can do now, for each part of the farm.
    pub menu: Vec<Section>,
    /// Buttons that were pressed and not handled yet.
    pub requests: VecDeque<Request>,
    /// The game's fixed lists, because not every reply repeats them.
    pub catalog: Value,
    /// What is new in the game. All farms share it.
    pub news: News,
    /// A new version waits for a good moment, so no battle begins that would hold it up.
    pub update_waits: bool,
    /// A new version wants to take over, so nothing new starts.
    pub leaving: bool,
    /// The worker has noticed that, and nothing of its own is under way.
    pub resting: bool,
}

pub type State = Arc<Mutex<Shared>>;

pub fn lock(state: &State) -> MutexGuard<'_, Shared> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The name of a farm's own file. The first farm keeps the plain name.
fn file_name(base: &str, slot: usize, ending: &str) -> String {
    if slot == 0 { format!("{base}{ending}") } else { format!("{base}-{}{ending}", slot + 1) }
}

/// The names of the settings and of the log of a farm.
pub fn file_names(slot: usize) -> [String; 2] {
    [file_name("config", slot, ".json"), file_name("farm-helper", slot, ".log")]
}

fn config_file(slot: usize) -> PathBuf {
    home::file(&file_names(slot)[0])
}

fn log_file(slot: usize) -> PathBuf {
    home::file(&file_names(slot)[1])
}

/// The farms that were saved, or an empty first one.
pub fn saved_farms() -> Vec<usize> {
    let mut slots: Vec<usize> = (0..MAX_FARMS).filter(|&slot| config_file(slot).exists()).collect();
    if slots.is_empty() {
        slots.push(0);
    }
    slots
}

/// Whether the app ever looked after a farm here.
pub fn was_used() -> bool {
    (0..MAX_FARMS).any(|slot| config_file(slot).exists() || log_file(slot).exists())
}

/// A place for one more farm. Skips old logs, so two farms never share one.
pub fn free_slot(used: &[usize]) -> Option<usize> {
    let free = |slot: &usize| !used.contains(slot) && !config_file(*slot).exists();
    let clean = (0..MAX_FARMS).filter(free).find(|&slot| !log_file(slot).exists());
    clean.or_else(|| (0..MAX_FARMS).find(free))
}

fn read_config(text: &str) -> serde_json::Result<Config> {
    let mut settings: Value = serde_json::from_str(text)?;
    // The treasure contest came later than the one for fishing. Whoever takes part in that one also wants to be in this one.
    if settings["treasure"].is_null() && settings["contest"].is_boolean() {
        settings["treasure"] = settings["contest"].clone();
    }
    serde_json::from_value(settings)
}

pub fn load_config(slot: usize) -> Result<Config, String> {
    match std::fs::read_to_string(config_file(slot)) {
        Ok(text) => read_config(&text).map_err(|e| format!("{}: {e}", file_names(slot)[0])),
        Err(_) => Ok(Config::default()),
    }
}

pub fn save_config(slot: usize, config: &Config) -> Result<(), String> {
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    home::save(&file_names(slot)[0], &text)
}

/// Forgets the settings and the link of a farm. Its log stays.
pub fn forget_farm(slot: usize) -> Result<(), String> {
    match std::fs::remove_file(config_file(slot)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => {
            write_log(slot, now() as i64, REMOVED);
            Ok(())
        }
    }
}

fn write_log(slot: usize, at: i64, text: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log_file(slot)) {
        let _ = writeln!(file, "{at} {text}");
    }
}

/// What the log file of a farm still knows: the latest entries for the window, every theft, every purchase, and all income.
fn remember(file: &Path) -> (VecDeque<String>, Vec<Theft>, Vec<Cost>, Vec<Income>) {
    let bytes = std::fs::read(file).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let entries: Vec<(i64, &str)> =
        text.lines().filter_map(|line| line.split_once(' ')).filter_map(|(at, text)| Some((at.parse().ok()?, text))).collect();
    // A farm that was removed leaves its file to the next one.
    let start = entries.iter().rposition(|(_, text)| *text == REMOVED).map_or(0, |i| i + 1);
    let own = &entries[start..];
    let latest = own.iter().rev().take(KEPT_ENTRIES).map(|(at, text)| format!("{at}|{text}")).collect();
    let (mut paid, mut came) = (Vec::new(), Vec::new());
    for (at, text) in own {
        costs::add(&mut paid, *at, text);
        income::add(&mut came, *at, text);
    }
    (latest, own.iter().filter_map(|(at, text)| Theft::read(*at, text)).collect(), paid, came)
}

/// Starts to look after one farm. It stops when the returned sender is dropped.
pub fn start(slot: usize, config: Result<Config, String>, hello: String, news: News) -> (State, Sender<()>) {
    let (config, status) = match config {
        Ok(config) => (config, "启动中…".to_owned()),
        Err(error) => (Config::default(), format!("出错：{error}")),
    };
    let (log, thefts, costs, incomes) = remember(&log_file(slot));
    let state: State = Arc::new(Mutex::new(Shared { slot, config, status, log, thefts, costs, incomes, news, ..Default::default() }));
    let (wake, wake_rx) = channel();
    let worker = state.clone();
    std::thread::spawn(move || match Bot::new(worker.clone()) {
        Ok(bot) => bot.run(&hello, wake_rx),
        Err(error) => lock(&worker).status = format!("出错：{error}"),
    });
    (state, wake)
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// A number from `least` to `most` that varies each time.
pub fn between(least: f64, most: f64) -> f64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    least + (most - least) * f64::from(nanos / 100 % 1000) / 999.0
}

/// A small varying pause, so requests are spread out.
fn pause(min_ms: u64, max_ms: u64) {
    std::thread::sleep(Duration::from_secs_f64(between(min_ms as f64, max_ms as f64) / 1000.0));
}

/// The shortest and the longest pause between two thefts. The settings can be changed by hand, so any two numbers have to do.
fn pause_range(setting: [f64; 2]) -> (f64, f64) {
    let [one, other] = setting.map(|seconds| seconds.clamp(*STEAL_PAUSE.start(), *STEAL_PAUSE.end()));
    (one.min(other), one.max(other))
}

/// Seconds from one theft to the next.
fn steal_pause(setting: [f64; 2]) -> f64 {
    let (least, most) = pause_range(setting);
    between(least, most)
}

/// How long the app relies on what it saw at a neighbor.
fn scan_interval(neighbors: usize) -> Duration {
    Duration::from_secs((neighbors as u64 * SCAN_SHARE).clamp(*SCAN_INTERVAL.start(), *SCAN_INTERVAL.end()))
}

fn is_true(value: &Value) -> bool {
    value.as_bool().unwrap_or(false)
}

fn message(reply: &Value) -> &str {
    reply["msg"].as_str().filter(|m| !m.is_empty()).unwrap_or("没有说明")
}

/// The plots of a neighbor that a visitor can still water.
fn thirsty_plots(farm: &Value, outdoors: usize) -> Vec<usize> {
    let thirsty = |p: &Value| {
        p["crop"].is_string() && p["help_w"].is_null() && !is_true(&p["ripe"]) && !is_true(&p["fert_full"])
    };
    menu::list(&farm["plots"]).take(outdoors).enumerate().filter(|(_, p)| thirsty(p)).map(|(i, _)| i).collect()
}

/// Whether the app takes part in this fishing contest. Every cast at sea costs bait, so that has a switch of its own, and
/// small farms cannot even sell what they catch there.
fn joins(contest: &Value, me: &Value, catalog: &Value, config: &Config) -> bool {
    if contest["kind"] != "sea" {
        return config.contest;
    }
    let sea = menu::list(&catalog["spots"]).find(|spot| spot["id"] == "sea");
    config.sea_contest && sea.is_none_or(|sea| menu::number(&me["level"]) >= menu::number(&sea["level"]))
}

/// How many contest casts are left whose fish can be sold. Later ones only score.
fn contest_casts(contest: &Value) -> i64 {
    let free = contest["free_left"].as_i64().unwrap_or(0);
    free.min(contest["sell_left"].as_i64().unwrap_or(free))
}

fn wait_for_bite(cast: &Value) -> Result<(), String> {
    let bite = cast["bite_ms"].as_u64().ok_or("钓鱼：没收到咬钩时间")?.min(60_000);
    let window = cast["window_ms"].as_u64().unwrap_or(0);
    std::thread::sleep(Duration::from_millis(bite + (window / 3).min(600)));
    Ok(())
}

/// The last theft from each neighbor and how long the other farms of this app keep away then, so that no neighbor sees two of
/// them at once.
type Turns = BTreeMap<String, (f64, f64)>;
static TURNS: Mutex<Turns> = Mutex::new(Turns::new());

fn turns() -> MutexGuard<'static, Turns> {
    TURNS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The farms of the player, as the game calls them.
static OWN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn own() -> MutexGuard<'static, BTreeSet<String>> {
    OWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Two farms come in turn when each keeps away for half of the shortest pause. So both keep the pace that the player wants.
fn distance(setting: [f64; 2]) -> f64 {
    pause_range(setting).0 / 2.0
}

/// When a farm may steal from a neighbor where another farm of this app was. A farm with a long pause does not hold up a quick one.
fn next_turn(turns: &Turns, pid: &str, setting: [f64; 2]) -> f64 {
    turns.get(pid).map_or(0.0, |(last, away)| last + away.min(distance(setting)))
}

/// Whether this farm may steal from a neighbor now. Then the other farms have to wait.
fn my_turn(pid: &str, setting: [f64; 2]) -> bool {
    let mut turns = turns();
    let free = next_turn(&turns, pid, setting) <= now();
    if free {
        turns.insert(pid.to_owned(), (now(), distance(setting)));
    }
    free
}

/// Seconds to wait before stealing a crop that anyone can take from `free` on.
fn steal_delay(slot: usize, pid: &str, free: f64) -> f64 {
    let mut hasher = DefaultHasher::new();
    // With the slot, it is not always the same farm of the player that comes first.
    (slot, pid, free.to_bits()).hash(&mut hasher);
    let share = (hasher.finish() % 1000) as f64 / 1000.0;
    STEAL_DELAY.start + share * (STEAL_DELAY.end - STEAL_DELAY.start)
}

/// When to come for this crop. Nothing if it can be taken right now, or not at all.
fn free_at(plot: &Value, time: f64) -> Option<f64> {
    plot["crop"].as_str()?;
    let free = plot["ready_at"].as_f64()? + GUARD;
    let just_freed = (free..free + STEAL_DELAY.start).contains(&time);
    if is_true(&plot["steal"]) {
        return just_freed.then_some(free);
    }
    if time < free || just_freed {
        return Some(free);
    }
    let guarded = plot["why"].as_str().is_some_and(|why| why.contains(JUST_RIPE));
    (guarded && time < free + WATCH_TIME).then_some(time + LOOK_AGAIN)
}

struct Scan {
    at: Instant,
    tried_at: Option<Instant>,
}

/// The neighbor where the app steals now. The farm has its turn between two thefts, so this is kept until the last one.
#[derive(Default)]
struct Round {
    pid: String,
    /// The plots that had their turn. One where a dog bit gets another one in the next round.
    done: HashSet<String>,
    refused: usize,
}

pub struct Bot {
    state: State,
    agent: ureq::Agent,
    /// Where the game runs. Tests use their own.
    server: String,
    scans: HashMap<String, Scan>,
    attempted: HashSet<String>,
    paused_until: Option<Instant>,
    /// The cast that turned into a fight.
    fight_cast: Option<Value>,
    /// The app tried to land this cast and could not, so it is left for the player.
    left_to_player: Option<Value>,
    /// How far the game's clock is ahead of this computer's, in seconds.
    clock_ahead: f64,
    /// The contest still runs, so the next check follows at once.
    check_again: bool,
    /// How many actions the game has accepted. Goods and orders only change with one.
    actions: u64,
    /// Only the contest matters now: no farm work and no stealing.
    in_contest: bool,
    /// The mine as last seen with someone in it, and since when it looks like that. Without a time, this is where a trip of the
    /// app itself was cut off.
    dug: Option<(Value, Option<Instant>)>,
    /// The floors of the mine that were seen on this day of the game.
    floors: mine::Floors,
    /// When the fishing contest begins, if the app takes part in it.
    contest_start: Option<f64>,
    /// The farm takes no part in a fishing contest before this, in the game's time.
    contest_from: f64,
    /// What the game took for the bait of the last cast.
    bait: i64,
    /// When the treasure contest begins, when its last minute begins, and when it ends.
    treasure: Option<[f64; 3]>,
    /// The contest where this farm was already, by its start, and whether it is done with it. If not, it comes back for the big
    /// chest of the last minute.
    hunted: Option<(f64, bool)>,
    /// The contest whose winners are not known yet.
    result_due: Option<f64>,
    /// Automatic requests the game refused, and when to try them again.
    refused: HashMap<String, Instant>,
    /// No theft comes before this, in the game's time.
    next_steal: f64,
    round: Round,
    /// The app does not look for new friends before this.
    next_stroll: Instant,
    /// When the day of the game ends, and whose farms had their poop until then.
    pooped: (f64, HashSet<String>),
    /// The app leaves no poop by itself before this.
    next_poop: Instant,
    fighter: Fighter,
    /// The battle that is over, and that the log does not know yet.
    fought: Option<wild::Ended>,
    /// The game does not answer because of an update.
    away: bool,
    /// How many announcements the player had not opened when the app read them last. Before that, there are fewer than none.
    unseen: i64,
    /// Whether something fills the screen of the player. Tests decide that themselves.
    screen_taken: fn() -> bool,
}

impl Bot {
    pub fn new(state: State) -> Result<Self, String> {
        let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
        let agent = ureq::AgentBuilder::new()
            .tls_connector(Arc::new(tls))
            .build();
        Ok(Self { state, agent, server: GAME.into(), scans: HashMap::new(), attempted: HashSet::new(), paused_until: None, fight_cast: None, left_to_player: None, clock_ahead: 0.0, check_again: false, actions: 0, in_contest: false, dug: None, floors: Default::default(), contest_start: None, contest_from: 0.0, bait: 0, treasure: None, hunted: None, result_due: None, refused: HashMap::new(), next_steal: 0.0, round: Round::default(), next_stroll: Instant::now(), pooped: Default::default(), next_poop: Instant::now(), fighter: Fighter::default(), fought: None, away: false, unseen: -1, screen_taken: update::full_screen })
    }

    /// `hello` is the first entry in the log.
    pub fn run(mut self, hello: &str, wake: Receiver<()>) {
        self.log(hello);
        let mut next_check = Instant::now();
        loop {
            // Whatever the farm does ends before the next turn, so this is where a new version can take over.
            while self.makes_way() {
                if wake.recv().is_err() {
                    return;
                }
                next_check = Instant::now();
            }
            let due = Instant::now() >= next_check;
            if due && !self.paused() && !self.config().farm_url.is_empty() {
                let before = std::mem::replace(&mut lock(&self.state).status, "检查中…".into());
                self.run_requests();
                let result = self.check();
                self.run_requests();
                let status = match result {
                    Ok(()) => WORKS.into(),
                    Err(error) if error == AWAY => format!("{AWAY}，稍后自动继续"),
                    Err(error) => format!("出错：{error}"),
                };
                // An update can take several checks, but the log tells about it once.
                if status != WORKS && (status != before || !status.starts_with(AWAY)) {
                    self.log(&status);
                }
                lock(&self.state).status = status;
            }
            if due {
                let jitter = (now() * 1000.0) as u64 % 12;
                let mut wait = Duration::from_secs(CHECK_SECONDS - 6 + jitter);
                if std::mem::take(&mut self.check_again) {
                    wait = Duration::ZERO;
                } else if let Some(start) = self.next_contest() {
                    wait = wait.min(Duration::from_secs_f64((start + 1.0 - self.game_time()).max(0.0)));
                }
                next_check = Instant::now() + wait;
            }
            let mut wait = next_check.saturating_duration_since(Instant::now());
            if let Some((_, at)) = self.next_theft() {
                wait = wait.min(Duration::from_secs_f64((at - self.game_time()).max(0.0)));
            }
            match wake.recv_timeout(wait) {
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Ok(()) => {
                    while wake.try_recv().is_ok() {}
                    next_check = Instant::now();
                }
            }
            self.steal_on_time();
        }
    }

    /// Whether a new version wants to take over. Then the window learns that nothing is under way here.
    fn makes_way(&mut self) -> bool {
        loop {
            let leaving = lock(&self.state).leaving;
            if leaving {
                self.leave_battle();
            }
            if self.answers(leaving) {
                return leaving;
            }
        }
    }

    /// Tells the window whether this farm is at rest, unless the window has changed its mind meanwhile.
    fn answers(&self, leaving: bool) -> bool {
        let mut state = lock(&self.state);
        let holds = state.leaving == leaving;
        if holds {
            state.resting = leaving;
        }
        holds
    }

    /// The game asked for a break.
    fn paused(&self) -> bool {
        self.paused_until.is_some_and(|until| Instant::now() < until)
    }

    fn game_time(&self) -> f64 {
        now() + self.clock_ahead
    }

    /// The neighbor to steal from next, and when. The delay is random, but stays the same for one crop.
    fn next_theft(&self) -> Option<(Neighbor, f64)> {
        if self.paused() || self.in_contest {
            return None;
        }
        let (slot, setting, neighbors, next_free) = {
            let shared = lock(&self.state);
            (shared.slot, shared.config.steal_pause, shared.neighbors.clone(), shared.next_free.clone())
        };
        let planned = neighbors.into_iter().filter(|n| self.may_steal(n)).filter_map(|n| {
            let free = next_free.get(&n.pid).copied().flatten()?;
            let turn = next_turn(&turns(), &n.pid, setting) + self.clock_ahead;
            let at = (free + steal_delay(slot, &n.pid, free)).max(self.next_steal).max(turn);
            Some((n, at))
        });
        let elsewhere = |n: &Neighbor| n.pid != self.round.pid; // It finishes at one neighbor first
        planned.min_by(|a, b| a.1.total_cmp(&b.1).then(elsewhere(&a.0).cmp(&elsewhere(&b.0))))
    }

    /// Plans another visit for when the next theft may come.
    fn come_back(&self, pid: &str) {
        lock(&self.state).next_free.insert(pid.to_owned(), Some(self.game_time() - STEAL_DELAY.end));
    }

    /// Goes to every neighbor whose time has come. Called often, so other work does not make it late.
    fn steal_on_time(&mut self) {
        while let Some((neighbor, _)) = self.next_theft().filter(|(_, at)| *at <= self.game_time()) {
            let result = self.visit(&neighbor.pid).and_then(|farm| self.steal_from(&neighbor, &farm));
            if let Err(error) = result {
                self.log(&format!("偷菜：{error}"));
                // The next normal check looks at this farm again.
                lock(&self.state).next_free.remove(&neighbor.pid);
            }
        }
    }

    fn config(&self) -> Config {
        lock(&self.state).config.clone()
    }

    fn log(&self, text: &str) {
        let at = now() as i64;
        let mut shared = lock(&self.state);
        // The offset is fixed by the UI; the file keeps plain Unix seconds.
        shared.log.push_front(format!("{at}|{text}"));
        shared.log.truncate(KEPT_ENTRIES);
        shared.thefts.extend(Theft::read(at, text));
        costs::add(&mut shared.costs, at, text);
        income::add(&mut shared.incomes, at, text);
        let slot = shared.slot;
        drop(shared);
        write_log(slot, at, text);
    }

    /// Logs what the game answered to an action, with the gold that the answer does not tell about.
    fn log_answer(&self, name: &str, reply: &Value) {
        let mut text = format!("{name}：{}", message(reply));
        let before = lock(&self.state).count;
        if let Some(after) = Count::read(&reply["state"]["me"]).filter(|_| before != Count::default()) {
            text = costs::with_price(text, after.spent - before.spent);
            text = income::with_gain(text, after.gain(before));
            if name.starts_with("卖给 ") {
                lock(&self.state).count.players = after.players; // So it is not taken for a sale at the stall
            }
        }
        self.log(&text);
    }

    /// Logs something longer that was done in the game, with the gold that it does not show. `end` comes after what was found.
    fn log_trip(&self, before: Count, text: String, end: &str) {
        let now = lock(&self.state).count;
        let (found, more) = income::untold(before, now, income::told(&text));
        // Each dive has a small task, which the game pays at the end.
        let task = if found > 0 && text.starts_with("潜水") { format!("，任务奖金 {} 金币", menu::grouped(found)) } else { String::new() };
        self.log(&format!("{text}{task}{end}{more}"));
    }

    /// The private part of the farm link.
    fn token(&self) -> Result<String, String> {
        self.config()
            .farm_url
            .trim()
            .strip_prefix(FARM_PREFIX)
            .filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .map(str::to_owned)
            .ok_or_else(|| "农场链接不对".into())
    }

    fn api(&mut self, route: &str, body: Option<Value>) -> Result<Value, String> {
        self.api_within(PATIENCE, route, body)
    }

    fn api_within(&mut self, limit: Duration, route: &str, body: Option<Value>) -> Result<Value, String> {
        let token = self.token()?;
        let url = format!("{}/api/farm/{token}{route}", self.server);
        let sent = now();
        let result = match body {
            Some(body) => self.agent.post(&url).timeout(limit).send_json(body),
            None => self.agent.get(&url).timeout(limit).call(),
        };
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(429, _)) => {
                self.paused_until = Some(Instant::now() + SLOW_DOWN);
                return Err("游戏提示太频繁，先停 5 分钟".into());
            }
            Err(ureq::Error::Status(_, response)) => response,
            // Do not print the error itself: it contains the private link.
            Err(ureq::Error::Transport(error)) => return Err(format!("网络问题（{}）", error.kind())),
        };
        let status = response.status();
        let received = now();
        let reply = response.into_json::<Value>().map_err(|_| format!("游戏回复异常（HTTP {status}）"));
        // First there is only the web server, and then the game itself tells that it is not ready.
        if (502..=504).contains(&status) || reply.as_ref().is_ok_and(|reply| message(reply).contains(NOT_READY)) {
            self.away = true;
            return Err(AWAY.into());
        }
        if std::mem::take(&mut self.away) {
            self.unseen = -1;
            lock(&self.state).news.look_soon();
        }
        let reply = reply?;
        if let Some(time) = reply["now"].as_f64() {
            self.clock_ahead = time - (sent + received) / 2.0;
        }
        Ok(reply)
    }

    /// Lets the pet follow that helps with this action, if the player has it.
    fn bring_pet(&mut self, action: &str) -> Result<(), String> {
        let Some(pet) = plan::best_pet(action).filter(|_| self.config().pets) else { return Ok(()) };
        let useful = {
            let shared = lock(&self.state);
            shared.pet != pet && shared.pets.iter().any(|p| p == pet)
        };
        let key = format!("use_pet {pet}");
        if !useful || self.is_refused(&key) {
            return Ok(());
        }
        let reply = self.api("/act", Some(json!({"action": "use_pet", "pet": pet})))?;
        self.apply(&reply["state"]);
        if !is_true(&reply["ok"]) {
            self.log(&format!("换宠物：{}", message(&reply)));
            self.refused.insert(key, Instant::now() + REFUSED_WAIT);
        }
        pause(500, 1000);
        Ok(())
    }

    fn is_refused(&self, key: &str) -> bool {
        self.refused.get(key).is_some_and(|until| Instant::now() < *until)
    }

    /// Does one of several small things that share an entry in the log. `None` means that the game refused it, which has an
    /// entry of its own.
    fn act_quietly(&mut self, name: &str, body: Value) -> Result<Option<Value>, String> {
        let reply = self.api("/act", Some(body))?;
        self.apply(&reply["state"]);
        pause(800, 1500);
        let done = is_true(&reply["ok"]);
        if done {
            self.actions += 1;
        } else {
            self.log(&format!("{name}：{}", message(&reply)));
        }
        self.steal_on_time();
        Ok(done.then_some(reply))
    }

    fn act(&mut self, name: &str, body: Value) -> Result<Value, String> {
        self.bring_pet(menu::text(&body["action"]))?;
        let reply = self.api("/act", Some(body))?;
        if !is_true(&reply["ok"]) {
            return Err(format!("{name}：{}", message(&reply)));
        }
        self.log_answer(name, &reply);
        self.apply(&reply["state"]);
        self.actions += 1;
        pause(1500, 3000);
        self.steal_on_time();
        Ok(reply)
    }

    /// Copies a game state into what the window shows.
    pub fn apply(&self, game: &Value) {
        let Some(plots) = game["me"]["plots"].as_array() else { return };
        if let Some(pid) = game["me"]["pid"].as_str() {
            own().insert(pid.to_owned());
        }
        let mut shared = lock(&self.state);
        if let Some(name) = game["me"]["name"].as_str() {
            shared.name = name.to_owned();
        }
        shared.gold = game["gold"].as_i64().unwrap_or(shared.gold);
        shared.level = game["me"]["level"].as_i64().unwrap_or(shared.level);
        shared.fertilizer = game["me"]["items"]["fertilizer"].as_i64().unwrap_or(0);
        shared.pet = menu::text(&game["me"]["pet"]).to_owned();
        let owned = menu::list(&game["me"]["pets"]).filter(|p| menu::number(&p["level"]) > 0);
        shared.pets = owned.map(|p| menu::text(&p["id"]).to_owned()).collect();
        let next = &game["me"]["next_plot"];
        shared.next_plot = next["price"].as_i64().zip(next["level"].as_i64());
        shared.casts_left = game["me"]["casts_left"].as_i64().unwrap_or(0);
        shared.help_left = game["me"]["help_left"].as_i64().unwrap_or(0);
        shared.poop_left = game["me"]["poop_left"].as_i64().unwrap_or(0);
        shared.big_fish &= !game["me"]["pending_cast"].is_null();
        shared.plots = plots
            .iter()
            .map(|p| Plot {
                crop: p["crop"].as_str().map(str::to_owned),
                planted_at: p["planted_at"].as_f64().unwrap_or(0.0),
                ready_at: p["ready_at"].as_f64().unwrap_or(0.0),
            })
            .collect();
        if let (Some(perks), Some(names)) = (game["me"]["perks"].as_array(), game["catalog"]["perks"].as_array()) {
            let label = |p: &Value| {
                let name = names.iter().find(|n| n["id"] == p["id"]).and_then(|n| n["name"].as_str());
                format!("{} {}", name.unwrap_or("?"), p["level"].as_i64().unwrap_or(0))
            };
            shared.upgrades = perks.iter().map(label).collect::<Vec<_>>().join("   ");
        }
        if game["catalog"]["items"].is_object() || game["catalog"]["items"].is_array() {
            shared.catalog = game["catalog"].clone();
            shared.news.offer(menu::text(&game["ver"]["catalog"]), &shared.catalog);
        }
        let before = shared.count;
        shared.count = Count::read(&game["me"]).unwrap_or(before);
        let from_players = if before.earned > 0 { shared.count.players - before.players } else { 0 };
        let offered = std::mem::replace(&mut shared.stall, game["me"]["stall"].clone());
        let Shared { costs, catalog, .. } = &mut *shared;
        costs::settle(costs, |item| {
            let wants = menu::list(&game["me"]["wants"]).filter(|w| menu::text(&menu::item_info(catalog, menu::text(&w["item"]))["name"]) == item);
            wants.map(|w| menu::number(&w["n"]) * menu::number(&w["price"])).reduce(|a, b| a + b)
        });
        shared.pens = menu::pens(game, &shared.catalog);
        shared.machines = menu::machines(game, &shared.catalog);
        shared.crops = menu::crops(game, &shared.catalog, &shared.config);
        shared.income = menu::usual_income(game, &shared.catalog, &shared.config);
        shared.limit = menu::day_limit(game);
        shared.wait_worth = eta::wait_worth(&game["me"]);
        shared.menu = menu::sections(game, &shared.catalog, &shared.config);
        let contest = &game["contest"];
        if contest.is_object() {
            let mine = &contest["me"];
            shared.contest = if !is_true(&contest["on"]) {
                String::new()
            } else {
                let count = |value: &Value| value.as_f64().unwrap_or(0.0) as i64;
                let free = count(&contest["free_left"]);
                if contest["kind"] == "sea" && !joins(contest, &game["me"], &shared.catalog, &shared.config) {
                    "大赛在海上，这一场不去".into()
                } else if mine.is_object() {
                    format!("大赛 {} 分，第 {} 名，还剩 {free} 竿", count(&mine["score"]), count(&mine["rank"]))
                } else {
                    format!("大赛进行中，还剩 {free} 竿")
                }
            };
        }
        if let Some([start, last_minute, _]) = treasure::times(&game["dig"], &shared.catalog["dig"]) {
            let time = game["now"].as_f64().unwrap_or_else(now);
            let soon = |from: f64| shared.config.treasure && (from - NO_CHANGE..from).contains(&time);
            if soon(start) {
                shared.contest = "挖宝大赛马上开始".into();
            } else if soon(last_minute) && self.hunted == Some((start, false)) {
                shared.contest = "大宝箱马上出来".into();
            }
            shared.treasure = game["dig"].clone();
        }
        let supplies = game["catalog"]["supplies"].as_array();
        if let Some(item) = supplies.into_iter().flatten().find(|s| s["id"] == "fertilizer") {
            shared.fertilizer_price = item["price"].as_i64().unwrap_or(0);
            shared.fertilizer_pack = item["pack"].as_i64().unwrap_or(0);
        }
        if let Some(neighbors) = game["neighbors"].as_array() {
            shared.neighbors = neighbors
                .iter()
                .map(|n| Neighbor {
                    pid: n["pid"].as_str().unwrap_or_default().into(),
                    friend: is_true(&n["friend"]) && !is_true(&n["author"]),
                    name: menu::text(&n["name"]).to_owned(),
                    label: friends::who(n),
                    level: n["level"].as_i64().unwrap_or(0),
                    dog: is_true(&n["dog"]),
                    stealable: n["stealable"].as_i64().unwrap_or(0),
                })
                .collect();
        }
        drop(shared);
        // Nobody tells when another player buys something from the stall. Only the gold shows it.
        if from_players > 0 {
            let goods = income::bought(&offered, &game["me"]["stall"], |id| self.item_name(id));
            self.log(&format!("{}：{goods}，得 {} 金币", income::STALL, menu::grouped(from_players)));
        }
    }

    fn check(&mut self) -> Result<(), String> {
        // Before the look at the farm, which then shows what the battle brought.
        self.fought = self.fought.take().or_else(|| self.fighter.ended(false));
        let game = self.api("", None)?;
        if !game["me"].is_object() {
            return Err(message(&game).to_owned());
        }
        self.apply(&game);
        self.notice_day(&game);
        let treasure = &game["dig"];
        self.treasure = treasure::times(treasure, &lock(&self.state).catalog["dig"]);
        self.tell_result(&treasure["last"]);
        self.tell_battle(&game);
        if self.called() {
            self.leave_battle();
            return self.hunt_treasure(treasure);
        }
        let spot = plan::fishing_spot(&game, &game["catalog"]["spots"]).map(|(id, bounty)| (id.to_owned(), bounty));
        let contest = &game["contest"];
        let until_contest = contest["start"].as_f64().unwrap_or(0.0) - game["now"].as_f64().unwrap_or_else(now);
        let contest_near = is_true(&contest["on"]) || (0.0..CONTEST_MARGIN).contains(&until_contest);
        self.check_again = false;
        self.contest_start = contest["start"].as_f64().filter(|_| joins(contest, &game["me"], &game["catalog"], &self.config()));
        let me = game["me"].clone();
        // A big fish that waits for the player blocks every cast, so the farm gets its turn meanwhile.
        let pending = &me["pending_cast"]["id"];
        let blocked = self.fight_cast.as_ref() == Some(pending)
            && (self.left_to_player == self.fight_cast || !self.config().land_big_fish);
        self.in_contest = self.contest_start.is_some()
            && is_true(&contest["on"])
            && self.game_time() >= self.contest_from
            && contest_casts(contest) > 0
            && self.game_time() < contest["end"].as_f64().unwrap_or(0.0) - LAST_CAST
            && !blocked;
        if self.in_contest {
            self.leave_battle();
            return self.fish_contest(&me, contest, BOAT_PATIENCE);
        }
        self.read_notices(&game);
        let battle = self.fight(&game);
        let contest_on = is_true(&contest["on"]);
        let seen = self.actions;
        // One problem should not stop the other jobs.
        // Plots come first, so a new one is planted in the same check.
        let (game, plot) = match self.buy_plot(&me) {
            Ok(Some(state)) => (state, Ok(())),
            Ok(None) => (game, Ok(())),
            Err(error) => (game, Err(error)),
        };
        let farm = self.tend_farm(game.clone());
        let jobs = self.do_jobs(game.clone(), seen);
        let upgrade = self.upgrade_farm(&me);
        let neighbors = self.watch_neighbors();
        let friends = self.stroll(&game);
        let started = Instant::now();
        let town = self.help_in_town(&game, seen);
        let games = self.play_in_zaun(&game);
        let done = battle.and(plot).and(farm).and(jobs).and(upgrade).and(neighbors).and(friends).and(town).and(games);
        if self.called() || started.elapsed() > LONG_TRIP {
            self.check_again = true;
            return done;
        }
        // Crops ripen and goods get ready during a long trip, so the next one waits until the farm is looked after.
        let trips: [fn(&mut Self, &Value) -> Result<(), String>; 3] = [Self::dig, Self::catch_bugs, Self::dive];
        let mut trips_done = Ok(());
        for trip in trips {
            let started = Instant::now();
            let result = trip(self, &me);
            if result.is_ok() && started.elapsed() > LONG_TRIP {
                self.check_again = true;
                return done.and(trips_done);
            }
            trips_done = trips_done.and(result);
        }
        // The daily casts are kept while a contest runs.
        let fish = if contest_on && self.contest_start.is_some() || self.called_within(FISHING_TIME) {
            Ok(())
        } else {
            self.fish(&me, spot, contest_near)
        };
        done.and(trips_done).and(fish)
    }

    /// Reads the announcements at the start, after an update, and when there is one more that the player has not opened.
    fn read_notices(&mut self, game: &Value) {
        let Some(unseen) = game["notice"]["unseen"].as_i64() else { return };
        if unseen > self.unseen {
            let Ok(reply) = self.api("/notice", None) else { return };
            lock(&self.state).news.announce(&reply["notices"]);
        }
        self.unseen = unseen;
    }

    /// Sends one request and logs the answer. Returns whether the game accepted it.
    fn send(&mut self, request: &Request) -> Result<bool, String> {
        self.bring_pet(menu::text(&request.body["action"]))?;
        let reply = self.api(request.route, Some(request.body.clone()))?;
        self.log_answer(&request.name, &reply);
        self.apply(&reply["state"]);
        self.actions += is_true(&reply["ok"]) as u64;
        pause(800, 1500);
        self.steal_on_time();
        Ok(is_true(&reply["ok"]))
    }

    /// Handles the buttons pressed on the "操作" page, in order.
    fn run_requests(&mut self) {
        loop {
            let next = lock(&self.state).requests.front().cloned();
            let Some(request) = next else { return };
            let result = match request.route {
                "/help" => self.help(&request),
                "/poop" => self.poop(&request),
                "/friend" => self.send(&request).map(|done| if done { self.settle(&request, true) }),
                "/errand" => self.errand(&request),
                "/folk" => self.look_around(&request),
                "/play" => self.play(&request),
                _ => self.send(&request).map(drop),
            };
            // It stays in the list until now, so the window shows it as busy.
            lock(&self.state).requests.pop_front();
            if let Err(error) = result {
                self.log(&format!("{}：{error}", request.name));
            }
        }
    }

    /// Does everything that can be done at once. Collected goods can complete orders and leave animals hungry,
    /// so the farm is looked at again until nothing is left to do.
    fn do_jobs(&mut self, mut game: Value, mut seen: u64) -> Result<(), String> {
        for _ in 0..JOB_ROUNDS {
            if self.actions != seen {
                game = self.api("", None)?;
                self.apply(&game);
            }
            seen = self.actions;
            self.run_jobs(plan::automatic(&game, &game["catalog"], &self.config()), &game)?;
            if self.actions == seen || self.called() {
                break;
            }
        }
        Ok(())
    }

    fn run_jobs(&mut self, jobs: Vec<Request>, game: &Value) -> Result<(), String> {
        for job in jobs {
            if self.called() {
                break;
            }
            let key = job.body.to_string();
            if self.is_refused(&key) {
                continue;
            }
            if !self.send(&job)? {
                self.refused.insert(key, Instant::now() + refused_wait(&job, game));
            } else if job.route == "/friend" {
                self.settle(&job, false);
            }
        }
        Ok(())
    }

    /// Waters a neighbor's plots as long as the game allows it today. Returns how many were dry.
    fn water_for(&mut self, pid: &str, farm: &Value) -> Result<usize, String> {
        // Plots after these are in the greenhouse, where visitors cannot help.
        let limit = lock(&self.state).catalog["plots_field"].as_u64().unwrap_or(12) as usize;
        let dry = thirsty_plots(farm, limit);
        for plot in &dry {
            let body = json!({"pid": pid, "plot": plot, "what": "water"});
            let request = Request { name: "帮浇水".into(), route: "/help", body };
            if lock(&self.state).help_left < 1 || !self.send(&request)? {
                break;
            }
        }
        Ok(dry.len())
    }

    fn help(&mut self, request: &Request) -> Result<(), String> {
        let pids: Vec<String> = match request.body["pid"].as_str() {
            Some(pid) => vec![pid.to_owned()],
            None => lock(&self.state).neighbors.iter().map(|n| n.pid.clone()).collect(),
        };
        let mut dry = 0;
        for pid in &pids {
            if lock(&self.state).help_left < 1 {
                break;
            }
            let farm = self.visit(pid)?;
            pause(800, 1500);
            dry += self.water_for(pid, &farm)?;
        }
        if dry == 0 {
            self.log(if pids.len() == 1 { "帮浇水：这家现在没有要浇的菜" } else { "帮浇水：现在没有哪家要浇水" });
        }
        Ok(())
    }

    /// On a new day of the game, every friend can get a poop again, and all rocks in the mine are back.
    fn notice_day(&mut self, game: &Value) {
        let Some(end) = game["day_end"].as_f64() else { return };
        if end != self.pooped.0 {
            self.pooped = (end, HashSet::new());
            self.floors.clear();
        }
    }

    /// Whose farms get a poop today.
    fn poops_today(&self) -> Vec<Neighbor> {
        let shared = lock(&self.state);
        let (day, done) = &self.pooped;
        friends::poop_today(&shared.neighbors, &own(), done, shared.poop_left, *day).into_iter().cloned().collect()
    }

    /// The game allows one a day for each farm, so there is no other try until tomorrow, whatever it answers.
    fn poop_at(&mut self, friend: &Neighbor) -> Result<(), String> {
        // One of the twelve places in front of the plots, where visitors stand.
        let place = between(0.0, 11.9) as i64;
        let body = json!({"pid": friend.pid, "x": 132 + 56 * (place % 3), "y": 206 + 48 * (place / 3)});
        self.send(&Request { body, ..friends::poop(&json!({"name": friend.name})) })?;
        self.pooped.1.insert(friend.pid.clone());
        self.next_poop = Instant::now() + friends::POOP_PAUSE;
        Ok(())
    }

    /// Goes to one friend, or to everybody who gets a poop today.
    fn poop(&mut self, request: &Request) -> Result<(), String> {
        let friends = match request.body["pid"].as_str() {
            Some(pid) => lock(&self.state).neighbors.iter().filter(|n| n.pid == pid).cloned().collect(),
            None => self.poops_today(),
        };
        if friends.is_empty() {
            self.log("拉屎：今天没有还能拉的好友");
        }
        for friend in friends {
            self.visit(&friend.pid)?;
            pause(800, 1500);
            self.poop_at(&friend)?;
        }
        Ok(())
    }

    fn affordable(&self, price: i64) -> bool {
        (1..=MAX_UPGRADE_COST).contains(&price) && lock(&self.state).gold - price >= UPGRADE_RESERVE
    }

    /// Buys at most one plot per check. Returns the new game state after a purchase.
    fn buy_plot(&mut self, me: &Value) -> Result<Option<Value>, String> {
        let next = &me["next_plot"];
        let (Some(price), Some(needed), Some(level)) =
            (next["price"].as_i64(), next["level"].as_i64(), me["level"].as_i64())
        else {
            return Ok(None);
        };
        if !self.config().buy_plots || level < needed || !self.affordable(price) {
            return Ok(None);
        }
        let state = self.act("开地", json!({"action": "buy_plot"}))?["state"].take();
        Ok(state["me"].is_object().then_some(state))
    }

    /// Buys at most one perk per check.
    fn upgrade_farm(&mut self, me: &Value) -> Result<(), String> {
        let (config, catalog) = (self.config(), lock(&self.state).catalog.clone());
        let Some((price, id)) = plan::next_perk(me, &catalog, &config).filter(|_| config.upgrade) else { return Ok(()) };
        if !self.affordable(price) {
            return Ok(());
        }
        self.act("升级", json!({"action": "upgrade_perk", "perk": id}))?;
        Ok(())
    }

    /// Makes at most one cast per check, so fishing never holds up the farm.
    fn fish(&mut self, me: &Value, spot: Option<(String, bool)>, contest_near: bool) -> Result<(), String> {
        if !self.config().fish {
            return Ok(());
        }
        // With contest fishing on, a waiting fish must not block the contest.
        let stay_out = contest_near && self.contest_start.is_none();
        if self.finish_open_cast(me, stay_out)? {
            return Ok(());
        }
        // Contests have prizes for other players, so the app stays out of them.
        if contest_near || me["casts_left"].as_i64().unwrap_or(0) < 1 || self.enters_battle(me) {
            return Ok(());
        }
        if self.next_theft().is_some_and(|(_, at)| at - self.game_time() < BUSY_BEFORE_STEAL) {
            return Ok(());
        }
        let (spot, bounty) = spot.ok_or("还没有能钓鱼的地方")?;
        // Rarer fish do not help a bounty, which mostly asks for common ones.
        let bait = if !bounty && menu::number(&me["items"][GOLD_BAIT]) > 0 { GOLD_BAIT } else { "" };
        let reply = self.cast(json!({"action": "cast", "spot": spot, "bait": bait}))?;
        let cast = &reply["cast"];
        if !is_true(&reply["ok"]) || cast["id"].is_null() {
            return Err(format!("钓鱼：{}", message(&reply)));
        }
        wait_for_bite(cast)?;
        self.reel(cast["id"].clone())?;
        self.land_big_fish(stay_out)
    }

    /// When the treasure contest needs the farm next, and until when. It goes there for its first points, and once more for the
    /// big chest of the last minute.
    fn island_time(&self) -> Option<(f64, f64)> {
        let [start, last_minute, end] = self.treasure.filter(|_| self.config().treasure)?;
        match self.hunted.filter(|(contest, _)| *contest == start) {
            None => Some((start, end)),
            Some((_, done)) => (!done).then_some((last_minute, end)),
        }
    }

    /// When the farm has to be ready for the next contest that the app takes part in.
    fn next_contest(&self) -> Option<f64> {
        let treasure = self.island_time().map(|(from, _)| from - AHEAD);
        [self.contest_start, treasure].into_iter().flatten().filter(|start| *start > self.game_time()).min_by(f64::total_cmp)
    }

    /// Whether no theft and no contest starts within this many seconds.
    fn quiet_for(&self, seconds: f64) -> bool {
        let soon = self.game_time() + seconds;
        let theft = self.next_theft().is_some_and(|(_, at)| at < soon);
        !theft && !self.next_contest().is_some_and(|start| start < soon) && !self.called()
    }

    /// Whether it is time for the treasure contest. Everything else can wait then.
    fn called(&self) -> bool {
        self.called_within(0.0)
    }

    /// Whether the treasure contest needs the farm in this many seconds.
    fn called_within(&self, seconds: f64) -> bool {
        self.island_time().is_some_and(|(from, until)| (from - AHEAD - seconds..until).contains(&self.game_time()))
    }

    fn item_name(&self, id: &str) -> String {
        let shared = lock(&self.state);
        let items = &shared.catalog["items"];
        let item = if items.is_object() { items.get(id) } else { menu::list(items).find(|i| i["id"] == id) };
        item.map(|i| menu::text(&i["name"])).filter(|n| !n.is_empty()).unwrap_or(id).to_owned()
    }

    /// Edge fails when its folder has a long path, so this is not next to the program.
    fn browser_folder(&self) -> PathBuf {
        std::env::temp_dir().join(file_name("farm-helper-browser", lock(&self.state).slot, ""))
    }

    /// Plays something on the hidden farm page, which reports the result to the game itself.
    /// Returns the farm afterwards. After a failure the same thing waits for a while.
    fn on_the_page<T>(&mut self, what: &str, play: impl FnOnce(&str, &Path) -> Result<T, String>) -> Result<Option<(T, Value)>, String> {
        if self.is_refused(what) {
            return Ok(None);
        }
        let url = format!("{FARM_PREFIX}{}", self.token()?);
        lock(&self.state).status = format!("正在{what}…");
        let outcome = play(&url, &self.browser_folder());
        lock(&self.state).status = "检查中…".into();
        let game = self.api("", None)?;
        self.apply(&game);
        match outcome {
            Ok(outcome) => Ok(Some((outcome, game))),
            Err(error) => {
                self.log(&format!("{what}：{error}，过会儿再试"));
                self.refused.insert(what.into(), Instant::now() + REFUSED_WAIT);
                Ok(None)
            }
        }
    }

    fn catch_bugs(&mut self, me: &Value) -> Result<(), String> {
        let bugs: BTreeSet<&str> =
            menu::list(&me["forage"]["spawns"]).filter(|s| s["kind"] == "bug").map(|s| menu::text(&s["item"])).collect();
        if !self.config().bugs || bugs.is_empty() || !self.quiet_for(BUGS_TIME) {
            return Ok(());
        }
        let farm = self.look()?;
        let before = lock(&self.state).count;
        let Some((results, game)) = self.on_the_page("抓虫", bugs::play)? else { return Ok(()) };
        let caught = self.brought(bugs, &farm["me"]["barn"], &game["me"]["barn"]);
        let missed = results.iter().filter(|caught| !**caught).count();
        let mut parts = Vec::new();
        if !caught.is_empty() {
            parts.push(format!("抓到 {}", caught.join("、")));
        }
        if missed > 0 {
            parts.push(format!("跑了 {missed} 只"));
        }
        self.log_trip(before, format!("抓虫：{}", if parts.is_empty() { "没抓到".into() } else { parts.join("，") }), "");
        // A bug that still sits there does not open the page again and again.
        self.refused.insert("抓虫".into(), Instant::now() + REFUSED_WAIT);
        Ok(())
    }

    fn dive(&mut self, me: &Value) -> Result<(), String> {
        let (dive, level) = (&me["dive"], menu::number(&me["level"]));
        if !self.config().dive || !dive.is_object() || level < menu::number(&dive["level"]) {
            return Ok(());
        }
        if let Some(deadline) = dive["cur"]["deadline"].as_f64() {
            // The player may be in the water on the farm page. A dive long out of air was left behind, so end it.
            if self.game_time() > deadline + 60.0 {
                self.act("潜水", json!({"action": "dive_up"}))?;
            }
            return Ok(());
        }
        if menu::number(&dive["left"]) < 1 || !self.quiet_for(DIVE_TIME) || self.enters_battle(me) {
            return Ok(());
        }
        let farm = self.look()?;
        let sea = lock(&self.state).catalog["sea"].clone();
        let prices: Prices = menu::list(&sea).map(|find| (menu::text(&find["id"]).to_owned(), find["price"].as_f64().unwrap_or(0.0))).collect();
        let before = lock(&self.state).count;
        if let Some((late, game)) = self.on_the_page("潜水", |url, profile| dive::play(url, profile, &prices))? {
            let finds = menu::list(&sea).map(|find| menu::text(&find["id"]));
            let brought = self.brought(finds, &farm["me"]["barn"], &game["me"]["barn"]);
            let left = menu::number(&game["me"]["dive"]["left"]);
            self.log_trip(before, format!("潜水：{}", dive::outcome(&brought, late)), &format!("，今天还能下水 {left} 次"));
        }
        Ok(())
    }

    /// Whether the page of a battle is still on its way there. A farm page that opens pulls in the line that is out and joins the
    /// dive, and would then never get to its battle.
    fn enters_battle(&self, me: &Value) -> bool {
        self.fighter.is_fighting() && !me["wild"]["cur"].is_object()
    }

    /// Battles go on beside everything else that the farm does. Only a contest needs the player somewhere else.
    fn fight(&mut self, game: &Value) -> Result<(), String> {
        let (me, config) = (&game["me"], self.config());
        let (contest, time) = (self.next_contest(), self.game_time());
        let contest_within = |seconds: f64| contest.is_some_and(|start| start < time + seconds);
        if self.fighter.is_fighting() {
            if !config.wild || contest_within(BATTLE_MARGIN) {
                self.fighter.stop();
            }
            return Ok(());
        }
        if !config.wild {
            return Ok(());
        }
        if let Some((id, true)) = wild::open_battle(me, self.game_time()) {
            let reply = self.api("/act", Some(json!({"action": "wild_end", "id": id, "late": true})))?;
            if !is_true(&reply["ok"]) {
                return Err(format!("{RIFT}：{}", message(&reply)));
            }
            self.log(&format!("{RIFT}：结算了没打完的一局{}", wild::gains(&me["wild"], &reply["state"]["me"]["wild"], &[])));
            self.apply(&reply["state"]);
            return Ok(());
        }
        let catalog = lock(&self.state).catalog.clone();
        let Some(plan) = self.fighter.next(me, &catalog, &game["day_end"], config.wild_heroes) else { return Ok(()) };
        let elsewhere = me["pending_cast"].is_object() || me["dive"]["cur"].is_object();
        if elsewhere || lock(&self.state).update_waits || contest_within(wild::LONGEST.as_secs_f64()) || (self.screen_taken)() {
            return Ok(());
        }
        let (hero, level) = (wild::hero_name(&catalog, &plan.hero).to_owned(), wild::name(&catalog, plan.difficulty).to_owned());
        let battle = format!("用{hero}打{level}");
        let order = wild::Order {
            url: format!("{FARM_PREFIX}{}", self.token()?),
            // Other pages of this farm can be open at the same time.
            profile: std::env::temp_dir().join(file_name("farm-helper-wild", lock(&self.state).slot, "")),
            hero,
            level,
        };
        if self.fighter.begin(order, plan, me["wild"].clone()) {
            lock(&self.state).battle = Some((battle, now() as i64));
        }
        Ok(())
    }

    /// Writes down how a battle went that is over. `game` has to be newer than its end.
    fn tell_battle(&mut self, game: &Value) {
        let Some((ending, plan, before)) = self.fought.take() else { return };
        lock(&self.state).battle = None;
        let told = match ending {
            Ok(ending) => wild::outcome(&ending, &plan, &lock(&self.state).catalog, &before, &game["me"]["wild"]),
            Err(error) => format!("{error}，过会儿再试"),
        };
        self.log(&format!("{RIFT}：{told}"));
    }

    /// Ends a battle early, and returns when the page has told the game about it.
    fn leave_battle(&mut self) {
        self.fighter.stop();
        self.fought = self.fought.take().or_else(|| self.fighter.ended(true));
        if self.fought.is_some() {
            lock(&self.state).battle = None;
            if let Ok(game) = self.look() {
                self.tell_battle(&game);
            }
        }
    }

    /// Looks at the farm once more, because this check may have changed a lot since it began.
    fn look(&mut self) -> Result<Value, String> {
        let game = self.api("", None)?;
        self.apply(&game);
        Ok(game)
    }

    /// What there is more of in the barn after a trip. The page itself does not always tell what was really brought.
    fn brought<'a>(&self, items: impl IntoIterator<Item = &'a str>, before: &Value, after: &Value) -> Vec<String> {
        let more = |id: &str| menu::number(&after[id]) - menu::number(&before[id]);
        items.into_iter().filter(|id| more(id) > 0).map(|id| format!("{} ×{}", self.item_name(id), more(id))).collect()
    }

    /// Uses the energy in the mine, wherever it brings most.
    fn dig(&mut self, me: &Value) -> Result<(), String> {
        let (mine, level) = (&me["mine"], menu::number(&me["level"]));
        let inside = menu::number(&mine["floor"]) > 0;
        if !inside {
            self.dug = None;
        }
        if !self.config().mine || level < menu::number(&mine["level"]) || !self.quiet_for(TRIP_TIME) {
            return Ok(());
        }
        let (mut mine, mut meals) = (mine.clone(), 0);
        if inside {
            // The player may be digging on the farm page. Go on only when nothing has changed for a while.
            let look = json!([mine["floor"], mine["cells"]]);
            match &self.dug {
                Some((seen, since)) if *seen == look => {
                    if since.is_some_and(|since| since.elapsed() < ABANDONED) {
                        return Ok(());
                    }
                }
                _ => {
                    self.dug = Some((look, Some(Instant::now())));
                    return Ok(());
                }
            }
            self.floors.insert(menu::number(&mine["floor"]), mine.clone());
        } else {
            let full = menu::number(&mine["en_max"]).min(mine::FULL_TRIP);
            if full < 1 || mine::energy(&mine) < full {
                return Ok(());
            }
            // Orders may have taken bread since this check began, and the player may have gone into the mine.
            let mut game = self.api("", None)?;
            self.apply(&game);
            if menu::number(&game["me"]["mine"]["floor"]) > 0 {
                return Ok(());
            }
            meals = self.eat(plan::meals(&game, &game["catalog"], &self.config()));
            mine = game["me"]["mine"].take();
        }
        let before = lock(&self.state).count;
        let (mut dug, mut found) = (BTreeSet::new(), BTreeMap::new());
        let mut result = self.dig_floors(&mut mine, &mut dug, &mut found);
        if result.is_err() || menu::number(&mine["floor"]) > 0 {
            let left = self.dig_step(json!({"action": "mine_leave"})).map(drop);
            if left.is_err() {
                self.dug = Some((json!([mine["floor"], mine["cells"]]), None));
            }
            result = result.and(left);
        }
        let found: Vec<String> = found
            .iter()
            .map(|(id, count)| if id == "gold" { format!("{count} 金币") } else { format!("{} ×{count}", self.item_name(id)) })
            .collect();
        let found = if found.is_empty() { "什么也没挖到".into() } else { format!("得 {}", found.join("、")) };
        let ate = if meals > 0 { format!("吃了 {meals} 个面包，") } else { String::new() };
        let floors: Vec<String> = dug.iter().map(i64::to_string).collect();
        let place = if floors.is_empty() { String::new() } else { format!("挖了第 {} 层，", floors.join("、")) };
        // Sometimes there is only time for a look at some floors.
        if meals > 0 || !floors.is_empty() {
            self.log_trip(before, format!("挖矿：{ate}{place}{found}"), "");
        }
        result
    }

    /// Eats spare bread, so one trip brings more. Only as much as there is time to use before something else is due.
    fn eat(&mut self, mut meals: i64) -> i64 {
        while meals > 0 && !self.quiet_for(TRIP_TIME + MEAL_TIME * meals as f64) {
            meals -= 1;
        }
        for eaten in 0..meals {
            if let Err(error) = self.dig_step(json!({"action": "eat", "item": plan::BREAD})) {
                // The trip works without food too.
                self.log(&error);
                return eaten;
            }
        }
        meals
    }

    /// Takes one step after the other, until the energy is used up or something else is due.
    fn dig_floors(&mut self, mine: &mut Value, dug: &mut BTreeSet<i64>, found: &mut BTreeMap<String, i64>) -> Result<(), String> {
        let ores = lock(&self.state).catalog["ores"].clone();
        while mine::energy(mine) > 0 && self.config().mine && !self.paused() && self.quiet_for(LEAVE_TIME) {
            let Some(step) = mine::next_step(&self.floors, mine, &ores) else { break };
            self.bring_pet(menu::text(&step["action"]))?;
            let here = menu::number(&mine["floor"]);
            let goal = match menu::text(&step["action"]) {
                "mine_enter" => menu::number(&step["floor"]),
                "mine_down" => here + 1,
                "mine_leave" => 0,
                _ => here,
            };
            // A floor where something goes wrong is left alone for the rest of the day, so the others get their turn.
            if goal > 0 {
                self.floors.insert(goal, Value::Null);
            }
            let (now, events) = self.dig_step(step)?;
            *mine = now;
            let floor = menu::number(&mine["floor"]);
            if floor > 0 {
                self.floors.insert(floor, mine.clone());
            }
            if goal == here {
                dug.insert(here);
            }
            for event in menu::list(&events).filter(|e| e["type"] == "mine_break") {
                for (item, count) in menu::needs(&event["items"]) {
                    *found.entry(item.clone()).or_default() += count;
                }
                if menu::number(&event["gold"]) > 0 {
                    *found.entry("gold".into()).or_default() += menu::number(&event["gold"]);
                }
            }
        }
        Ok(())
    }

    /// Sends one step and returns the mine after it, and what happened.
    fn dig_step(&mut self, body: Value) -> Result<(Value, Value), String> {
        let mut reply = self.api("/act", Some(body))?;
        self.apply(&reply["state"]);
        self.notice_day(&reply["state"]);
        if !is_true(&reply["ok"]) {
            return Err(format!("挖矿：{}", message(&reply)));
        }
        pause(600, 1100);
        Ok((reply["state"]["me"]["mine"].take(), reply["events"].take()))
    }

    /// Returns whether an earlier cast was still open.
    fn finish_open_cast(&mut self, me: &Value, stay_out: bool) -> Result<bool, String> {
        let pending = &me["pending_cast"]["id"];
        if pending.is_null() {
            return Ok(false);
        }
        // Reel it once, to see if it is a fight.
        if self.fight_cast.as_ref() != Some(pending) {
            self.reel(pending.clone())?;
        }
        self.land_big_fish(stay_out)?;
        Ok(true)
    }

    /// Fishes in the contest arena for a while, as long as the fish can be sold.
    fn fish_contest(&mut self, me: &Value, contest: &Value, patience: Duration) -> Result<(), String> {
        self.finish_open_cast(me, false)?;
        let end = contest["end"].as_f64().unwrap_or(0.0);
        let at_sea = contest["kind"] == "sea";
        let wanted = |config: Config| if at_sea { config.sea_contest } else { config.contest };
        let mut casts = contest_casts(contest);
        let (mut since, mut world) = (json!(0), json!(0));
        let (mut stand, mut words, mut refusals) = (ARENA_SHORE, Value::Null, 0);
        let face = if at_sea { "down" } else { "up" };
        let (started, mut last_cast) = (Instant::now(), Instant::now());
        while casts > 0 && wanted(self.config()) && !self.paused() && self.game_time() < end - LAST_CAST {
            // A big fish that could not be landed blocks every cast until the player lands it.
            if lock(&self.state).big_fish || started.elapsed() > CONTEST_ROUND {
                self.check_again = true;
                return Ok(());
            }
            self.run_requests();
            // The casts of a contest are only for players who are in the arena, and landing a big fish leaves it.
            let (x, y) = stand;
            let mut here = json!({"at": "arena", "since": since, "world": world, "x": x, "y": y, "face": face, "moving": false});
            if !words.is_null() {
                here["sail"] = words.take();
            }
            let reply = self.api("/presence", Some(here))?;
            if !is_true(&reply["ok"]) {
                refusals += 1;
                if refusals < REFUSALS {
                    pause(1000, 1500);
                    continue;
                }
                self.turn_away(&format!("进不了赛场，{}", message(&reply)), end);
                break;
            }
            (since, world) = (reply["seq"].clone(), reply["wseq"].clone());

            let (mut spot, mut float) = ("pond", ARENA_POND);
            if at_sea {
                match sail::next_move(&reply["sail"], reply["now"].as_f64().unwrap_or(0.0)) {
                    Move::Cast { stand: on_board, float: beside } => (spot, stand, float) = ("sea", on_board, beside),
                    Move::Over => {
                        self.contest_from = end;
                        break;
                    }
                    _ if last_cast.elapsed() > patience => {
                        self.contest_from = self.game_time() + BOAT_REST;
                        break;
                    }
                    other => {
                        if let Move::Say(said) = other {
                            words = said;
                        }
                        pause(1000, 1500);
                        continue;
                    }
                }
            }
            let ((x, y), (bx, by)) = (stand, float);
            let place = json!({"x": x, "y": y, "face": face});
            let reply = self.cast(json!({"action": "cast", "spot": spot, "bait": "", "bx": bx, "by": by, "arena": place}))?;
            let cast = &reply["cast"];
            if !is_true(&reply["ok"]) || cast["id"].is_null() {
                refusals += 1;
                if refusals < REFUSALS {
                    pause(1000, 1500);
                    continue;
                }
                self.turn_away(message(&reply), end);
                break;
            }
            (refusals, last_cast) = (0, Instant::now());
            casts -= 1;
            wait_for_bite(cast)?;
            let contest = self.reel(cast["id"].clone())?;
            if contest.is_object() {
                casts = contest_casts(&contest);
            }
            self.land_big_fish(false)?;
            pause(300, 700);
        }
        self.api("/presence", Some(json!({"leave": true})))?;
        self.check_again = true; // The next check follows at once and does the farm work
        Ok(())
    }

    /// Asking again would not help, and the farm would stand still until the contest is over.
    fn turn_away(&mut self, why: &str, end: f64) {
        self.contest_from = end;
        self.log(&format!("钓鱼大赛：{why}，这一场不钓了"));
    }

    /// Digs for treasure until the farm has its first points, or its part of the big chest. Everything else waits until then.
    fn hunt_treasure(&mut self, contest: &Value) -> Result<(), String> {
        let rules = lock(&self.state).catalog["dig"].clone();
        let mut hunt = Hunt::new(contest, &rules, now().to_bits());
        let mut trace = trace(&home::file(TRACE), lock(&self.state).slot, contest);
        // Each answer tells the time of the game a little differently, which must not bring two strikes closer together.
        let (time, began) = (self.game_time(), Instant::now());
        let clock = || time + began.elapsed().as_secs_f64();
        self.in_contest = true;
        lock(&self.state).status = "正在挖宝…".into();
        let mut result = Ok(());
        let (mut trouble, mut done) = (false, false);
        while self.config().treasure && !self.paused() && !lock(&self.state).leaving {
            self.run_requests();
            lock(&self.state).contest = hunt.standing(clock());
            let (at, step) = hunt.next(clock());
            if step == Step::Leave {
                done = true;
                break;
            }
            std::thread::sleep(Duration::from_secs_f64((at - clock()).max(0.0)));
            let sent = clock();
            let (route, body) = hunt.request(sent, step);
            let asked = body.to_string();
            match self.api_within(ISLAND_PATIENCE, route, Some(body)) {
                Ok(reply) => {
                    if let Some(file) = &mut trace {
                        let _ = writeln!(file, "{sent:.2} {:.2} {asked} {}", clock(), without_people(reply.clone()));
                    }
                    if let Err(error) = hunt.told(clock(), step, &reply) {
                        (done, result) = (true, Err(format!("挖宝大赛：{error}")));
                        break;
                    }
                }
                Err(error) => {
                    if !std::mem::replace(&mut trouble, true) {
                        self.log(&format!("挖宝大赛：{error}，接着试"));
                    }
                    pause(1500, 2500);
                    hunt.lost(clock());
                }
            }
        }
        if let Some([start, last_minute, _]) = self.treasure.filter(|_| done) {
            self.hunted = Some((start, clock() > last_minute - AHEAD)); // Whatever happened there, it never goes for a third time
        }
        if let Some(summary) = hunt.summary() {
            self.log(&format!("挖宝大赛：{summary}"));
            self.result_due = contest["start"].as_f64();
        }
        let _ = self.api_within(ISLAND_PATIENCE, "/presence", Some(json!({"leave": true, "at": "dig"})));
        self.in_contest = false;
        lock(&self.state).contest.clear();
        self.check_again = true; // The next check follows at once and does the farm work
        result
    }

    /// Writes down how the last treasure contest ended, once the game knows it.
    fn tell_result(&mut self, last: &Value) {
        if self.result_due.is_none() || last["start"].as_f64() != self.result_due {
            return;
        }
        self.result_due = None;
        let rank = menu::number(&last["me"]["rank"]);
        let prize = prize(&last["me"], &lock(&self.state).catalog);
        if rank > 0 {
            self.log(&format!("挖宝大赛：第 {rank} 名{prize}"));
        }
    }

    /// Plays the fight of a hooked big fish on the farm page, if there is one and it is allowed.
    fn land_big_fish(&mut self, contest_near: bool) -> Result<(), String> {
        let hooked = lock(&self.state).big_fish;
        if !hooked || contest_near || !self.config().land_big_fish || self.left_to_player == self.fight_cast {
            return Ok(());
        }
        let url = format!("{FARM_PREFIX}{}", self.token()?);
        let before = lock(&self.state).count;
        lock(&self.state).landing = true;
        let outcome = land::play(&url, &self.browser_folder());
        lock(&self.state).landing = false;
        // The entry in the log also tells what the farm got besides the fish.
        let seen = self.api("", None).map(|game| self.apply(&game));
        match outcome {
            Ok(outcome) => {
                lock(&self.state).fish_caught += i64::from(outcome.caught);
                self.log_trip(before, format!("大鱼：{}", outcome.text), "");
            }
            Err(error) => {
                self.left_to_player = self.fight_cast.clone();
                self.log(&format!("大鱼：{error}，去农场网页把它拉上来"));
            }
        }
        seen
    }

    /// Throws out a line and notes what its bait cost. Every water has its price, also in a contest, but the casts of a
    /// contest whose fish cannot be sold any more are free.
    fn cast(&mut self, body: Value) -> Result<Value, String> {
        self.bring_pet("cast")?;
        let (price, before) = {
            let shared = lock(&self.state);
            let spot = menu::list(&shared.catalog["spots"]).find(|spot| spot["id"] == body["spot"]);
            (spot.map_or(0, |spot| menu::number(&spot["bait"])), shared.count.spent)
        };
        let reply = self.api("/act", Some(body))?;
        self.apply(&reply["state"]);
        // The player may have bought something on the farm page meanwhile.
        self.bait = (lock(&self.state).count.spent - before).clamp(0, price);
        Ok(reply)
    }

    /// Returns the contest after the catch.
    fn reel(&mut self, cast: Value) -> Result<Value, String> {
        let bait = std::mem::take(&mut self.bait);
        let mut reply = self.api("/act", Some(json!({"action": "reel", "cast": cast})))?;
        self.apply(&reply["state"]);
        let event = |kind: &str| reply["events"].as_array().into_iter().flatten().find(|e| e["type"] == kind);
        if let Some(fight) = event("fight") {
            // The farm page runs the fight and reports how it ended, so this app never reports it.
            self.fight_cast = Some(if fight["cast"].is_null() { cast } else { fight["cast"].clone() });
            lock(&self.state).big_fish = true;
            let hint = if self.config().land_big_fish { "" } else { "，去农场网页把它拉上来" };
            self.log(&format!("{}{hint}", costs::with_bait("钓鱼：大鱼上钩了", bait)));
            return Ok(reply["state"]["contest"].take());
        }
        if event("catch").is_some() {
            lock(&self.state).fish_caught += 1;
        }
        self.log(&costs::with_bait(&format!("钓鱼：{}", message(&reply)), bait));
        Ok(reply["state"]["contest"].take())
    }

    fn tend_farm(&mut self, mut game: Value) -> Result<(), String> {
        let plots = |game: &Value| game["me"]["plots"].as_array().cloned().unwrap_or_default();
        let ripe = |p: &Value, time: f64| {
            p["crop"].is_string() && (is_true(&p["ripe"]) || p["ready_at"].as_f64().is_some_and(|t| t + RIPE_MARGIN <= time))
        };
        let clock = |game: &Value| game["now"].as_f64().unwrap_or_else(now);

        if self.config().harvest && plots(&game).iter().any(|p| ripe(p, clock(&game))) {
            game = self.act("收获", json!({"action": "harvest", "plot": "all"}))?["state"].take();
        }

        let config = self.config();
        if config.plant && plots(&game).iter().any(|p| !p["crop"].is_string()) {
            let catalog = lock(&self.state).catalog.clone();
            for body in plan::planting(&game, &catalog, &config)? {
                game = self.act("播种", body)?["state"].take();
            }
        }

        let time = clock(&game);
        if self.config().water
            && plots(&game).iter().any(|p| p["crop"].is_string() && !ripe(p, time) && !is_true(&p["watered"]))
        {
            game = self.act("浇水", json!({"action": "water", "plot": "all"}))?["state"].take();
        }

        let config = self.config();
        let slow = plan::slow_plots(&game, &lock(&self.state).catalog, &config);
        if config.fertilize && !slow.is_empty() {
            let needed = slow.len() as i64;
            let mut bags = lock(&self.state).fertilizer;
            if config.buy_fertilizer && bags < needed {
                self.buy_fertilizer(needed - bags)?;
                bags = lock(&self.state).fertilizer;
            }
            for plot in slow.into_iter().take(bags.max(0) as usize) {
                if self.called() {
                    break;
                }
                self.act("施肥", json!({"action": "fertilize", "plot": plot}))?;
            }
        }
        Ok(())
    }

    /// Buys whole packs, enough for `missing` plots, unless the gold is needed for the reserve.
    fn buy_fertilizer(&mut self, missing: i64) -> Result<(), String> {
        let (price, pack) = {
            let shared = lock(&self.state);
            (shared.fertilizer_price, shared.fertilizer_pack)
        };
        if pack < 1 || !(1..=MAX_FERTILIZER_PRICE).contains(&price) {
            return Err("肥料价格不对劲，没有买".into());
        }
        let count = (missing + pack - 1) / pack * pack;
        if !self.affordable(count * price) {
            return Ok(());
        }
        self.act("买肥料", json!({"action": "buy_supply", "item": "fertilizer", "count": count}))?;
        Ok(())
    }

    fn may_steal(&self, neighbor: &Neighbor) -> bool {
        let shared = lock(&self.state);
        let config = &shared.config;
        config.steal && !config.never_steal.contains(&neighbor.pid)
    }

    fn watch_neighbors(&mut self) -> Result<(), String> {
        let neighbors = lock(&self.state).neighbors.clone();
        let interval = scan_interval(neighbors.len());
        for neighbor in neighbors {
            self.run_requests();
            self.steal_on_time();
            if self.called() {
                break;
            }
            // A crop is free here since a moment ago and its time has not come yet.
            let free = lock(&self.state).next_free.get(&neighbor.pid).copied().flatten();
            if free.is_some_and(|t| t <= self.game_time()) && self.may_steal(&neighbor) {
                continue;
            }
            let (stale, tried) = match self.scans.get(&neighbor.pid) {
                Some(scan) => (
                    scan.at.elapsed() > interval,
                    scan.tried_at.is_some_and(|at| at.elapsed() < STEAL_RETRY),
                ),
                None => (true, false),
            };
            let steal = neighbor.stealable > 0 && !tried && self.may_steal(&neighbor);
            if !stale && !steal {
                continue;
            }
            let farm = self.visit(&neighbor.pid)?;
            if steal {
                self.steal_from(&neighbor, &farm)?;
            }
            if self.config().help {
                self.water_for(&neighbor.pid, &farm)?;
            }
            let poops = self.config().poop && Instant::now() >= self.next_poop;
            if poops && self.poops_today().iter().any(|friend| friend.pid == neighbor.pid) {
                self.poop_at(&neighbor)?;
            }
            pause(800, 1600);
        }
        Ok(())
    }

    /// Does errands for the people of the towns, talks to them, and gives them something.
    fn help_in_town(&mut self, game: &Value, seen: u64) -> Result<(), String> {
        let config = self.config();
        if !config.towns || !folk::is_waiting(game, &game["catalog"]) {
            return Ok(());
        }
        let latest = if self.actions != seen { Some(self.api("", None)?) } else { None };
        latest.iter().for_each(|latest| self.apply(latest));
        let game = latest.as_ref().unwrap_or(game);
        let catalog = &game["catalog"];
        let outlook = plan::outlook(game, catalog, &config);
        for errand in &outlook.errands {
            let (key, things) = (format!("folk_done {}", errand.who), errand.things());
            if self.is_refused(&key) || !self.quiet_for(if things.is_empty() { WORD_TIME } else { WALK_TIME }) {
                continue;
            }
            // Nobody hears the same thing again soon, whatever came of it. An update of the game may change how it tells that.
            self.refused.insert(key, Instant::now() + ERRAND_WAIT);
            self.do_errand(errand, things, catalog)?;
        }
        self.call_on_all(folk::visits(game, catalog, &config, &outlook), catalog)
    }

    /// Does the errand that the player pressed the button of.
    fn errand(&mut self, request: &Request) -> Result<(), String> {
        let game = self.api("", None)?;
        self.apply(&game);
        let errands = folk::errands(&game, &game["catalog"], &self.config());
        match errands.iter().find(|errand| request.body["who"] == errand.who) {
            Some(errand) => self.do_errand(errand, errand.things(), &game["catalog"]).map(drop),
            None => {
                self.log(&format!("{}：这件现在做不了", request.name));
                Ok(())
            }
        }
    }

    /// Visits everybody because the player pressed the button for it.
    fn look_around(&mut self, request: &Request) -> Result<(), String> {
        let game = self.api("", None)?;
        self.apply(&game);
        let (catalog, config) = (&game["catalog"], self.config());
        let visits = folk::visits(&game, catalog, &config, &plan::outlook(&game, catalog, &config));
        if visits.is_empty() {
            self.log(&format!("{}：今天都走过了", request.name));
        }
        self.refused.retain(|key, _| !key.starts_with(WORD)); // The player wants it now
        self.call_on_all(visits, catalog)
    }

    /// Makes one move in a game of 祖安. One for each check is about as fast as a person plays.
    fn play_in_zaun(&mut self, game: &Value) -> Result<(), String> {
        if !self.config().towns || !self.quiet_for(WORD_TIME) {
            return Ok(());
        }
        let moves = zaun::moves(game, &game["catalog"]);
        let next = moves.iter().find(|next| !self.is_refused(&next.body.to_string()));
        next.map_or(Ok(()), |next| self.play(next))
    }

    fn play(&mut self, next: &Request) -> Result<(), String> {
        let reply = self.act_quietly(&next.name, next.body.clone())?;
        let wait = if reply.is_some() { ERRAND_WAIT } else { DAY };
        self.refused.insert(next.body.to_string(), Instant::now() + wait);
        // Most tries only bring the next one closer, and the game says nothing.
        if let Some(reply) = reply.filter(|reply| !menu::text(&reply["msg"]).is_empty()) {
            self.log(&format!("{}：{}", next.name, message(&reply)));
        }
        Ok(())
    }

    /// Takes an errand, picks up what lies about in the town for it, and tells that it is done. Returns whether the game
    /// agreed to all of it.
    fn do_errand(&mut self, errand: &Errand, things: Vec<Thing>, catalog: &Value) -> Result<bool, String> {
        let person = errand.town.name(catalog, errand.who);
        let name = format!("镇民委托（{person}）");
        if !errand.is_taken() && self.act_quietly(&name, errand.town.act("folk_take", errand.who))?.is_none() {
            return Ok(false);
        }
        if !things.is_empty() {
            lock(&self.state).status = format!("正在镇上帮 {person} 找东西…");
            let mut stroll = Stroll::new(errand.town);
            let found = self.pick_up(&mut stroll, &name, errand, things);
            let _ = self.api_within(ISLAND_PATIENCE, "/presence", Some(stroll.leave()));
            lock(&self.state).status = "检查中…".into();
            if !found? {
                return Ok(false);
            }
        }
        self.send(&menu::act(name, errand.town.act("folk_done", errand.who)))
    }

    /// Walks from one thing to the next. The game only lets the farm have what the figure stands beside.
    fn pick_up(&mut self, stroll: &mut Stroll, name: &str, errand: &Errand, mut things: Vec<Thing>) -> Result<bool, String> {
        // Each answer tells the time of the game a little differently, which must not make the figure faster.
        let (time, began) = (self.game_time(), Instant::now());
        let clock = || time + began.elapsed().as_secs_f64();
        while !things.is_empty() {
            let (number, _) = stroll.go(clock(), &things).ok_or_else(|| format!("{name}：走不到要找的东西那里"))?;
            loop {
                let now = clock();
                let reply = self.api_within(ISLAND_PATIENCE, "/presence", Some(stroll.report(now)))?;
                stroll.told(&reply);
                if now >= stroll.arrives() {
                    break;
                }
                std::thread::sleep(Duration::from_secs_f64((stroll.next_report(now) - clock()).max(0.0)));
            }
            let mut find = errand.town.act("folk_find", errand.who);
            find["i"] = json!(number);
            if self.act_quietly(name, find)?.is_none() {
                return Ok(false);
            }
            things.retain(|thing| thing.0 != number);
        }
        Ok(true)
    }

    /// Goes from one to the next, which gets one entry in the log.
    fn call_on_all(&mut self, visits: Vec<Visit>, catalog: &Value) -> Result<(), String> {
        let mut tale = Tale::default();
        let result = visits.iter().try_for_each(|visit| self.call_on(visit, catalog, &mut tale));
        if let Some(summary) = tale.summary() {
            self.log(&format!("镇民：{summary}"));
        }
        result
    }

    /// Talks to somebody and gives them something. `tale` keeps what came of it.
    fn call_on(&mut self, visit: &Visit, catalog: &Value, tale: &mut Tale) -> Result<(), String> {
        let key = format!("{WORD}{}", visit.who);
        if self.is_refused(&key) || !self.quiet_for(WORD_TIME) {
            return Ok(());
        }
        let name = format!("镇民（{}）", visit.town.name(catalog, visit.who));
        let gift = visit.gift.map(|item| {
            let mut gift = visit.town.act("folk_gift", visit.who);
            gift["item"] = json!(item);
            (Some(self.item_name(item)), gift)
        });
        let word = visit.talk.then(|| (None, visit.town.act("folk_talk", visit.who)));
        let mut wait = ERRAND_WAIT;
        for (item, body) in word.into_iter().chain(gift) {
            let Some(reply) = self.act_quietly(&name, body)? else {
                wait = DAY;
                break;
            };
            tale.add(item, &reply);
        }
        self.refused.insert(key, Instant::now() + wait);
        Ok(())
    }

    /// Looks at a farm that the game picks, and asks its owner to be friends if that is worth it.
    fn stroll(&mut self, game: &Value) -> Result<(), String> {
        let config = self.config();
        if !config.friends || Instant::now() < self.next_stroll || !friends::has_room(&game["friends"]) {
            return Ok(());
        }
        self.next_stroll = Instant::now() + friends::STROLL;
        let found = self.api("/wander", None)?;
        let pid = menu::text(&found["pid"]);
        if pid.is_empty() || friends::is_known(game, &config, pid) {
            return Ok(());
        }
        let seen = self.api(&format!("/visit/{pid}"), None)?;
        if !friends::is_worth_asking(&seen["neighbor"], self.game_time()) {
            return Ok(());
        }
        pause(800, 1500);
        // This comes first, so that nobody is asked twice when the answer of the game gets lost.
        self.keep(|config| config.asked.extend([(pid.to_owned(), now() as i64)]));
        if !self.send(&friends::request("add", &seen["neighbor"]))? {
            self.next_stroll = Instant::now() + friends::REFUSED;
            // Nobody heard of it, so there can be another try.
            self.keep(|config| {
                config.asked.remove(pid);
            });
        }
        Ok(())
    }

    /// Leaves somebody alone after they were answered. What the player says about them also counts when they ask again.
    fn settle(&self, request: &Request, by_player: bool) {
        let pid = menu::text(&request.body["pid"]).to_owned();
        let welcome = ["add", "accept"].contains(&menu::text(&request.body["op"]));
        self.keep(|config| {
            config.asked.insert(pid.clone(), 0);
            if by_player {
                if welcome { config.not_friends.remove(&pid) } else { config.not_friends.insert(pid) };
            }
        });
    }

    /// Changes something in the settings that later starts of the app have to know.
    fn keep(&self, change: impl FnOnce(&mut Config)) {
        let mut shared = lock(&self.state);
        change(&mut shared.config);
        // Without its settings the farm was removed meanwhile, and saving them would bring it back.
        if !config_file(shared.slot).exists() {
            return;
        }
        if let Err(error) = save_config(shared.slot, &shared.config) {
            drop(shared);
            self.log(&format!("设置没有保存：{error}"));
        }
    }

    fn visit(&mut self, pid: &str) -> Result<Value, String> {
        let mut reply = self.api(&format!("/visit/{pid}"), None)?;
        if !is_true(&reply["ok"]) {
            return Err(format!("查看邻居：{}", message(&reply)));
        }
        let time = reply["now"].as_f64().unwrap_or_else(now);
        let farm = reply["neighbor"].take();
        // Plots after these are in the greenhouse, where nobody can steal.
        let outdoors = lock(&self.state).catalog["plots_field"].as_u64().unwrap_or(12) as usize;
        let next = farm["plots"]
            .as_array()
            .into_iter()
            .flatten()
            .take(outdoors)
            .filter_map(|p| free_at(p, time))
            .min_by(f64::total_cmp);
        lock(&self.state).next_free.insert(pid.to_owned(), next);
        let tried_at = self.scans.get(pid).and_then(|scan| scan.tried_at);
        self.scans.insert(pid.to_owned(), Scan { at: Instant::now(), tried_at });
        Ok(farm)
    }

    /// Steals from one plot. For the others the app comes back after the pause that the player wants, like somebody who
    /// walks from plot to plot. Meanwhile it looks after the farm.
    fn steal_from(&mut self, neighbor: &Neighbor, farm: &Value) -> Result<(), String> {
        if let Some(scan) = self.scans.get_mut(&neighbor.pid) {
            scan.tried_at = Some(Instant::now());
        }
        let time = self.game_time();
        // For a crop that is free since a moment ago, `visit` has planned another visit.
        let free = |plot: &Value| is_true(&plot["steal"]) && free_at(plot, time).is_none();
        let plots = menu::list(&farm["plots"]).enumerate().filter(|(_, plot)| free(plot));
        // Skip crops that were already taken or refused.
        let mut open = plots
            .map(|(index, plot)| (index, plot, format!("{}:{index}:{}", neighbor.pid, plot["planted_at"])))
            .filter(|(_, _, key)| !self.attempted.contains(key) && !self.round.done.contains(key));
        let (next, more) = (open.next(), open.next().is_some());
        let Some((index, plot, key)) = next else {
            self.round = Round::default();
            return Ok(());
        };
        let setting = self.config().steal_pause;
        let wait = steal_pause(setting);
        if time < self.next_steal || !my_turn(&neighbor.pid, setting) {
            self.come_back(&neighbor.pid);
            return Ok(());
        }
        if self.round.pid != neighbor.pid {
            self.round = Round { pid: neighbor.pid.clone(), ..Default::default() };
        }
        self.round.done.insert(key.clone());
        self.attempted.insert(key.clone());
        let reply = self.api("/steal", Some(json!({"pid": neighbor.pid, "plot": index})));
        self.next_steal = self.game_time() + wait;
        let reply = reply?;
        let mut stolen = 0;
        for event in menu::list(&reply["events"]) {
            match event["type"].as_str() {
                Some("steal") => stolen += event["count"].as_i64().unwrap_or(0),
                Some("caught") => {
                    lock(&self.state).bitten += 1;
                    // The crop is still there, so a later round may try again.
                    self.attempted.remove(&key);
                }
                _ => {}
            }
        }
        lock(&self.state).stolen += stolen;
        let mut text = format!("偷菜：{}", message(&reply));
        if stolen > 0 && Theft::read(0, &text).is_none() {
            // The game words it differently now, so the theft would be missing on the page with all thefts.
            let id = plot["crop"].as_str().unwrap_or_default();
            let crop = lock(&self.state).crops.iter().find(|c| c.id == id).map_or(id.to_owned(), |c| c.name.clone());
            text = format!("偷菜：从 {} 家偷了 {stolen} 个{crop}", neighbor.label);
        }
        self.log(&text);
        self.apply(&reply["state"]);
        // Somebody else may have emptied this one plot. After a second refusal there is more wrong.
        self.round.refused += usize::from(!is_true(&reply["ok"]));
        if more && self.round.refused < 2 {
            self.come_back(&neighbor.pid);
        } else {
            self.round = Round::default();
        }
        // The next request can be something else, so it does not follow at once either.
        std::thread::sleep(Duration::from_secs_f64(between(1.5, 3.0).min(wait)));
        Ok(())
    }
}

/// Where a contest is written down step by step, for whoever works on the way of digging. That only happens when somebody has
/// made the folder for it beside the app.
fn trace(folder: &Path, slot: usize, contest: &Value) -> Option<std::fs::File> {
    let name = file_name("treasure", slot, &format!("-{}.txt", menu::number(&contest["start"])));
    std::fs::OpenOptions::new().create(true).append(true).open(folder.join(name)).ok()
}

/// An answer from the island with nothing in it about other players.
fn without_people(mut reply: Value) -> Value {
    if let Some(reply) = reply.as_object_mut() {
        reply.retain(|key, _| ["ok", "error", "msg", "kind", "color", "size", "gain", "dig", "now"].contains(&key.as_str()));
    }
    if let Some(island) = reply["dig"].as_object_mut() {
        island.remove("top");
    }
    reply
}

/// How long to wait before a refused request is sent again. An order that is larger than the rest of the daily limit has to
/// wait for the next day, in case the game does not let the last one go over it.
fn refused_wait(job: &Request, game: &Value) -> Duration {
    if job.route == "/friend" {
        return DAY; // The other one may have as many friends as the game allows
    }
    let me = &game["me"];
    let order = menu::list(&me["orders"]).find(|o| job.body["action"] == "deliver" && o["slot"] == job.body["slot"]);
    let over = order.is_some_and(|o| menu::number(&o["value"]) > menu::number(&me["day_value_left"]));
    let day = game["day_end"].as_f64().zip(game["now"].as_f64()).map_or(0.0, |(end, now)| (end - now).max(0.0));
    if over { REFUSED_WAIT.max(Duration::from_secs_f64(day)) } else { REFUSED_WAIT }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use crate::mine::tests::Shaft;
    use crate::treasure::tests::Host;
    use std::io::{BufRead, BufReader, Read};

    #[test]
    fn remembers_the_log_of_this_farm() {
        let file = std::env::temp_dir().join(format!("farm-helper-log-{}.log", std::process::id()));
        let removed = format!("2 {REMOVED}");
        let lines = [
            "1 偷菜：从 甲 家偷了 1 个小麦", "1 开地：开了第 9 块地（835 金币）", "1 卖出：卖了 12 样东西，得 12 金币", &removed,
            "3 开地：开了第 7 块地（235 金币）", "4 偷菜：从 乙 家偷了 2 个南瓜；升到 9 级，奖励 63 金币", "5 出错：甲|乙 丙",
        ];
        std::fs::write(&file, lines.join("\n")).unwrap();
        let (latest, thefts, costs, incomes) = remember(&file);
        assert_eq!(latest, ["5|出错：甲|乙 丙", "4|偷菜：从 乙 家偷了 2 个南瓜；升到 9 级，奖励 63 金币", "3|开地：开了第 7 块地（235 金币）"], "without the farm that had the file before");
        assert_eq!(thefts.iter().map(|t| t.from.as_str()).collect::<Vec<_>>(), ["乙"]);
        assert_eq!(costs.iter().map(|c| c.gold).collect::<Vec<_>>(), [235]);
        assert_eq!(incomes.iter().map(|i| i.gold).collect::<Vec<_>>(), [63]);
        std::fs::write(&file, (0..500).map(|i| format!("{i} 已启动\n")).collect::<String>()).unwrap();
        let (latest, ..) = remember(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!((latest.len(), latest[0].as_str()), (KEPT_ENTRIES, "499|已启动"));
        assert!(remember(&file).0.is_empty(), "a new farm has no log yet");
    }

    #[test]
    fn an_order_beyond_the_daily_limit_is_not_repeated_until_the_next_day() {
        let me = json!({"day_value_left": 40, "orders": [{"slot": 0, "value": 41}, {"slot": 1, "value": 40}]});
        let wait = |action: &str, slot: i64, end: f64| {
            let job = Request { name: String::new(), route: "/act", body: json!({"action": action, "slot": slot}) };
            refused_wait(&job, &json!({"now": 1000.0, "day_end": end, "me": me})).as_secs()
        };
        assert_eq!(wait("deliver", 0, 19_000.0), 18_000);
        assert_eq!(wait("deliver", 1, 19_000.0), 600, "it fits, so the game had another reason");
        assert_eq!(wait("deliver_daily", 0, 19_000.0), 600);
        assert_eq!(wait("deliver", 0, 1200.0), 600, "never sooner than others");
    }

    #[test]
    fn a_person_who_cannot_be_a_friend_now_is_not_answered_again_all_day() {
        let accept = friends::request("accept", &json!({"pid": "fox", "name": "fox"}));
        assert_eq!(refused_wait(&accept, &json!({"me": {}})), Duration::from_secs(24 * 60 * 60));
    }

    #[test]
    fn plans_the_next_theft_shortly_after_a_crop_is_free() {
        let delays: Vec<f64> = (0..500).map(|i| steal_delay(0, "a", 1000.0 + i as f64)).collect();
        assert!(delays.iter().all(|d| STEAL_DELAY.contains(d)));
        assert!(delays.iter().any(|d| *d < 1.3) && delays.iter().any(|d| *d > 3.2), "spread over the whole range");
        let together = |(i, delay): &(usize, &f64)| (steal_delay(1, "a", 1000.0 + *i as f64) - **delay).abs() < 0.2;
        assert!(delays.iter().enumerate().filter(together).count() < 125, "another farm of the player comes at another moment");

        let state = State::default();
        let mut bot = Bot::new(state.clone()).unwrap();
        for (pid, free) in [("friend", Some(1000.0)), ("late", Some(3000.0)), ("early", Some(2000.0)), ("none", None)] {
            let mut shared = lock(&state);
            shared.neighbors.push(Neighbor { pid: pid.into(), ..Default::default() });
            shared.next_free.insert(pid.into(), free);
        }
        lock(&state).config.never_steal.insert("friend".into());
        lock(&state).config.steal = true;
        let (neighbor, at) = bot.next_theft().unwrap();
        assert_eq!(neighbor.pid, "early");
        assert_eq!(at, 2000.0 + steal_delay(0, "early", 2000.0));
        bot.paused_until = Some(Instant::now() + SLOW_DOWN);
        assert!(bot.next_theft().is_none(), "waits when the game asked for a break");
        bot.paused_until = None;
        bot.in_contest = true;
        assert!(bot.next_theft().is_none(), "steals nothing while it fishes in a contest");
        bot.in_contest = false;
        assert!(bot.next_theft().is_some());
        lock(&state).config.steal = false;
        assert!(bot.next_theft().is_none());
    }

    /// Stands in for the game. It answers each request with what `answer` returns for its route and body.
    fn game(answer: impl Fn(&str, &Value) -> Value + Send + 'static) -> String {
        web_server(move |route, body| (200, answer(route, body).to_string()))
    }

    /// The same for a game that is not always there. This also tells the status of each answer.
    fn web_server(answer: impl Fn(&str, &Value) -> (u16, String) + Send + 'static) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = BufReader::new(stream.unwrap());
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") && stream.read_line(&mut head).unwrap() > 0 {}
                let size = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length: ")?.parse().ok());
                let mut body = vec![0; size.unwrap_or(0)];
                stream.read_exact(&mut body).unwrap();
                let route = head.split(' ').nth(1).unwrap().strip_prefix("/api/farm/test").unwrap();
                let (status, reply) = answer(route, &serde_json::from_slice(&body).unwrap_or_default());
                let head = format!("HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len());
                stream.get_mut().write_all((head + &reply).as_bytes()).unwrap();
            }
        });
        format!("http://{address}")
    }

    #[test]
    fn tells_what_a_dive_really_brought() {
        let shared: State = Arc::new(Mutex::new(Shared { slot: 112, ..Default::default() }));
        lock(&shared).catalog = json!({"items": {"pearl": {"name": "珍珠"}, "shell": {"name": "扇贝壳"}}});
        let bot = Bot::new(shared).unwrap();
        let told = |after: Value, late: bool| {
            let barn = json!({"shell": 20, "kelp": 3});
            dive::outcome(&bot.brought(["pearl", "shell", "kelp"], &barn, &after), late)
        };
        assert_eq!(told(json!({"pearl": 1, "shell": 22, "kelp": 3}), false), "捞到 珍珠 ×1、扇贝壳 ×2");
        assert_eq!(told(json!({"shell": 21, "kelp": 3}), true), "捞到 扇贝壳 ×1，氧气用完了，丢了一半", "the page shows an empty bag then");
        assert_eq!(told(json!({"shell": 20, "kelp": 3}), false), "什么也没捞到");
    }

    /// Plays the game's part for a farm in town, and writes down what it is asked for. The figure cannot be where it did not
    /// walk to. An action that `state` has as `refuse` never works.
    fn town_server(state: Arc<Mutex<Value>>, asked: Arc<Mutex<Vec<String>>>) -> String {
        let seen: Mutex<(Instant, f64, f64, bool)> = Mutex::new((Instant::now(), 6.0, 372.0, true));
        game(move |route, body| {
            let (mut state, mut asked, mut seen) = (state.lock().unwrap(), asked.lock().unwrap(), seen.lock().unwrap());
            if route.is_empty() {
                asked.push("look".into());
                return state.clone();
            }
            if route == "/presence" {
                if body["leave"] == true {
                    asked.push(format!("leave {}", menu::text(&body["at"])));
                    *seen = (Instant::now(), 6.0, 372.0, true);
                    return json!({"ok": true});
                }
                let (x, y) = (body["x"].as_f64().unwrap(), body["y"].as_f64().unwrap());
                let way = (x - seen.1).hypot(y - seen.2);
                if way > 72.0 * seen.0.elapsed().as_secs_f64() + 15.0 {
                    asked.push(format!("jumped {way} px"));
                }
                *seen = (Instant::now(), x, y, is_true(&body["moving"]));
                return json!({"ok": true, "seq": 3, "wseq": 4});
            }
            let (action, who) = (menu::text(&body["action"]), menu::text(&body["who"]));
            let more = [&body["i"], &body["item"], &body["city"]].map(|part| if part.is_null() { String::new() } else { format!(" {part}").replace('"', "") });
            asked.push(format!("{action} {who}{}", more.concat()));
            if state["refuse"] == action {
                return json!({"ok": false, "msg": "走近一点再捡"});
            }
            let folk = &mut state["me"]["folk"];
            let job = &mut folk["jobs"][who];
            let msg = match action {
                "folk_take" => {
                    (job["on"], job["got"]) = (json!(true), json!([]));
                    ""
                }
                "folk_find" => {
                    let thing = menu::list(&job["spots"]).find(|thing| thing[0] == body["i"]).unwrap();
                    let far = (thing[1].as_f64().unwrap() - seen.1).hypot(thing[2].as_f64().unwrap() - seen.2);
                    if far > 22.0 || seen.3 {
                        return json!({"ok": false, "msg": "走近一点再捡"});
                    }
                    job["got"].as_array_mut().unwrap().push(body["i"].clone());
                    ""
                }
                "folk_done" => {
                    job["done"] = json!(true);
                    "拉克丝给了你 95 金币、25 经验"
                }
                "folk_talk" => {
                    folk["talk"].as_array_mut().unwrap().push(json!(who));
                    ""
                }
                _ => {
                    folk["gift"].as_array_mut().unwrap().push(json!(who));
                    "拉克丝送了你肥料 ×3"
                }
            };
            let (add, got) = match action { "folk_talk" => (1, json!([])), "folk_gift" => (3, json!(["肥料 ×3"])), _ => (0, json!([])) };
            json!({"ok": true, "msg": msg, "events": [{"type": "folk", "who": who, "add": add, "got": got}], "state": *state})
        })
    }

    /// A bot at a farm in the town where only one person is today.
    fn bot_in_town(slot: usize, jobs: Value, refuse: &str) -> (Bot, State, Arc<Mutex<Value>>, Arc<Mutex<Vec<String>>>) {
        let mut farm = folk::tests::farm(json!({"pumpkin": 1}), jobs);
        (farm["catalog"], farm["refuse"], farm["now"], farm["day_end"]) = (folk::tests::catalog(), json!(refuse), json!(now()), json!(now() + 18_000.0));
        (farm["me"]["folk"]["today"], farm["me"]["folk"]["host"], farm["me"]["folk"]["dealer"]) = (json!(["lux"]), Value::Null, Value::Null);
        farm["zaun"] = Value::Null;
        let (farm, asked) = (Arc::new(Mutex::new(farm)), Arc::default());
        let server = town_server(Arc::clone(&farm), Arc::clone(&asked));
        let _ = std::fs::remove_file(log_file(slot));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), towns: true, ..Default::default() };
        let shared: State = Arc::new(Mutex::new(Shared { slot, config, ..Default::default() }));
        let bot = Bot { server, ..Bot::new(shared.clone()).unwrap() };
        (bot, shared, farm, asked)
    }

    /// The log of a farm from the first entry on, without the times.
    fn told(shared: &State) -> Vec<String> {
        lock(shared).log.iter().rev().map(|entry| entry.split_once('|').unwrap().1.to_owned()).collect()
    }

    #[test]
    fn walks_through_the_town_for_an_errand_and_visits_everybody_there() {
        let find = json!({"k": "find", "gold": 95, "xp": 25, "spots": [[7, 110, 372], [3, 60, 380]], "on": false, "done": false});
        let (mut bot, shared, farm, asked) = bot_in_town(147, json!({"lux": find}), "");
        let state = farm.lock().unwrap().clone();
        bot.help_in_town(&state, bot.actions).unwrap();
        assert_eq!(*asked.lock().unwrap(), ["folk_take lux", "folk_find lux 3", "folk_find lux 7", "leave town", "folk_done lux", "folk_talk lux", "folk_gift lux pumpkin"]);
        assert_eq!(told(&shared), ["镇民委托（拉克丝）：拉克丝给了你 95 金币、25 经验", "镇民：跟 1 个人说了话，送了 南瓜 ×1，好感 +4，得 肥料 ×3"]);
        let income: Vec<(&str, String, i64)> = lock(&shared).incomes.iter().map(|i| (i.group, i.what.clone(), i.gold)).collect();
        assert_eq!(income, [("城镇", "拉克丝的委托".to_owned(), 95)]);
        // Then there is nothing left to do, so the game is not asked any more.
        let state = farm.lock().unwrap().clone();
        asked.lock().unwrap().clear();
        bot.help_in_town(&state, 0).unwrap();
        assert!(asked.lock().unwrap().is_empty());
        let _ = std::fs::remove_file(log_file(147));
    }

    #[test]
    fn walks_through_the_town_only_while_nothing_else_is_due() {
        let jobs = json!({"lux": {"k": "find", "gold": 95, "spots": [[3, 60, 380]], "on": false, "done": false}, "galio": folk::tests::job("word", 90)});
        let (mut bot, shared, farm, asked) = bot_in_town(148, jobs, "");
        let state = farm.lock().unwrap().clone();
        lock(&shared).neighbors.push(Neighbor { pid: "fox".into(), ..Default::default() });
        lock(&shared).next_free.insert("fox".into(), Some(now() + 30.0));
        bot.help_in_town(&state, bot.actions).unwrap();
        assert_eq!(*asked.lock().unwrap(), ["folk_take galio", "folk_done galio", "folk_talk lux", "folk_gift lux pumpkin"], "the crop is free before the figure would be back");
        let _ = std::fs::remove_file(log_file(148));
    }

    #[test]
    fn leaves_an_errand_that_the_game_refuses() {
        let find = json!({"k": "find", "gold": 95, "spots": [[3, 60, 380]], "on": false, "done": false});
        let (mut bot, shared, farm, asked) = bot_in_town(149, json!({"lux": find}), "folk_find");
        let state = farm.lock().unwrap().clone();
        bot.help_in_town(&state, bot.actions).unwrap();
        assert_eq!(*asked.lock().unwrap(), ["folk_take lux", "folk_find lux 3", "leave town", "folk_talk lux", "folk_gift lux pumpkin"], "the rest goes on");
        assert_eq!(told(&shared)[0], "镇民委托（拉克丝）：走近一点再捡");
        asked.lock().unwrap().clear();
        let state = farm.lock().unwrap().clone();
        bot.help_in_town(&state, bot.actions).unwrap();
        assert!(asked.lock().unwrap().is_empty(), "not again at once");
        let _ = std::fs::remove_file(log_file(149));
    }

    #[test]
    fn does_in_the_towns_what_the_player_presses() {
        let jobs = json!({"lux": folk::tests::job("word", 95), "galio": folk::tests::job("word", 90)});
        let (mut bot, shared, farm, asked) = bot_in_town(151, jobs, "");
        lock(&shared).config.towns = false;
        let press = |bot: &mut Bot, route: &'static str, body: Value| {
            lock(&shared).requests.push_back(Request { name: "按钮".into(), route, body });
            bot.run_requests();
            std::mem::take(&mut *asked.lock().unwrap()).join(", ")
        };
        assert_eq!(press(&mut bot, "/errand", json!({"who": "galio"})), "look, folk_take galio, folk_done galio");
        assert_eq!(press(&mut bot, "/errand", json!({"who": "galio"})), "look", "it is done already");
        let pumpkins = farm.lock().unwrap()["me"]["barn"].take();
        assert_eq!(press(&mut bot, "/folk", json!({})), "look, folk_talk lux");
        farm.lock().unwrap()["me"]["barn"] = pumpkins;
        assert_eq!(press(&mut bot, "/folk", json!({})), "look, folk_gift lux pumpkin", "now there is something to give");
        assert_eq!(press(&mut bot, "/folk", json!({})), "look");
        let told = told(&shared);
        assert_eq!(told[0], "镇民委托（加里奥）：拉克丝给了你 95 金币、25 经验");
        assert_eq!(told[1..], ["按钮：这件现在做不了", "镇民：跟 1 个人说了话，好感 +1", "镇民：送了 南瓜 ×1，好感 +3，得 肥料 ×3", "按钮：今天都走过了"]);
        let _ = std::fs::remove_file(log_file(151));
    }

    /// Plays the game's part for the laboratory and the pumping station, whose pipes are never right.
    fn zaun_server(state: Arc<Mutex<Value>>, asked: Arc<Mutex<Vec<String>>>) -> String {
        const RIGHT: [usize; 4] = [2, 0, 5, 1];
        game(move |_, body| {
            let mut state = state.lock().unwrap();
            asked.lock().unwrap().push(menu::text(&body["action"]).to_owned());
            let lab = &mut state["zaun"]["lab"];
            let mut msg = String::new();
            match menu::text(&body["action"]) {
                "lab_try" => {
                    assert_eq!(body["n"], json!(menu::list(&lab["tries"]).count()));
                    let order: Vec<usize> = menu::list(&body["g"]).map(|kind| kind.as_u64().unwrap() as usize).collect();
                    let (exact, near) = zaun::tests::answer(&order, &RIGHT);
                    lab["tries"].as_array_mut().unwrap().push(json!([order, exact, near]));
                    lab["state"] = json!(if exact == 4 { "won" } else { "play" });
                    if exact == 4 {
                        lab["potion"] = json!(1);
                        msg = "配制成功，拿到 60 金币、银轮 ×4".into();
                    }
                }
                "lab_take" => {
                    lab["potion"] = json!(0);
                    msg = "拿到肥料 ×5".into();
                }
                _ => return json!({"ok": false, "msg": "还没接通"}),
            }
            json!({"ok": true, "msg": msg, "events": [], "state": *state})
        })
    }

    #[test]
    fn makes_one_move_in_the_games_of_zaun_for_each_check() {
        let grid = json!({"w": 2, "h": 2, "k": "LITL", "inn": 0, "outs": [1], "r": [6, 1, 0, 0]});
        let mut farm = folk::tests::farm(json!({}), json!({}));
        (farm["catalog"], farm["now"]) = (zaun::tests::rules(), json!(now()));
        farm["zaun"] = json!({"lab": {"state": "new", "potion": 0, "tries": []}, "pump": {"no": 0, "max": 3, "grid": grid}});
        let (farm, asked): (_, Arc<Mutex<Vec<String>>>) = (Arc::new(Mutex::new(farm)), Arc::default());
        let server = zaun_server(Arc::clone(&farm), Arc::clone(&asked));
        let _ = std::fs::remove_file(log_file(150));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), towns: true, ..Default::default() };
        let shared: State = Arc::new(Mutex::new(Shared { slot: 150, config, ..Default::default() }));
        let mut bot = Bot { server, ..Bot::new(shared.clone()).unwrap() };
        for check in 1..=10 {
            let state = farm.lock().unwrap().clone();
            bot.play_in_zaun(&state).unwrap();
            let count = asked.lock().unwrap().len();
            assert!(count <= check, "{count} moves in {check} checks");
        }
        let asked = asked.lock().unwrap().clone();
        let tries = asked.iter().filter(|action| *action == "lab_try").count();
        assert!((2..=6).contains(&tries), "{asked:?}");
        assert_eq!(asked[tries..], ["lab_take", "pump_done"], "what the game refuses is not sent again");
        assert_eq!(told(&shared), ["炼金实验室：配制成功，拿到 60 金币、银轮 ×4", "炼金实验室：拿到肥料 ×5", "彭斯卡泵站：还没接通"]);
        let income: Vec<(&str, String, i64)> = lock(&shared).incomes.iter().map(|i| (i.group, i.what.clone(), i.gold)).collect();
        assert_eq!(income, [("城镇", "炼金实验室".to_owned(), 60)]);
        // The player can also press a button for the next move.
        lock(&shared).requests.push_back(Request { route: "/play", ..menu::act("炼金实验室", json!({"action": "lab_take", "i": 0})) });
        bot.run_requests();
        assert_eq!(told(&shared).last().unwrap(), "炼金实验室：拿到肥料 ×5");
        let _ = std::fs::remove_file(log_file(150));
    }

    #[test]
    fn does_nothing_again_and_again_when_the_game_does_not_show_it() {
        // The game agrees to everything, but its state stays the same, as if an update had changed how it tells what is done.
        let mut farm = folk::tests::farm(json!({"pumpkin": 3}), json!({"lux": folk::tests::job("word", 95)}));
        farm["catalog"] = folk::tests::catalog();
        for (name, rules) in zaun::tests::rules()["zaun"].as_object().unwrap() {
            farm["catalog"]["zaun"][name] = rules.clone();
        }
        (farm["now"], farm["day_end"]) = (json!(now()), json!(now() + 18_000.0));
        (farm["me"]["folk"]["today"], farm["me"]["folk"]["host"], farm["me"]["folk"]["dealer"]) = (json!(["lux"]), json!(null), json!(null));
        farm["zaun"] = json!({"lab": {"state": "new", "potion": 0, "tries": []}, "pump": {"no": 0, "max": 3, "grid": {"w": 1, "h": 1, "k": "I", "inn": 0, "outs": [0], "r": [1]}}});
        let (asked, answer): (Arc<Mutex<Vec<String>>>, _) = (Arc::default(), json!({"ok": true, "msg": "", "events": [], "state": farm}));
        let server = {
            let asked = Arc::clone(&asked);
            game(move |_, body| {
                asked.lock().unwrap().push(menu::text(&body["action"]).to_owned());
                answer.clone()
            })
        };
        let _ = std::fs::remove_file(log_file(152));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), towns: true, ..Default::default() };
        let shared: State = Arc::new(Mutex::new(Shared { slot: 152, config, ..Default::default() }));
        let mut bot = Bot { server, ..Bot::new(shared).unwrap() };
        for _ in 0..4 {
            bot.help_in_town(&farm, bot.actions).unwrap();
            bot.play_in_zaun(&farm).unwrap();
        }
        assert_eq!(*asked.lock().unwrap(), ["folk_take", "folk_done", "folk_talk", "folk_gift", "lab_try", "pump_done"]);
        let _ = std::fs::remove_file(log_file(152));
    }

    #[test]
    fn writes_down_what_each_purchase_cost() {
        let state = |spent: i64, wants: Value| {
            let me = json!({"plots": [], "stats": {"spent": spent}, "wants": wants});
            json!({"me": me, "catalog": {"items": {"wool": {"name": "羊毛"}}}})
        };
        let farm = state(1000, json!([null]));
        let server = game(move |_, body| match menu::text(&body["action"]) {
            "buy_bench" => json!({"ok": true, "msg": "加工坊多了一个台子，现在能同时做 3 样", "state": state(1500, json!([null]))}),
            "upgrade_perk" => json!({"ok": true, "msg": "沃土升到 5 级（360 金币）", "state": state(1860, json!([null]))}),
            "want" => json!({"ok": true, "msg": "挂出去了：收 2 个羊毛，一个 58 金币（先押 116 金币）",
                "state": state(1976, json!([{"item": "wool", "n": 1, "got": 1, "price": 58}]))}),
            _ => json!({"ok": false, "msg": "金币不够"}),
        });
        let _ = std::fs::remove_file(log_file(98));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), ..Default::default() };
        let shared: State = Arc::new(Mutex::new(Shared { slot: 98, config, ..Default::default() }));
        let mut bot = Bot { server, ..Bot::new(shared.clone()).unwrap() };
        bot.apply(&farm);
        for (name, action) in [("加机器", "buy_bench"), ("开地", "buy_plot"), ("升级", "upgrade_perk"), ("求购（羊毛 ×2，每个 58 金币）", "want")] {
            bot.send(&menu::act(name, json!({"action": action}))).unwrap();
        }
        let costs: Vec<(i64, i64)> = lock(&shared).costs.iter().map(|c| (c.gold, c.deposit)).collect();
        assert_eq!(costs, [(500, 0), (360, 0), (58, 58)], "the first price only shows in the game's own count");
        assert_eq!(lock(&shared).count.spent, 1976);
        assert!(lock(&shared).log.iter().any(|entry| entry.ends_with("|加机器：加工坊多了一个台子，现在能同时做 3 样（花了 500 金币）")));
        let kept = remember(&log_file(98)).2;
        assert_eq!(kept.iter().map(|c| c.gold + c.deposit).sum::<i64>(), 976, "it is still known after a restart");
        let _ = std::fs::remove_file(log_file(98));
    }

    #[test]
    fn turns_marks_into_a_treasure_map_and_digs_it_up_at_once() {
        let me = json!({"level": 9, "plots": [], "stats": {"earned": 1000}, "items": {"rift_mark": 20}, "wild": {"buys": {}}, "dig_x": null});
        let farm = Mutex::new(json!({"ok": true, "me": me, "catalog": {"items": {}, "wild": {"level": 5, "token": "rift_mark", "shop": [{"id": "treasure_map", "cost": 15, "week": 1}]}}}));
        let server = game(move |_, body| {
            let mut farm = farm.lock().unwrap();
            let me = &mut farm["me"];
            let msg = match menu::text(&body["action"]) {
                "wild_shop" => {
                    (me["items"], me["wild"]["buys"]) = (json!({"rift_mark": 5, "treasure_map": 1}), json!({"treasure_map": 1}));
                    "换到藏宝图"
                }
                "map_open" => {
                    (me["items"]["treasure_map"], me["dig_x"]) = (json!(0), json!(0));
                    "红叉标在农场里了"
                }
                "map_dig" => {
                    (me["dig_x"], me["stats"]["earned"]) = (Value::Null, json!(1738));
                    "挖出一箱东西：738 金币、红宝石 ×1、肥料 ×5"
                }
                _ => return farm.clone(),
            };
            json!({"ok": true, "msg": msg, "state": *farm})
        });
        let _ = std::fs::remove_file(log_file(153));
        let config = read_config(&json!({"farm_url": format!("{FARM_PREFIX}test"), "maps": true}).to_string()).unwrap();
        let shared: State = Arc::new(Mutex::new(Shared { slot: 153, config, ..Default::default() }));
        let mut bot = Bot { server, ..Bot::new(shared.clone()).unwrap() };
        let game = bot.api("", None).unwrap();
        bot.apply(&game);
        bot.do_jobs(game, 0).unwrap();
        let _ = std::fs::remove_file(log_file(153));
        let log: Vec<String> = lock(&shared).log.iter().rev().map(|entry| entry.split_once('|').unwrap().1.to_owned()).collect();
        assert_eq!(log, ["徽记换（藏宝图）：换到藏宝图", "藏宝图：红叉标在农场里了", "藏宝图：挖出一箱东西：738 金币、红宝石 ×1、肥料 ×5"]);
        assert_eq!(lock(&shared).incomes.iter().map(|income| (income.group, income.gold)).collect::<Vec<_>>(), [("藏宝图", 738)]);
    }

    #[test]
    fn writes_down_all_that_came_in() {
        // The farm with the gold it earned, the part of it from other players, its level, and what lies on the stall.
        let state = |earned: i64, players: i64, level: i64, scarabs: i64| {
            let stats = json!({"earned": earned, "spent": 10, "stall_gold": players});
            let stall = json!([{"slot": 0, "item": "scarab", "n": scarabs, "price": 100}, null]);
            json!({"me": {"plots": [], "level": level, "stats": stats, "stall": stall}, "catalog": {"items": {"scarab": {"name": "金龟子"}}}})
        };
        let server = game(move |route, body| match (route, menu::text(&body["action"])) {
            ("/want_sell", _) => json!({"ok": true, "msg": "卖给 乙 1 个羊毛，到手 55 金币", "state": state(1270, 211, 8, 4)}),
            (_, "mail_claim") => json!({"ok": true, "msg": "领到了", "state": state(1215, 156, 8, 4)}), // 95 of it for a scarab from the stall
            _ => json!({"ok": true, "msg": "卖了 12 样东西，得 12 金币", "state": state(1282, 211, 8, 4)}),
        });
        let _ = std::fs::remove_file(log_file(89));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), ..Default::default() };
        let shared: State = Arc::new(Mutex::new(Shared { slot: 89, config, ..Default::default() }));
        let mut bot = Bot { server, ..Bot::new(shared.clone()).unwrap() };
        bot.apply(&state(1000, 61, 8, 5)); // Nobody knows when somebody bought from the farm before the app was started
        bot.send(&menu::act("领奖励（信箱）", json!({"action": "mail_claim"}))).unwrap();
        bot.send(&Request { name: "卖给 乙（羊毛 ×1，到手 55 金币）".into(), route: "/want_sell", body: json!({}) }).unwrap();
        bot.send(&menu::act("卖出（小麦）", json!({"action": "sell"}))).unwrap();
        bot.apply(&state(1472, 401, 8, 2));
        let before = lock(&shared).count;
        bot.apply(&state(1688, 496, 9, 1)); // While the app was in the water, somebody bought one more
        bot.log_trip(before, "潜水：捞到 海马 ×1".into(), "，今天还能下水 1 次");
        let before = lock(&shared).count;
        bot.apply(&state(1692, 496, 9, 1));
        bot.log_trip(before, "大鱼：少见 鲤鱼 2.33 kg · 卖了 4 金".into(), "");

        let log: Vec<String> = lock(&shared).log.iter().rev().map(|entry| entry.split_once('|').unwrap().1.to_owned()).collect();
        assert_eq!(log, [
            "领奖励（信箱）：领到了（得 120 金币）",
            "摊位：有人买走了 1 个金龟子，得 95 金币",
            "卖给 乙（羊毛 ×1，到手 55 金币）：卖给 乙 1 个羊毛，到手 55 金币",
            "卖出（小麦）：卖了 12 样东西，得 12 金币",
            "摊位：有人买走了 2 个金龟子，得 190 金币",
            "摊位：有人买走了 1 个金龟子，得 95 金币",
            "潜水：捞到 海马 ×1，任务奖金 58 金币，今天还能下水 1 次；升到 9 级，奖励 63 金币",
            "大鱼：少见 鲤鱼 2.33 kg · 卖了 4 金",
        ]);
        let gold = |incomes: &[Income]| incomes.iter().map(|i| i.gold).collect::<Vec<_>>();
        let known = gold(&lock(&shared).incomes);
        assert_eq!(known, [120, 95, 55, 12, 190, 95, 58, 63, 4]);
        assert_eq!(known.iter().sum::<i64>(), lock(&shared).count.earned - 1000, "the game counted the same");
        assert_eq!(gold(&remember(&log_file(89)).3), known, "it is still known after a restart");
        let _ = std::fs::remove_file(log_file(89));
    }

    const NOT_READY: &str = r#"{"ok": false, "msg": "农场暂时连不上，过一会儿再试"}"#;

    #[test]
    fn an_update_of_the_game_is_no_error() {
        let ((game_is, seen), (asked, requests)) = ((Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))), channel());
        let (state_of_game, notices_read) = (game_is.clone(), seen.clone());
        let server = web_server(move |route, _| {
            if route == "/notice" {
                notices_read.fetch_add(1, SeqCst);
            } else {
                asked.send(()).unwrap();
            }
            match state_of_game.load(SeqCst) {
                0 => (502, "<html>Bad Gateway</html>".into()),
                1 => (200, NOT_READY.into()),
                _ => (200, json!({"me": {"plots": [], "level": 3}, "notice": {"unseen": 0}, "notices": []}).to_string()),
            }
        });
        let _ = std::fs::remove_file(log_file(143));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), ..Default::default() };
        let (news, looks) = News::watched();
        let state: State = Arc::new(Mutex::new(Shared { slot: 143, config, news, ..Default::default() }));
        let bot = Bot { server, ..Bot::new(state.clone()).unwrap() };
        let (wake, woken) = channel();
        let worker = std::thread::spawn(move || bot.run("开始", woken));
        let soon = Duration::from_secs(8);
        // What the window shows after a check, and what the log has by then.
        let after_the_check = || {
            requests.recv_timeout(soon).unwrap();
            let since = Instant::now();
            while lock(&state).status == "检查中…" {
                assert!(since.elapsed() < soon, "the check does not end");
                std::thread::sleep(Duration::from_millis(20));
            }
            while requests.try_recv().is_ok() {}
            let shared = lock(&state);
            (shared.status.clone(), shared.log.iter().rev().map(|entry| entry.split_once('|').unwrap().1.to_owned()).collect::<Vec<_>>())
        };
        let check = |with: usize| {
            game_is.store(with, SeqCst);
            wake.send(()).unwrap();
            after_the_check()
        };
        let calm = "游戏在更新，稍后自动继续";
        assert_eq!(after_the_check(), (calm.into(), vec!["开始".into(), calm.into()]));
        assert_eq!(check(1), (calm.into(), vec!["开始".into(), calm.into()]), "the log tells it once");
        assert_eq!(looks.try_iter().count(), 0);
        assert_eq!(check(2), ("运行中".into(), vec!["开始".into(), calm.into()]));
        assert_eq!((looks.try_iter().count(), seen.load(SeqCst)), (1, 1), "now is the time to look what is new");
        assert_eq!(check(2).0, "运行中");
        assert_eq!((looks.try_iter().count(), seen.load(SeqCst)), (0, 1));
        assert_eq!(check(1).1.len(), 3, "this is another update");
        check(2);
        assert_eq!((looks.try_iter().count(), seen.load(SeqCst)), (1, 2), "it may have come with an announcement");
        drop(wake);
        worker.join().unwrap();
        let _ = std::fs::remove_file(log_file(143));
    }

    #[test]
    fn an_update_of_the_game_puts_no_work_off() {
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot: 144, config, ..Default::default() }));
        let mut bot = Bot { server: web_server(|_, _| (200, NOT_READY.into())), ..Bot::new(state).unwrap() };
        let job = Request { name: "收获".into(), route: "/act", body: json!({"action": "harvest"}) };
        assert_eq!(bot.run_jobs(vec![job], &Value::Null).unwrap_err(), "游戏在更新");
        assert!(bot.refused.is_empty() && entries(&bot).is_empty(), "the next check tries it again");
    }

    #[test]
    fn reads_the_announcements_when_there_may_be_a_new_one() {
        // How many the player has not opened on the farm page, and whether the game shows them now.
        let game_is = Arc::new(Mutex::new((0, true)));
        let (now_is, (seen, asked)) = (game_is.clone(), channel());
        let server = web_server(move |route, _| {
            let (unseen, works) = *now_is.lock().unwrap();
            if route != "/notice" {
                return (200, json!({"me": {"plots": []}, "notice": {"unseen": unseen}}).to_string());
            }
            seen.send(()).unwrap();
            let notice = |id| json!({"id": id, "at": id, "title": format!("公告 {id}"), "text": "内容"});
            let notices: Vec<Value> = (1..=1 + unseen).rev().map(notice).collect();
            if works { (200, json!({"ok": true, "notices": notices}).to_string()) } else { (500, "?".into()) }
        });
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot: 145, config, ..Default::default() }));
        let mut bot = Bot { server, ..Bot::new(state.clone()).unwrap() };
        // How often a check asks for them, how many the app knows then, and how many of these are new.
        let mut check = |unseen: i64, works: bool| {
            *game_is.lock().unwrap() = (unseen, works);
            bot.check().unwrap();
            let news = lock(&state).news.clone();
            let known = news.lock();
            (asked.try_iter().count(), known.notices.len(), known.unread())
        };
        assert_eq!(check(0, true), (1, 1, 0), "the player knows those from before the first start");
        assert_eq!(check(0, true), (0, 1, 0));
        assert_eq!(check(1, false), (1, 1, 0), "it did not work, which is no problem for the farm");
        assert_eq!(check(1, true), (1, 2, 1));
        assert_eq!(check(1, true), (0, 2, 1));
        assert_eq!(check(0, true), (0, 2, 1), "the player opened it on the farm page");
        assert_eq!(check(2, true), (1, 3, 2));
        let _ = std::fs::remove_file(log_file(145));
    }

    #[test]
    fn finishes_its_round_before_it_makes_way_and_goes_on_when_nobody_came() {
        // The game answers slowly, so somebody can ask for a rest in the middle of a round.
        let (seen, requests) = channel();
        let server = game(move |_, _| {
            seen.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(500));
            json!({"me": {"plots": [], "level": 3}})
        });
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot: 88, config, ..Default::default() }));
        let bot = Bot { server, ..Bot::new(state.clone()).unwrap() };
        let (wake, woken) = channel();
        let worker = std::thread::spawn(move || bot.run("已更新到 1.0.1", woken));
        let soon = Duration::from_secs(8);
        requests.recv_timeout(soon).expect("the first round starts at once");
        lock(&state).leaving = true;
        wake.send(()).unwrap();
        assert!(!lock(&state).resting, "the round is not over");
        let since = Instant::now();
        while !lock(&state).resting {
            assert!(since.elapsed() < soon, "it never comes to rest");
            std::thread::sleep(Duration::from_millis(20));
        }
        while requests.try_recv().is_ok() {}
        wake.send(()).unwrap();
        assert!(requests.recv_timeout(Duration::from_millis(700)).is_err(), "nothing starts while it rests");
        lock(&state).leaving = false;
        wake.send(()).unwrap();
        requests.recv_timeout(soon).expect("it goes on at once");
        assert!(!lock(&state).resting);
        assert!(lock(&state).log.iter().any(|entry| entry.ends_with("|已更新到 1.0.1")));
        lock(&state).leaving = true;
        drop(wake); // The window was closed, also while the farm rests
        worker.join().unwrap();
        let _ = std::fs::remove_file(log_file(88));
    }

    #[test]
    fn a_farm_does_not_go_on_when_the_window_wants_it_to_rest_again() {
        let shared = Shared { slot: 65, leaving: true, resting: true, ..Default::default() };
        let state: State = Arc::new(Mutex::new(shared));
        let bot = Bot::new(state.clone()).unwrap();
        // It has read that it may go on. Before it says so, the window asks once more, and sees that all farms rest.
        assert!(!bot.answers(false), "it has to look again, because a new version may have started by now");
        assert!(lock(&state).resting);
        assert!(bot.answers(true) && lock(&state).resting);
        lock(&state).leaving = false;
        assert!(!bot.answers(true) && bot.answers(false) && !lock(&state).resting);
        let _ = std::fs::remove_file(log_file(65));
    }

    /// A bot next to a neighbor whose crops can all be taken. `outcome` is the game's answer to a theft from a plot.
    /// Also returns the thefts that the game sees: when, and from which plot.
    fn thief(slot: usize, plots: u64, pause: [f64; 2], outcome: impl Fn(u64) -> Value + Send + 'static) -> (Bot, Receiver<(Instant, u64)>) {
        let (seen, thefts) = channel();
        let taken = Mutex::new(HashSet::new());
        let pid = format!("a{slot}"); // Other tests run at the same time, and all farms take turns at one neighbor
        let name = pid.clone();
        let server = game(move |route, body| {
            let mut taken = taken.lock().unwrap();
            if route == format!("/visit/{name}") {
                let plot = |i| json!({"crop": "wheat", "planted_at": 1.0, "ready_at": 2.0, "steal": !taken.contains(&i)});
                return json!({"ok": true, "now": now(), "neighbor": {"plots": (0..plots).map(plot).collect::<Vec<_>>()}});
            }
            assert_eq!((route, &body["pid"]), ("/steal", &json!(name)));
            let plot = body["plot"].as_u64().unwrap();
            seen.send((Instant::now(), plot)).unwrap();
            let reply = outcome(plot);
            if reply["events"][0]["type"] == "steal" {
                taken.insert(plot);
            }
            reply
        });
        let _ = std::fs::remove_file(log_file(slot));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), steal: true, steal_pause: pause, ..Default::default() };
        let next_free = [(pid.clone(), Some(now() - 60.0))].into();
        let neighbors = vec![Neighbor { pid, stealable: plots as i64, ..Default::default() }];
        let state = Arc::new(Mutex::new(Shared { slot, config, neighbors, next_free, ..Default::default() }));
        (Bot { server, ..Bot::new(state).unwrap() }, thefts)
    }

    /// Waits for each theft like `run` does, until no more is planned.
    fn steal_all(bot: &mut Bot) {
        while let Some((_, at)) = bot.next_theft() {
            std::thread::sleep(Duration::from_secs_f64((at - bot.game_time()).max(0.0)));
            bot.steal_on_time();
        }
    }

    fn stole(_: u64) -> Value {
        json!({"ok": true, "msg": "从 甲 家偷了 1 个小麦", "events": [{"type": "steal", "count": 1}]})
    }

    #[test]
    fn waits_between_two_thefts_as_long_as_the_player_wants() {
        let (mut bot, thefts) = thief(90, 4, [1.1, 1.3], stole);
        steal_all(&mut bot);
        let thefts: Vec<(Instant, u64)> = thefts.try_iter().collect();
        assert_eq!(thefts.iter().map(|(_, plot)| *plot).collect::<Vec<_>>(), [0, 1, 2, 3]);
        let pauses: Vec<f64> = thefts.windows(2).map(|pair| (pair[1].0 - pair[0].0).as_secs_f64()).collect();
        assert!(pauses.iter().all(|pause| (1.05..1.6).contains(pause)), "{pauses:?}");
        assert_eq!(lock(&bot.state).stolen, 4);
        let _ = std::fs::remove_file(log_file(90));
    }

    #[test]
    fn two_farms_at_one_neighbor_keep_apart_and_keep_their_pace() {
        let (mut first, thefts) = thief(94, 6, [1.1, 1.3], stole);
        let state = {
            let first = lock(&first.state);
            Shared { slot: 95, config: first.config.clone(), neighbors: first.neighbors.clone(), next_free: first.next_free.clone(), ..Default::default() }
        };
        let mut second = Bot { server: first.server.clone(), ..Bot::new(Arc::new(Mutex::new(state))).unwrap() };
        std::thread::scope(|both| {
            both.spawn(|| steal_all(&mut first));
            both.spawn(|| steal_all(&mut second));
        });
        let thefts: Vec<Instant> = thefts.try_iter().map(|(at, _)| at).collect();
        let pauses: Vec<f64> = thefts.windows(2).map(|pair| (pair[1] - pair[0]).as_secs_f64()).collect();
        assert!(pauses.len() == 5 && pauses.iter().all(|pause| *pause > 0.5), "the neighbor sees one theft at a time: {pauses:?}");
        assert!(pauses.iter().sum::<f64>() < 4.5, "together they are twice as quick as one: {pauses:?}");
        let stolen = [&first, &second].map(|bot| lock(&bot.state).stolen);
        assert!(stolen.iter().all(|count| *count > 0), "both have their turn: {stolen:?}");
        for slot in [94, 95] {
            let _ = std::fs::remove_file(log_file(slot));
        }
    }

    #[test]
    fn a_farm_with_a_long_pause_does_not_slow_down_the_other_one() {
        let (mut slow, _seen) = thief(96, 3, [40.0, 60.0], stole);
        let (mut quick, _) = thief(97, 3, [1.0, 2.0], stole);
        for state in [&slow.state, &quick.state] {
            let mut state = lock(state);
            state.neighbors[0].pid = "a96".into();
            state.next_free = [("a96".to_owned(), Some(now() - 60.0))].into();
        }
        quick.server = slow.server.clone();
        let wait = |bot: &Bot| bot.next_theft().unwrap().1 - bot.game_time();
        slow.steal_on_time();
        assert!(wait(&quick) <= 2.0, "as long as its own pause at most: {}", wait(&quick));
        std::thread::sleep(Duration::from_secs_f64(wait(&quick).max(0.0)));
        quick.steal_on_time();
        assert!(lock(&quick.state).stolen > 0);
        assert!(wait(&slow) > 30.0, "the other one keeps to its own pause");
        for slot in [96, 97] {
            let _ = std::fs::remove_file(log_file(slot));
        }
    }

    #[test]
    fn looks_after_the_farm_between_two_thefts() {
        let (mut bot, thefts) = thief(91, 3, [40.0, 60.0], stole);
        for done in 1..=3 {
            let start = Instant::now();
            bot.steal_on_time();
            assert!(start.elapsed() < Duration::from_secs(5), "the farm has its turn now");
            assert_eq!(thefts.try_iter().count(), 1, "one plot at a time");
            if done < 3 {
                let wait = bot.next_theft().expect("there is more to take").1 - bot.game_time();
                assert!((35.0..=60.0).contains(&wait), "{wait}");
                assert!(!bot.quiet_for(75.0), "no long trip starts meanwhile");
            }
            bot.steal_on_time();
            assert_eq!(thefts.try_iter().count(), 0, "not before the pause is over");
            bot.next_steal = 0.0;
            turns().remove("a91");
        }
        assert!(bot.next_theft().is_none(), "nothing is left");
        let _ = std::fs::remove_file(log_file(91));
    }

    #[test]
    fn a_plot_where_the_dog_bit_waits_for_the_next_round() {
        let bites = Mutex::new(1);
        let (mut bot, thefts) = thief(92, 3, [1.0, 1.0], move |plot| {
            let mut left = bites.lock().unwrap();
            if plot == 0 && *left > 0 {
                *left -= 1;
                return json!({"ok": true, "msg": "被 甲 家的看门狗咬住，这次什么都没偷到", "events": [{"type": "caught"}]});
            }
            stole(plot)
        });
        let plots = |thefts: &Receiver<(Instant, u64)>| thefts.try_iter().map(|(_, plot)| plot).collect::<Vec<_>>();
        steal_all(&mut bot);
        assert_eq!(plots(&thefts), [0, 1, 2]);
        let neighbor = lock(&bot.state).neighbors[0].clone();
        let farm = bot.visit(&neighbor.pid).unwrap();
        bot.steal_from(&neighbor, &farm).unwrap();
        assert_eq!(plots(&thefts), [0], "it is still there");
        let _ = std::fs::remove_file(log_file(92));
    }

    #[test]
    fn leaves_a_neighbor_alone_after_the_second_refusal() {
        let (mut bot, thefts) = thief(93, 5, [1.0, 1.0], |_| json!({"ok": false, "msg": "已经被偷过好几回了"}));
        steal_all(&mut bot);
        assert_eq!(thefts.try_iter().count(), 2);
        let _ = std::fs::remove_file(log_file(93));
    }

    #[test]
    fn any_two_numbers_are_a_pause_between_thefts() {
        let all_in = |setting: [f64; 2], range: RangeInclusive<f64>| (0..200).all(|_| range.contains(&steal_pause(setting)));
        assert!(all_in([4.0, 8.0], 4.0..=8.0));
        assert!(all_in([5.0, 5.0], 5.0..=5.0));
        assert!(all_in([9.0, 2.0], 2.0..=9.0), "somebody changed the file");
        assert!(all_in([-3.0, 1e9], STEAL_PAUSE));
        let mut some: Vec<f64> = (0..40).map(|_| (steal_pause([10.0, 20.0]), std::thread::sleep(Duration::from_millis(1))).0).collect();
        some.sort_by(f64::total_cmp);
        assert!(some[39] - some[0] > 4.0, "different each time: {some:?}");
    }

    #[test]
    fn waits_until_the_protection_of_a_ripe_crop_ends() {
        let plot = |ready: f64, steal: bool, why: &str| json!({"crop": "wheat", "ready_at": ready, "steal": steal, "why": why});
        let ripe = "刚熟，主人还在赶来的路上";
        assert_eq!(free_at(&plot(1000.0, false, "还没熟"), 900.0), Some(1000.0 + GUARD), "still growing");
        assert_eq!(free_at(&plot(1000.0, false, ripe), 1500.0), Some(1000.0 + GUARD), "protected");
        assert_eq!(free_at(&plot(1000.0, true, ""), 1000.5 + GUARD), Some(1000.0 + GUARD), "free since half a second");
        assert_eq!(free_at(&plot(1000.0, true, ""), 1010.0 + GUARD), None, "can be taken now");
        assert_eq!(free_at(&plot(1000.0, true, ""), 1100.0), None, "free earlier than usual, so it can be taken now");
        assert_eq!(free_at(&plot(1000.0, false, ripe), 1010.0 + GUARD), Some(1010.0 + GUARD + LOOK_AGAIN), "protected for longer than usual");
        assert_eq!(free_at(&plot(1000.0, false, ripe), 1000.0 + GUARD + WATCH_TIME), None, "the normal checks notice it later");
        assert_eq!(free_at(&plot(1000.0, false, "这一茬你偷过了"), 1010.0 + GUARD), None, "stolen already");
        assert_eq!(free_at(&json!({"crop": null, "ready_at": 1000.0}), 900.0), None, "empty plot");
    }

    /// A game that sends whoever strolls to one farm after the other: the owner, their level, and how many hours ago they
    /// planted. The pal wants to be friends, and the owl has not answered. Also returns everything that is asked of the game.
    fn town(slot: usize, farms: &'static [(&'static str, i64, f64)], friendly: bool) -> (Bot, Receiver<String>) {
        let (told, asked) = channel();
        let open = [vec![json!({"pid": "pal", "name": "阿朋", "level": 4})], vec![json!({"pid": "owl", "name": "阿鸮", "level": 9})]];
        let (strolls, open) = (Mutex::new(0), Mutex::new(open));
        let server = game(move |route, body| {
            let deed = if route == "/friend" { format!("{} {}", menu::text(&body["op"]), menu::text(&body["pid"])) } else { route.to_owned() };
            told.send(deed.clone()).unwrap();
            let mut open = open.lock().unwrap();
            open.iter_mut().for_each(|people| people.retain(|person| person["pid"] != body["pid"]));
            let state = json!({"ok": true, "now": now(), "gold": 0, "neighbors": [], "catalog": {}, "me": {"pid": "me", "level": 5, "plots": []},
                "friends": {"count": 2, "max": 50, "in": open[0], "out": open[1]}});
            if let Some(owner) = route.strip_prefix("/visit/") {
                let (pid, level, hours) = farms.iter().find(|farm| farm.0 == owner).unwrap();
                let plot = json!({"crop": "wheat", "planted_at": now() - hours * 3600.0, "steal": false, "why": "只是来逛逛"});
                return json!({"ok": true, "now": now(), "neighbor": {"pid": pid, "name": pid, "farm_name": "", "level": level, "plots": [plot]}});
            }
            match route {
                "/wander" => {
                    let mut strolls = strolls.lock().unwrap();
                    *strolls += 1;
                    json!({"ok": true, "pid": farms[(*strolls - 1) % farms.len()].0})
                }
                "/friend" => json!({"ok": friendly, "msg": if friendly { "好了" } else { "今天发得太多了" }, "state": state}),
                _ => state,
            }
        });
        for file in [config_file(slot), log_file(slot)] {
            let _ = std::fs::remove_file(file);
        }
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), friends: true, ..Default::default() };
        let state = Arc::new(Mutex::new(Shared { slot, config, ..Default::default() }));
        (Bot { server, ..Bot::new(state).unwrap() }, asked)
    }

    fn some_friends(count: i64) -> Value {
        json!({"me": {"pid": "me"}, "neighbors": [{"pid": "near"}], "friends": {"count": count, "max": 50, "in": [], "out": []}})
    }

    #[test]
    fn asks_strangers_who_still_play_and_nobody_twice() {
        let (mut bot, asked) = town(80, &[("idle", 12, 90.0), ("near", 12, 0.1), ("fox", 12, 0.5), ("fox", 12, 0.5), ("hen", 3, 0.1)], true);
        save_config(80, &bot.config()).unwrap();
        for _ in 0..5 {
            bot.next_stroll = Instant::now();
            bot.stroll(&some_friends(2)).unwrap();
        }
        let asked: Vec<String> = asked.try_iter().collect();
        assert_eq!(asked, ["/wander", "/visit/idle", "/wander", "/wander", "/visit/fox", "add fox", "/wander", "/wander", "/visit/hen"]);
        assert_eq!(load_config(80).unwrap().asked.into_keys().collect::<Vec<_>>(), ["fox"], "still known after a restart");
        assert!(lock(&bot.state).log[0].ends_with("|加好友 fox：好了"), "{:?}", lock(&bot.state).log);
        for file in [config_file(80), log_file(80)] {
            let _ = std::fs::remove_file(file);
        }
    }

    #[test]
    fn looks_for_friends_now_and_then_and_rests_after_a_refusal() {
        let (mut bot, asked) = town(81, &[("hen", 3, 0.1), ("fox", 12, 0.5)], false);
        let mut stroll = |friends: i64| {
            bot.stroll(&some_friends(friends)).unwrap();
            let wait = bot.next_stroll.saturating_duration_since(Instant::now()).as_secs_f64() / 60.0;
            (asked.try_iter().collect::<Vec<_>>(), wait.round(), std::mem::replace(&mut bot.next_stroll, Instant::now()))
        };
        let (deeds, wait, next) = stroll(2);
        assert_eq!((deeds, wait), (vec!["/wander".to_owned(), "/visit/hen".to_owned()], 10.0));
        assert_eq!(stroll(45).0, [""; 0], "there is no place for more");
        let (deeds, wait, _) = stroll(2);
        assert_eq!((deeds.last().map(String::as_str), wait), (Some("add fox"), 60.0));
        bot.next_stroll = next;
        bot.stroll(&some_friends(2)).unwrap();
        assert_eq!(asked.try_iter().count(), 0, "not before its time");
        assert!(bot.config().asked.is_empty(), "nobody heard of it, so there can be another try");
        let _ = std::fs::remove_file(log_file(81));
    }

    #[test]
    fn makes_friends_only_while_the_switch_is_on() {
        let (mut bot, asked) = town(82, &[("fox", 12, 0.5)], true);
        lock(&bot.state).config.friends = false;
        bot.check().unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), [""], "it only looks at its own farm");
        lock(&bot.state).config.friends = true;
        lock(&bot.state).config.asked.insert("owl".into(), 5);
        bot.check().unwrap();
        let deeds: Vec<String> = asked.try_iter().filter(|deed| !deed.is_empty()).collect();
        assert_eq!(deeds, ["accept pal", "cancel owl", "/wander", "/visit/fox", "add fox"]);
        assert!(bot.config().not_friends.is_empty(), "the owl is still welcome");
        let asked = bot.config().asked;
        assert!(asked["fox"] > now() as i64 - 60, "its own request can be taken back later");
        assert_eq!(asked["pal"], 0, "never asked, even after the player ended it on the page");
        let _ = std::fs::remove_file(log_file(82));
    }

    #[test]
    fn remembers_to_whom_the_player_said_no() {
        let (mut bot, _asked) = town(83, &[], true);
        let mut unwanted_after = |op: &str| {
            lock(&bot.state).requests.push_back(friends::request(op, &json!({"pid": "fox", "name": "fox"})));
            bot.run_requests();
            assert_eq!(bot.config().asked.insert("fox".into(), 5), Some(0), "the app neither asks nor takes back anything after {op}");
            bot.config().not_friends.contains("fox")
        };
        assert!(unwanted_after("remove") && !unwanted_after("add"));
        assert!(unwanted_after("cancel") && !unwanted_after("accept"));
        assert!(unwanted_after("decline"));
        let _ = std::fs::remove_file(log_file(83));
    }

    #[test]
    fn a_farm_that_was_removed_is_not_saved_again() {
        let (bot, _) = town(84, &[], true);
        let ask = |pid: &str| bot.keep(|config| config.asked.extend([(pid.to_owned(), 1)]));
        ask("fox");
        assert!(!config_file(84).exists());
        save_config(84, &bot.config()).unwrap();
        ask("owl");
        assert_eq!(load_config(84).unwrap().asked.len(), 2);
        let _ = std::fs::remove_file(config_file(84));
    }

    /// A game with two friends and its author nearby. The hen had a poop today already. Also returns whose farms were looked at
    /// and who got one, and when the day of the game ends.
    fn village(slot: usize, poop: bool) -> (Bot, Receiver<String>, Arc<Mutex<f64>>) {
        let ((told, asked), left, day) = (channel(), Mutex::new(9), Arc::new(Mutex::new(2e9)));
        let end = day.clone();
        let server = game(move |route, body| {
            if let Some(pid) = route.strip_prefix("/visit/") {
                told.send(format!("look {pid}")).unwrap();
                return json!({"ok": true, "now": now(), "neighbor": {"pid": pid, "plots": []}});
            }
            let (new, mut left) = (body["pid"] != "hen", left.lock().unwrap());
            if route == "/poop" {
                let place = |part: &str, most: i64| body[part].as_i64().is_some_and(|at| (100..most).contains(&at));
                told.send(format!("poop {}", if place("x", 260) && place("y", 360) { menu::text(&body["pid"]) } else { "nowhere" })).unwrap();
                *left -= new as i64;
            }
            let near = |pid: &str, author: bool| json!({"pid": pid, "name": pid, "farm_name": "", "friend": true, "author": author});
            let me = json!({"pid": "me", "plots": [], "poop_left": *left});
            let state = json!({"now": now(), "day_end": *end.lock().unwrap(), "me": me, "neighbors": [near("fox", false), near("hen", false), near("author", true)]});
            let msg = if new { "拉了一坨" } else { "今天已经在这家拉过了" };
            if route == "/poop" { json!({"ok": new, "msg": msg, "state": state}) } else { state }
        });
        let _ = std::fs::remove_file(log_file(slot));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), poop, ..Default::default() };
        let state = Arc::new(Mutex::new(Shared { slot, config, ..Default::default() }));
        (Bot { server, ..Bot::new(state).unwrap() }, asked, day)
    }

    #[test]
    fn leaves_one_poop_a_day_at_every_friend() {
        let (mut bot, asked, day) = village(86, true);
        let round = |bot: &mut Bot| {
            bot.check().unwrap();
            asked.try_iter().filter(|deed| deed.starts_with("poop")).collect::<Vec<_>>()
        };
        let mut deeds = round(&mut bot);
        assert_eq!(deeds.len(), 1, "no more than one for each round: {deeds:?}");
        bot.next_poop = Instant::now();
        bot.scans.clear();
        deeds.extend(round(&mut bot));
        deeds.sort();
        assert_eq!(deeds, ["poop fox", "poop hen"]);
        assert_eq!(bot.poops_today().len(), 0, "the hen had one today, so there is no other try");
        assert_eq!(lock(&bot.state).poop_left, 8);

        *day.lock().unwrap() = 3e9;
        assert!(round(&mut bot).is_empty(), "it is too early to look at anybody again");
        assert_eq!(bot.poops_today().len(), 2, "on a new day everybody but the author");
        let first = |bot: &Bot| bot.poops_today()[0].pid.clone();
        let mut next_day = || {
            bot.pooped.0 += 1.0;
            first(&bot)
        };
        assert!((0..60).any(|_| next_day() == "fox"), "they take turns");
        bot.apply(&json!({"me": {"pid": "hen", "plots": [], "poop_left": 8}}));
        assert_eq!(first(&bot), "hen", "another farm of the player comes first");
        let _ = std::fs::remove_file(log_file(86));
    }

    #[test]
    fn the_buttons_leave_a_poop_at_once() {
        let (mut bot, asked, _) = village(87, false);
        bot.check().unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["look fox", "look hen", "look author"], "the switch is off");
        let mut press = |person: Value| {
            lock(&bot.state).requests.push_back(friends::poop(&person));
            bot.run_requests();
            let last = lock(&bot.state).log[0].split_once('|').unwrap().1.to_owned();
            (asked.try_iter().collect::<Vec<_>>().join(", "), last)
        };
        assert_eq!(press(json!({"pid": "hen", "name": "hen"})), ("look hen, poop hen".into(), "拉屎 hen：今天已经在这家拉过了".into()));
        assert_eq!(press(Value::Null), ("look fox, poop fox".into(), "拉屎 fox：拉了一坨".into()), "everybody who did not have one");
        assert_eq!(press(Value::Null), (String::new(), "拉屎：今天没有还能拉的好友".into()));
        let _ = std::fs::remove_file(log_file(87));
    }

    #[test]
    fn looks_again_at_neighbors_it_has_not_seen_for_long() {
        // The clock starts with the computer, so shortly after that there is no such time.
        let ago = |minutes: u64| Instant::now().checked_sub(Duration::from_secs(minutes * 60));
        let (Some(lately), Some(long_ago)) = (ago(7), ago(9)) else { return };
        let (mut bot, asked) = town(85, &[("fox", 12, 0.5), ("hen", 3, 0.1)], true);
        let pids: Vec<String> = ["fox", "hen"].into_iter().map(str::to_owned).chain((2..40).map(|i| format!("a{i}"))).collect();
        let seen = |i: usize| [lately, long_ago].get(i).copied().unwrap_or_else(Instant::now);
        bot.scans = pids.iter().enumerate().map(|(i, pid)| (pid.clone(), Scan { at: seen(i), tried_at: None })).collect();
        lock(&bot.state).neighbors = pids.into_iter().map(|pid| Neighbor { pid, ..Default::default() }).collect();
        bot.watch_neighbors().unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/visit/hen"], "with 40 of them it is the turn of each one every 8 minutes");
        let _ = std::fs::remove_file(log_file(85));
    }

    #[test]
    fn many_neighbors_are_looked_at_less_often_but_in_time() {
        let minutes = |neighbors| scan_interval(neighbors).as_secs() as f64 / 60.0;
        assert_eq!([0, 21, 25].map(minutes), [5.0; 3]);
        assert_eq!(minutes(40), 8.0);
        assert_eq!([60, 90].map(minutes), [12.0; 2], "each crop is seen while it is still protected");
    }

    #[test]
    fn contest_casts_stop_when_the_fish_no_longer_sell() {
        let casts = |contest: Value| contest_casts(&contest);
        assert_eq!(casts(json!({"free_left": 220, "sell_left": 30})), 30);
        assert_eq!(casts(json!({"free_left": 4, "sell_left": 30})), 4);
        assert_eq!(casts(json!({"free_left": 190, "sell_left": 0})), 0, "these only score");
        assert_eq!(casts(json!({"free_left": 9})), 9);
        assert_eq!(casts(json!({})), 0);
    }

    /// A farm with ripe wheat while a fishing contest runs. The game tells what was asked of it.
    fn angler(slot: usize, contest: Value, answer: impl Fn(&str, &Value) -> Value + Send + 'static) -> (Bot, Receiver<String>) {
        let _ = std::fs::remove_file(log_file(slot));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), contest: true, harvest: true, ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot, config, ..Default::default() }));
        let (seen, asked) = channel();
        let server = game(move |route, body| {
            let spots = json!([{"id": "pond", "bait": 3, "level": 1}, {"id": "sea", "bait": 23, "level": 12}]);
            let farm = |plots: Value| {
                let me = json!({"plots": plots, "level": 12, "stats": {"spent": 100}});
                json!({"now": now(), "me": me, "contest": contest, "catalog": {"items": {}, "spots": spots}})
            };
            if route.is_empty() {
                return farm(json!([{"crop": "wheat", "ripe": true}]));
            }
            let leave = if is_true(&body["leave"]) { "leave" } else { "" };
            let what = [menu::text(&body["action"]), menu::text(&body["spot"]), leave, menu::text(&body["sail"]["op"])].join(" ");
            let _ = seen.send(format!("{route} {}", what.trim()).trim().to_owned());
            match menu::text(&body["action"]) {
                "harvest" => json!({"ok": true, "msg": "收了 小麦 ×5", "state": farm(json!([]))}),
                _ => answer(route, body),
            }
        });
        (Bot { server, ..Bot::new(state).unwrap() }, asked)
    }

    #[test]
    fn a_contest_that_refuses_the_farm_does_not_hold_it_up() {
        let start = now().floor() - 60.0;
        let contest = json!({"on": true, "start": start, "end": start + 1200.0, "free_left": 220, "sell_left": 30, "kind": "moon"});
        let (mut bot, asked) = angler(113, contest, |route, _| match route {
            "/presence" => json!({"ok": true, "seq": 1, "wseq": 1}),
            _ => json!({"ok": false, "error": "moon", "msg": "这一场在月亮上钓"}),
        });
        bot.check().unwrap();
        let tries = [["/presence", "/act cast pond"].repeat(5), vec!["/presence leave"]].concat();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), tries, "a refusal may be a matter of seconds");
        assert!(bot.check_again, "the farm has waited for a while");
        for _ in 0..2 {
            bot.check().unwrap();
            assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/act harvest"], "it does not try again in this contest");
            assert!(!bot.in_contest, "so the farm can steal meanwhile");
        }
        assert_eq!(entries(&bot), ["钓鱼大赛：这一场在月亮上钓，这一场不钓了", "收获：收了 小麦 ×5", "收获：收了 小麦 ×5"]);
        let _ = std::fs::remove_file(log_file(113));
    }

    #[test]
    fn a_contest_that_refuses_a_cast_or_two_goes_on() {
        let start = now().floor() - 60.0;
        let contest = move |sell: i64| json!({"on": true, "start": start, "end": start + 1200.0, "free_left": 220, "sell_left": sell, "kind": "lake"});
        let (mut looks, mut casts) = (0, 0);
        let answers = Mutex::new(move |route: &str, body: &Value| match (route, menu::text(&body["action"])) {
            ("/presence", _) => {
                looks += 1;
                json!({"ok": looks > 1, "msg": "大赛还没开始", "seq": 1, "wseq": 1})
            }
            (_, "cast") => {
                casts += 1;
                json!({"ok": matches!(casts, 3 | 7), "msg": "今天的 23 竿钓完了", "cast": {"id": "c", "bite_ms": 10, "window_ms": 30}, "state": {"me": {"plots": []}}})
            }
            _ => json!({"ok": true, "msg": format!("钓到第 {casts} 竿的鱼"), "events": [{"type": "catch"}],
                "state": {"me": {"plots": []}, "contest": contest(i64::from(casts < 7))}}),
        });
        let (mut bot, asked) = angler(119, contest(2), move |route, body| (answers.lock().unwrap())(route, body));
        bot.check().unwrap();
        assert_eq!(entries(&bot), ["钓鱼：钓到第 3 竿的鱼", "钓鱼：钓到第 7 竿的鱼"], "never five times in a row");
        let tries = |count: usize| [["/presence", "/act cast pond"].repeat(count), vec!["/act reel"]].concat();
        let expected = [vec!["/presence"], tries(3), tries(4), vec!["/presence leave"]].concat();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), expected);
        let _ = std::fs::remove_file(log_file(119));
    }

    #[test]
    fn fishes_from_the_shore_in_a_lake_contest() {
        // In front of the gate the lake begins at this height. Nobody can stand within 3 pixels of the water, and more than
        // 62 from the shore begins the middle of the lake, where bait costs more.
        const SHORE: i64 = 431;
        let start = now().floor() - 60.0;
        let contest = move |sell: i64| json!({"on": true, "start": start, "end": start + 1200.0, "free_left": 220, "sell_left": sell, "kind": "lake"});
        let ahead = |x: &Value| (380..=420).contains(&menu::number(x));
        let dry = move |at: &Value| ahead(&at["x"]) && menu::number(&at["y"]) >= SHORE + 3;
        let (mut bot, asked) = angler(118, contest(1), move |route, body| match (route, menu::text(&body["action"])) {
            ("/presence", _) => json!({"ok": is_true(&body["leave"]) || dry(body), "msg": "那里站不了人", "seq": 1, "wseq": 1}),
            (_, "cast") => {
                let shallow = ahead(&body["bx"]) && (3..60).contains(&(SHORE - menu::number(&body["by"])));
                json!({"ok": dry(&body["arena"]) && shallow, "msg": "甩不到那里", "cast": {"id": "c", "bite_ms": 10, "window_ms": 30},
                    "state": {"me": {"plots": [], "stats": {"spent": 103}}}})
            }
            _ => json!({"ok": true, "msg": "钓到普通的鲫鱼（0.43 kg），卖了 5 金币", "events": [{"type": "catch"}],
                "state": {"me": {"plots": []}, "contest": contest(0)}}),
        });
        bot.check().unwrap();
        assert_eq!(entries(&bot), ["钓鱼：钓到普通的鲫鱼（0.43 kg），卖了 5 金币（鱼饵花了 3 金币）"]);
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/presence", "/act cast pond", "/act reel", "/presence leave"]);
        let _ = std::fs::remove_file(log_file(118));
    }

    /// A sea contest that began a minute ago, with this many fish that can still be sold.
    fn at_sea(sell: i64) -> Value {
        let start = now().floor() - 60.0;
        json!({"on": true, "start": start, "end": start + 1200.0, "free_left": 220, "sell_left": sell, "kind": "sea"})
    }

    /// What the arena tells somebody on a boat that has come to rest a while ago, unless `me` or `arrival` say something else.
    fn on_board(phase: &str, way: Value, arrival: f64) -> Value {
        let boat = json!({"id": 0, "cap": "a", "crew": [["a", "甲", 0, 1], ["b", "我", 1, 1]], "leg": [1, 0.0, 0.0, 0.0, 880.0, 260.0, arrival, 1, 0]});
        let me = json!({"boat": 0, "seat": 1, "cap": false, "zone": "deep", "patch": "d1", "stock": 2, "way": way});
        json!({"ok": true, "now": now(), "seq": 1, "wseq": 1, "sail": {"phase": phase, "boats": [boat], "me": me}})
    }

    #[test]
    fn fishes_from_a_boat_in_a_sea_contest() {
        let (mut looks, mut casts, mut left) = (0, 0, 2);
        let answers = Mutex::new(move |route: &str, body: &Value| match (route, menu::text(&body["action"])) {
            ("/presence", _) => {
                looks += 1;
                match looks {
                    1 => on_board("play", json!({"st": "ask", "my": 0}), 0.0),
                    2 => on_board("play", json!({"st": "go"}), now() + 1.0),
                    _ => on_board("play", Value::Null, 0.0),
                }
            }
            (_, "cast") => {
                casts += 1;
                let beside = (menu::number(&body["bx"]) - 880).abs() < 184 && (menu::number(&body["by"]) - 260).abs() < 184;
                assert!(beside && body["arena"]["x"].is_number() && body["bait"] == "", "{body}");
                // The player buys something for 500 gold on the farm page before the last cast.
                let spent = [100, 123, 646][casts - 1];
                match casts {
                    1 => json!({"ok": false, "error": "moving", "msg": "船还在开，停稳了再下竿"}),
                    _ => json!({"ok": true, "cast": {"id": "c", "bite_ms": 10, "window_ms": 30}, "state": {"me": {"plots": [], "stats": {"spent": spent}}}}),
                }
            }
            _ => {
                left -= 1;
                json!({"ok": true, "msg": "钓到普通的带鱼（0.3 kg），卖了 12 金币", "events": [{"type": "catch"}],
                    "state": {"me": {"plots": []}, "contest": at_sea(left)}})
            }
        });
        let (mut bot, asked) = angler(114, at_sea(2), move |route, body| (answers.lock().unwrap())(route, body));
        lock(&bot.state).config.sea_contest = true;
        bot.check().unwrap();
        let asked: Vec<String> = asked.try_iter().collect();
        let one = ["/presence", "/act cast sea", "/act reel"];
        let expected = [vec!["/presence", "/presence vote", "/presence", "/act cast sea"], one.to_vec(), one.to_vec(), vec!["/presence leave"]].concat();
        assert_eq!(asked, expected);
        let fish = "钓鱼：钓到普通的带鱼（0.3 kg），卖了 12 金币（鱼饵花了 23 金币）";
        assert_eq!(entries(&bot), [fish; 2], "a boat on its way is no reason to give up, and only bait counts as bait");
        assert!(bot.check_again, "the farm has waited for a while");
        let _ = std::fs::remove_file(log_file(114));
    }

    #[test]
    fn pays_for_bait_at_sea_only_when_the_player_wants_that() {
        let (mut bot, asked) = angler(117, at_sea(30), |_, _| on_board("play", Value::Null, 0.0));
        bot.check().unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/act harvest"], "the farm goes on as if there was no contest");
        assert!(!bot.in_contest && bot.next_contest().is_none(), "nothing waits for it");
        assert_eq!(lock(&bot.state).contest, "大赛在海上，这一场不去", "the window tells why");
        {
            let config = &mut lock(&bot.state).config;
            (config.contest, config.sea_contest) = (false, true);
        }
        bot.fish_contest(&json!({}), &at_sea(1), Duration::from_millis(100)).unwrap();
        assert_eq!(asked.try_iter().take(2).collect::<Vec<_>>(), ["/presence", "/act cast sea"], "each kind has its own switch");
        let _ = std::fs::remove_file(log_file(117));
    }

    #[test]
    fn small_farms_do_not_pay_for_fish_that_they_cannot_sell() {
        let config = Config { sea_contest: true, ..Default::default() };
        let catalog = json!({"spots": [{"id": "pond", "level": 1}, {"id": "sea", "level": 12}]});
        let goes = |level: i64| joins(&at_sea(30), &json!({"level": level}), &catalog, &config);
        assert!(goes(12), "from this level on the game buys the fish");
        assert!(!goes(11), "below it a cast at sea only scores, and still costs bait");
    }

    #[test]
    fn goes_back_to_the_farm_when_the_sea_monster_comes() {
        let (mut bot, asked) = angler(115, at_sea(30), |_, _| on_board("boss", Value::Null, 0.0));
        lock(&bot.state).config.sea_contest = true;
        bot.check().unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/presence", "/presence leave"]);
        bot.check().unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/act harvest"], "no more fish bite in this contest");
        let _ = std::fs::remove_file(log_file(115));
    }

    #[test]
    fn does_not_wait_forever_for_a_boat() {
        let (mut bot, asked) = angler(116, at_sea(30), |_, _| on_board("play", json!({"st": "hold"}), 0.0));
        lock(&bot.state).config.sea_contest = true;
        bot.fish_contest(&json!({}), &at_sea(30), Duration::from_millis(100)).unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/presence", "/presence", "/presence leave"]);
        bot.check().unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["/act harvest"], "the farm gets its turn");
        assert!((bot.contest_from - now() - BOAT_REST).abs() < 5.0, "it comes back to the contest after a while");
        let _ = std::fs::remove_file(log_file(116));
    }

    /// A farm on the day of a treasure contest. The game tells what was asked of it, and what the window showed then.
    fn digger(slot: usize, treasure: bool, host: Host) -> (Bot, Arc<Mutex<Host>>, Receiver<(String, String, String)>) {
        let _ = std::fs::remove_file(log_file(slot));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), treasure, ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot, config, ..Default::default() }));
        let (host, (seen, asked)) = (Arc::new(Mutex::new(host)), channel());
        let (game_host, shared) = (host.clone(), state.clone());
        let server = game(move |route, body| {
            let mut host = game_host.lock().unwrap();
            let shown = lock(&shared);
            let _ = seen.send((route.to_owned(), shown.status.clone(), shown.contest.clone()));
            drop(shown);
            if route.is_empty() {
                let props = json!([{"id": "ev_dig", "name": "海盗金币"}]);
                let catalog = json!({"dig": host.rules, "items": {}, "supplies": [{"id": "fertilizer", "name": "肥料"}], "event_token": {"dig": "ev_dig"}, "props": props});
                return json!({"now": now(), "me": {"plots": [], "level": 9}, "dig": host.contest, "catalog": catalog});
            }
            host.answer(now(), route, body)
        });
        (Bot { server, ..Bot::new(state).unwrap() }, host, asked)
    }

    fn entries(bot: &Bot) -> Vec<String> {
        lock(&bot.state).log.iter().rev().map(|entry| entry.split_once('|').unwrap().1.to_owned()).collect()
    }

    #[test]
    fn digs_for_the_first_chest_and_for_the_big_one_in_the_treasure_contest_and_does_nothing_else_meanwhile() {
        // Whole seconds as in the game. One in ten others is not the same any more after its way through JSON.
        let start = now().ceil() + 1.0;
        let mut host = Host::new(start, [80.0, 9.0], 0.15, 60, |most, _| most <= 3, 4);
        host.blur = 60.0;
        let (mut bot, host, asked) = digger(70, true, host);
        bot.check().unwrap();
        let (digs, score) = {
            let host = host.lock().unwrap();
            assert_eq!((host.found, host.mine, host.left), (1, 0, true), "one chest is enough");
            (host.digs, host.score)
        };
        assert!(now() < start + 35.0 && lock(&bot.state).contest.is_empty(), "the others still dig");
        assert_eq!(entries(&bot), [format!("挖宝大赛：挖了 {digs} 下，得 {score} 分")]);
        assert!(bot.check_again, "the farm has waited for a while");
        let on_the_island = || {
            let asked: Vec<(String, String, String)> = asked.try_iter().collect();
            assert_eq!(asked[0].0, "");
            assert!(asked[1..].iter().all(|(route, ..)| ["/presence", "/dig"].contains(&route.as_str())), "{asked:?}");
            assert!(asked.iter().skip(2).all(|(_, status, contest)| status == "正在挖宝…" && contest.starts_with("挖宝大赛")), "{asked:?}");
            asked.len() > 1
        };
        assert!(on_the_island());

        // It does its work at home while the others dig on.
        bot.check().unwrap();
        assert!(!on_the_island());
        // And comes back for the big chest of the last minute.
        host.lock().unwrap().big_chest_at(now().ceil() + 1.0);
        host.lock().unwrap().left = false;
        bot.check().unwrap();
        assert!(on_the_island());
        {
            let host = host.lock().unwrap();
            assert_eq!((host.digs, host.mine, host.left), (digs, 3, true), "digs elsewhere, strikes at the big one, home again");
        }
        assert_eq!(entries(&bot)[1..], ["挖宝大赛：大宝箱挖了 3 铲，得 10 分"]);
        assert!(bot.check_again && lock(&bot.state).contest.is_empty());
        // That is all, although the contest still runs.
        bot.check().unwrap();
        assert!(!on_the_island());
        lock(&bot.state).log.pop_front();
        // Some time later the game knows who won.
        let mut result = |me: Value| {
            host.lock().unwrap().contest["last"] = json!({"start": start, "top": [], "me": me});
            bot.check().unwrap();
            bot.check().unwrap();
            let new = entries(&bot).split_off(1);
            assert!(lock(&bot.state).incomes.is_empty(), "it counts when the farm gets it");
            lock(&bot.state).log.drain(..new.len());
            bot.result_due = Some(start);
            new
        };
        assert_eq!(result(json!({"rank": 41, "score": score, "chests": 1, "gold": 0, "coin": 0})), ["挖宝大赛：第 41 名，参与奖 肥料 ×3"], "only once");
        assert_eq!(result(json!({"rank": 38, "score": score + 10, "chests": 1, "gold": 0, "coin": 1})), ["挖宝大赛：第 38 名，参与奖 肥料 ×3，海盗金币 ×1"]);
        assert_eq!(result(json!({"rank": 2, "score": score + 10, "chests": 1, "gold": 800, "coin": 1})), ["挖宝大赛：第 2 名，奖 800 金币，海盗金币 ×1"], "when hardly anybody came");
        let _ = std::fs::remove_file(log_file(70));
    }

    /// A farm with a mine and nothing else to do. The game tells what was asked of it.
    fn miner(slot: usize, shaft: Shaft) -> (Bot, Arc<Mutex<(Shaft, f64)>>, Receiver<String>) {
        let _ = std::fs::remove_file(log_file(slot));
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), mine: true, ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot, config, ..Default::default() }));
        let day_end = now().ceil() + 1000.0;
        let (host, (seen, asked)) = (Arc::new(Mutex::new((shaft, day_end))), channel());
        let game_host = host.clone();
        let pet = Mutex::new("cat".to_owned());
        let server = game(move |_, body| {
            let (shaft, day_end) = &mut *game_host.lock().unwrap();
            let mut pet = pet.lock().unwrap();
            let answer = match body["pet"].as_str() {
                _ if body.is_null() => Ok(json!([])),
                Some(next) => {
                    *pet = next.to_owned();
                    Ok(json!([]))
                }
                None => shaft.answer(body),
            };
            if !body.is_null() {
                let place = body["floor"].as_i64().or(body["cell"].as_i64()).map(|place| format!(" {place}")).unwrap_or_default();
                let _ = seen.send(menu::text(&body["action"]).replace("mine_", "") + &place);
            }
            let names = json!({"amethyst": {"name": "紫水晶"}, "coal": {"name": "煤"}});
            let catalog = json!({"ores": mine::tests::ores(), "items": names, "mine_food": {"bread": 5}});
            let pets = json!([{"id": "cat", "level": 3}, {"id": "gold_mole", "level": 1}]);
            let me = json!({"plots": [], "level": 9, "mine": shaft.mine, "barn": {"bread": 1}, "pet": *pet, "pets": pets});
            let state = json!({"now": now(), "day_end": *day_end, "catalog": catalog, "me": me});
            match answer {
                _ if body.is_null() => state,
                Ok(events) => json!({"ok": true, "msg": "", "state": state, "events": events}),
                Err(why) => json!({"ok": false, "msg": why, "state": state}),
            }
        });
        (Bot { server, ..Bot::new(state).unwrap() }, host, asked)
    }

    #[test]
    fn digs_on_the_best_floors_and_remembers_them_until_the_day_ends() {
        let floors = |shaft: &mut Shaft| {
            shaft.lay(1, &[("stone", 1), ("stone", 1)]);
            shaft.lay(6, &[("gem", 3), ("gem", 3), ("coal", 1)]);
            shaft.lay(7, &[("gem", 3), ("chest", 1), ("stone", 1)]);
        };
        let mut shaft = Shaft::new(3, 2, 8, 1);
        floors(&mut shaft);
        let (mut bot, host, asked) = miner(76, shaft);
        let trip = |bot: &mut Bot| {
            bot.check().unwrap();
            (entries(bot).pop().unwrap(), asked.try_iter().collect::<Vec<_>>().join(", "))
        };
        let first = "enter 1, leave, enter 6, hit 1, hit 0, leave";
        assert_eq!(trip(&mut bot), ("挖矿：挖了第 6 层，得 紫水晶 ×2".into(), first.into()));
        host.lock().unwrap().0.mine["en"] = json!(1);
        assert_eq!(trip(&mut bot).1, "", "it is still tired");
        host.lock().unwrap().0.mine["en"] = json!(3);
        let second = "enter 6, hit 2, down, hit 1, hit 0, leave";
        assert_eq!(trip(&mut bot), ("挖矿：挖了第 6、7 层，得 紫水晶 ×1、煤 ×1、99 金币".into(), second.into()), "it still knows the floors");
        let next_day = || {
            let (shaft, day_end) = &mut *host.lock().unwrap();
            floors(shaft);
            (shaft.mine["en"], shaft.mine["floor"], *day_end) = (json!(2), json!(0), *day_end + 86400.0);
        };
        next_day();
        assert_eq!(trip(&mut bot).1, first, "everything has grown back");

        // When the day ends, the game takes everybody up at once.
        next_day();
        let mut mine = bot.dig_step(json!({"action": "mine_enter", "floor": 6})).unwrap().0;
        bot.floors = [(1, Value::Null), (6, mine.clone())].into();
        next_day();
        bot.dig_floors(&mut mine, &mut BTreeSet::new(), &mut BTreeMap::new()).unwrap_err();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["enter 6", "hit 1"]);
        assert_eq!(trip(&mut bot).1, first, "nothing is wrong with floor 6");
        let _ = std::fs::remove_file(log_file(76));
    }

    #[test]
    fn eats_before_it_digs() {
        let mut shaft = Shaft::new(3, 2, 1, 1);
        shaft.mine["food_max"] = json!(200);
        shaft.lay(1, &[("coal", 1), ("coal", 1), ("coal", 1), ("coal", 1), ("coal", 1), ("coal", 1), ("coal", 1), ("stone", 1)]);
        let (mut bot, _host, asked) = miner(110, shaft);
        lock(&bot.state).config.mine_food = true;
        bot.check().unwrap();
        assert_eq!(entries(&bot), ["挖矿：吃了 1 个面包，挖了第 1 层，得 煤 ×7"]);
        assert_eq!(asked.try_iter().map(|step| step.split(' ').next().unwrap().to_owned()).filter(|step| step != "hit").collect::<Vec<_>>(), ["eat", "enter", "leave"]);
        let _ = std::fs::remove_file(log_file(110));
    }

    #[test]
    fn takes_the_pet_that_finds_more_ore_along() {
        for (slot, pets, steps) in [(154, true, ["use_pet", "enter 1", "hit 1", "hit 0", "leave"].to_vec()), (155, false, ["enter 1", "hit 1", "hit 0", "leave"].to_vec())] {
            let mut shaft = Shaft::new(3, 2, 1, 1);
            shaft.lay(1, &[("gem", 3), ("gem", 3), ("stone", 1)]);
            let (mut bot, _host, asked) = miner(slot, shaft);
            lock(&bot.state).config.pets = pets;
            bot.check().unwrap();
            assert_eq!(asked.try_iter().collect::<Vec<_>>(), steps);
            assert_eq!(lock(&bot.state).pet, if pets { "gold_mole" } else { "cat" });
            let _ = std::fs::remove_file(log_file(slot));
        }
    }

    #[test]
    fn does_not_disturb_the_player_in_the_mine() {
        let mut shaft = Shaft::new(3, 2, 1, 1);
        shaft.lay(1, &[("gem", 3), ("gem", 3), ("stone", 1)]);
        let me = json!({"level": 9, "mine": shaft.mine});
        shaft.answer(&json!({"action": "mine_enter", "floor": 1})).unwrap();
        let inside = json!({"level": 9, "mine": shaft.mine});
        let (mut bot, _host, asked) = miner(111, shaft);
        bot.dig(&me).unwrap();
        assert_eq!(asked.try_iter().count(), 0, "the player went in after the farm was checked");
        bot.dig(&inside).unwrap();
        bot.dig(&inside).unwrap();
        assert_eq!(asked.try_iter().count(), 0, "maybe only thinking");
        // This cannot be told on a computer that was started only now.
        if let Some(long_ago) = Instant::now().checked_sub(ABANDONED) {
            bot.dug.as_mut().unwrap().1 = Some(long_ago);
            bot.dig(&inside).unwrap();
            assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["hit 1", "hit 0", "leave"], "nobody is there any more");
        }
        let _ = std::fs::remove_file(log_file(111));
    }

    #[test]
    fn goes_on_with_a_trip_that_an_update_of_the_game_cut_off() {
        let mut shaft = Shaft::new(3, 6, 1, 1);
        shaft.lay(1, &[("gem", 3), ("gem", 3), ("gem", 3), ("gem", 3), ("stone", 1)]);
        shaft.steps_left = Some(2);
        let (mut bot, host, asked) = miner(146, shaft);
        let next = |bot: &mut Bot, steps_left: Option<usize>| {
            let result = bot.check();
            host.lock().unwrap().0.steps_left = steps_left;
            (result, asked.try_iter().collect::<Vec<_>>())
        };
        let away = || Err("游戏在更新".to_owned());
        assert_eq!(next(&mut bot, Some(1)), (away(), ["enter 1", "hit 3", "hit 2", "leave"].map(str::to_owned).to_vec()));
        assert_eq!(next(&mut bot, None), (away(), ["hit 2", "hit 1", "leave"].map(str::to_owned).to_vec()), "it was not the player who dug there");
        // Now the player goes on by hand on the farm page.
        host.lock().unwrap().0.answer(&json!({"action": "mine_hit", "cell": 0})).unwrap();
        assert_eq!(next(&mut bot, None), (Ok(()), vec![]));
        assert_eq!(next(&mut bot, None), (Ok(()), vec![]));
        assert_eq!(entries(&bot), ["挖矿：挖了第 1 层，得 紫水晶 ×1", "挖矿：挖了第 1 层，得 紫水晶 ×1"]);
        let _ = std::fs::remove_file(log_file(146));
    }

    #[test]
    fn a_floor_that_is_closed_does_not_keep_it_from_digging() {
        let mut shaft = Shaft::new(3, 2, 8, 1);
        shaft.shut = vec![1];
        shaft.lay(6, &[("coal", 1), ("gem", 3), ("gem", 3), ("stone", 1)]);
        let (mut bot, host, asked) = miner(77, shaft);
        assert_eq!(bot.check().unwrap_err(), "挖矿：这一层进不去");
        bot.check().unwrap();
        let steps = ["enter 1", "leave", "enter 6", "hit 2", "hit 1", "leave"];
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), steps, "only one try a day, and it makes sure that nobody stays in the mine");
        assert_eq!(host.lock().unwrap().0.mine["floor"], 0);
        assert_eq!(entries(&bot), ["挖矿：挖了第 6 层，得 紫水晶 ×2"]);
        let _ = std::fs::remove_file(log_file(77));
    }

    #[test]
    fn writes_a_contest_down_only_when_there_is_a_folder_for_it() {
        let (folder, contest) = (home::file("trace-test"), json!({"start": 1_798_171_200.0}));
        let _ = std::fs::remove_dir_all(&folder);
        assert!(trace(&folder, 1, &contest).is_none() && !folder.exists());
        std::fs::create_dir(&folder).unwrap();
        for line in ["first", "second"] {
            writeln!(trace(&folder, 1, &contest).unwrap(), "{line}").unwrap();
        }
        assert_eq!(std::fs::read_to_string(folder.join("treasure-2-1798171200.txt")).unwrap(), "first\nsecond\n");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn writes_nothing_down_about_other_players() {
        let island = json!({"seq": 3, "pits": [[7, "red"]], "me": {"score": 3}, "top": [{"rank": 1, "name": "乙"}]});
        let reply = json!({"ok": true, "people": [{"name": "乙"}], "chat": ["乙"], "world": ["乙"], "someone": "乙", "dig": island});
        let kept = without_people(reply).to_string();
        assert!(!kept.contains('乙') && kept.contains(r#"[7,"red"]"#), "{kept}");
    }

    #[test]
    fn leaves_the_island_when_the_player_has_had_enough_or_a_new_version_waits() {
        let stops: [(usize, fn(&mut Shared)); 2] = [
            (73, |shared| shared.config.treasure = false),
            (74, |shared| shared.leaving = true),
        ];
        std::thread::scope(|threads| {
            for (slot, stop) in stops {
                threads.spawn(move || {
                    let mut host = Host::new(now() - 2.0, [30.0, 60.0], 0.15, 0, |most, _| most <= 3, 4);
                    host.blur = 60.0;
                    let (mut bot, host, _asked) = digger(slot, true, host);
                    let (state, began) = (bot.state.clone(), Instant::now());
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(1500));
                        stop(&mut lock(&state));
                    });
                    bot.check().unwrap();
                    assert!((1.5..6.0).contains(&began.elapsed().as_secs_f64()), "{:?}", began.elapsed());
                    assert!(host.lock().unwrap().left && lock(&bot.state).contest.is_empty());
                    let _ = std::fs::remove_file(log_file(slot));
                });
            }
        });
    }

    #[test]
    fn a_waiting_fish_is_landed_before_a_fishing_contest_but_never_delays_a_treasure_contest() {
        for (contest, wanted) in [("contest", vec!["reel"]), ("dig", vec![])] {
            let _ = std::fs::remove_file(log_file(75));
            let (seen, asked) = channel();
            let server = game(move |route, body| {
                if !route.is_empty() {
                    seen.send(menu::text(&body["action"]).to_owned()).unwrap();
                    return json!({"ok": true, "msg": "钓到鲫鱼"});
                }
                let me = json!({"plots": [], "level": 9, "casts_left": 5, "pending_cast": {"id": "c1"}});
                let mut farm = json!({"now": now(), "me": me, "catalog": {"items": {}}});
                farm[contest] = json!({"on": false, "start": now() + 60.0, "end": now() + 660.0});
                farm
            });
            let config = Config { farm_url: format!("{FARM_PREFIX}test"), fish: true, contest: true, treasure: true, ..Default::default() };
            let state: State = Arc::new(Mutex::new(Shared { slot: 75, config, ..Default::default() }));
            Bot { server, ..Bot::new(state).unwrap() }.check().unwrap();
            assert_eq!(asked.try_iter().collect::<Vec<_>>(), wanted, "{contest}");
            let _ = std::fs::remove_file(log_file(75));
        }
    }

    const SOON: Duration = Duration::from_secs(8);

    /// A farm that fights. The first value is what the game tells about it. Then come the battles that begin, what ends them, and
    /// everything that is sent to the game.
    #[allow(clippy::type_complexity)]
    fn warrior(slot: usize) -> (Bot, Arc<Mutex<Value>>, Receiver<wild::Order>, Sender<Result<wild::Ending, String>>, Receiver<Value>) {
        let _ = std::fs::remove_file(log_file(slot));
        let farm = Arc::new(Mutex::new(json!({
            "day_end": 9e9,
            "me": {"plots": [], "level": 19, "wild": {"cur": null, "diff": 0, "gold": 0, "gold_max": 1435, "mark": 0}},
            "catalog": {"items": {}, "wild": {"level": 5, "mark_day": 30, "heroes": ["garen", "akali"], "diff": [{"name": "青铜"}, {"name": "白银"}]}},
        })));
        let (seen, asked) = channel();
        let told = farm.clone();
        let server = game(move |route, body| {
            let mut farm = told.lock().unwrap();
            farm["now"] = json!(now());
            if route.is_empty() {
                return farm.clone();
            }
            let _ = seen.send(body.clone());
            farm["me"]["wild"]["cur"] = Value::Null;
            json!({"ok": true, "state": *farm})
        });
        let ((began, battles), (tell, told)) = (channel(), channel());
        let (began, told) = (Mutex::new(began), Mutex::new(told));
        let play = move |order: &wild::Order, stop: &AtomicBool| {
            began.lock().unwrap().send(order.clone()).unwrap();
            loop {
                match told.lock().unwrap().recv_timeout(Duration::from_millis(5)) {
                    Ok(ending) => return ending,
                    Err(_) if stop.load(SeqCst) => {
                        std::thread::sleep(Duration::from_millis(300)); // The page has to tell the game first
                        return Ok(wild::Ending { time: 60.0, ..Default::default() });
                    }
                    Err(_) => {}
                }
            }
        };
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), wild: true, ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot, config, ..Default::default() }));
        let fighter = Fighter::with(Arc::new(play));
        (Bot { server, fighter, screen_taken: || false, ..Bot::new(state).unwrap() }, farm, battles, tell, asked)
    }

    /// Checks the farm until its battle is over.
    fn check_until_over(bot: &mut Bot) {
        let since = Instant::now();
        while lock(&bot.state).battle.is_some() {
            assert!(since.elapsed() < SOON, "the battle does not end");
            bot.check().unwrap();
        }
    }

    #[test]
    fn fights_beside_the_farm_and_writes_down_how_it_went() {
        let (mut bot, farm, battles, tell, asked) = warrior(121);
        bot.check().unwrap();
        let order = battles.recv_timeout(SOON).expect("a battle begins");
        assert_eq!((order.url, order.hero, order.level), (format!("{FARM_PREFIX}test"), "阿卡丽".into(), "青铜".into()));
        assert_eq!(lock(&bot.state).battle.as_ref().map(|(battle, _)| battle.clone()), Some("用阿卡丽打青铜".into()));
        farm.lock().unwrap()["me"]["wild"]["cur"] = json!({"id": "w1", "seen": now()});
        bot.check().unwrap();
        assert!(lock(&bot.state).battle.is_some() && entries(&bot).is_empty(), "the farm goes on meanwhile");
        let after = json!({"cur": null, "diff": 1, "gold": 612, "gold_max": 1435, "mark": 10});
        farm.lock().unwrap()["me"]["wild"] = after;
        tell.send(Ok(wild::Ending { won: true, time: 905.0, ..Default::default() })).unwrap();
        check_until_over(&mut bot);
        assert_eq!(entries(&bot), ["峡谷狂潮：用阿卡丽打赢青铜，得 612 金币、10 枚徽记，用时 15 分 5 秒"]);
        assert!(battles.try_recv().is_err(), "it rests before the next one");
        assert!(asked.try_recv().is_err(), "only the page tells the game how it went");
        let _ = std::fs::remove_file(log_file(121));
    }

    #[test]
    fn lets_the_other_heroes_fight_with_the_second_switch() {
        let (mut bot, farm, battles, tell, _asked) = warrior(139);
        lock(&bot.state).config.wild_heroes = true;
        farm.lock().unwrap()["me"]["wild"]["diff"] = json!(2);
        farm.lock().unwrap()["me"]["wild"]["wins"] = json!({"akali": 2});
        bot.check().unwrap();
        let order = battles.recv_timeout(SOON).unwrap();
        assert_eq!((order.hero.as_str(), order.level.as_str()), ("盖伦", "青铜"));
        farm.lock().unwrap()["me"]["wild"]["wins"] = json!({"akali": 2, "garen": 1});
        tell.send(Ok(wild::Ending { won: true, time: 905.0, ..Default::default() })).unwrap();
        check_until_over(&mut bot);
        assert_eq!(entries(&bot), ["峡谷狂潮：用盖伦打赢青铜，今天的奖励已经领满，用时 15 分 5 秒，通关的英雄 2/2"]);
        let _ = std::fs::remove_file(log_file(139));
    }

    #[test]
    fn begins_no_battle_that_would_disturb() {
        let soon = || json!({"on": false, "start": now() + 1200.0, "end": now() + 1800.0});
        let set: [(usize, &dyn Fn(&mut Bot, &mut Value, bool)); 6] = [
            (125, &|bot, _, on| lock(&bot.state).config.wild = !on),
            (126, &|bot, _, on| lock(&bot.state).update_waits = on),
            (127, &|bot, _, on| bot.screen_taken = if on { || true } else { || false }),
            (128, &|bot, farm, on| {
                lock(&bot.state).config.contest = true;
                farm["contest"] = if on { soon() } else { Value::Null };
            }),
            (140, &|_, farm, on| farm["me"]["pending_cast"] = if on { json!({"id": "c1"}) } else { Value::Null }),
            (141, &|_, farm, on| farm["me"]["dive"] = json!({"cur": if on { json!({"deadline": now() + 60.0}) } else { Value::Null }})),
        ];
        for (slot, reason) in set {
            let (mut bot, farm, battles, _tell, _asked) = warrior(slot);
            reason(&mut bot, &mut farm.lock().unwrap(), true);
            bot.check().unwrap();
            assert!(!bot.fighter.is_fighting(), "{slot}");
            reason(&mut bot, &mut farm.lock().unwrap(), false);
            bot.check().unwrap();
            battles.recv_timeout(SOON).expect("nothing is in the way any more");
        }
    }

    #[test]
    fn neither_fishes_nor_dives_while_the_page_is_on_its_way_into_a_battle() {
        let (mut bot, farm, battles, _tell, _) = warrior(142);
        let ((seen, asked), told) = (channel(), farm.clone());
        bot.server = game(move |route, body| {
            seen.send(if route.is_empty() { "look".to_owned() } else { menu::text(&body["action"]).to_owned() }).unwrap();
            if route.is_empty() { told.lock().unwrap().clone() } else { json!({"ok": false, "msg": "不行"}) }
        });
        {
            let config = &mut lock(&bot.state).config;
            (config.fish, config.dive) = (true, true);
        }
        bot.refused.insert("潜水".into(), Instant::now() + REFUSED_WAIT); // No page opens in this test
        {
            let farm = &mut *farm.lock().unwrap();
            farm["me"]["casts_left"] = json!(5);
            farm["me"]["dive"] = json!({"level": 5, "left": 1, "cur": null});
            farm["catalog"]["spots"] = json!([{"id": "pond", "level": 1}]);
        }
        bot.check().unwrap();
        battles.recv_timeout(SOON).unwrap();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["look"]);
        farm.lock().unwrap()["me"]["wild"]["cur"] = json!({"id": "w1", "seen": now()});
        assert_eq!(bot.check().unwrap_err(), "钓鱼：不行");
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["look", "look", "cast"], "it looks once more before a dive");
        let _ = std::fs::remove_file(log_file(142));
    }

    #[test]
    fn begins_no_battle_that_a_contest_would_cut_short() {
        for (slot, minutes, begins) in [(135, 28.0, false), (136, 33.0, true)] {
            let (mut bot, farm, _battles, _tell, _asked) = warrior(slot);
            lock(&bot.state).config.contest = true;
            farm.lock().unwrap()["contest"] = json!({"on": false, "start": now() + 60.0 * minutes, "end": now() + 60.0 * (minutes + 10.0)});
            bot.check().unwrap();
            assert_eq!(bot.fighter.is_fighting(), begins, "{minutes} minutes before a contest");
            let _ = std::fs::remove_file(log_file(slot));
        }
    }

    #[test]
    fn leaves_a_battle_when_the_player_or_a_contest_wants_that() {
        let reasons: [(usize, fn(&mut Shared, &mut Value)); 3] = [
            (129, |shared, _| shared.config.wild = false),
            (130, |shared, farm| {
                shared.config.contest = true;
                farm["contest"] = json!({"on": false, "start": now() + 60.0, "end": now() + 660.0});
            }),
            (131, |shared, farm| {
                shared.config.treasure = true;
                farm["dig"] = json!({"on": false, "start": now() + 80.0, "end": now() + 660.0});
            }),
        ];
        for (slot, reason) in reasons {
            let (mut bot, farm, battles, _tell, _asked) = warrior(slot);
            bot.check().unwrap();
            battles.recv_timeout(SOON).unwrap();
            reason(&mut lock(&bot.state), &mut farm.lock().unwrap());
            check_until_over(&mut bot);
            assert_eq!(entries(&bot).last().unwrap(), "峡谷狂潮：用阿卡丽在青铜坚持了 1 分 0 秒，今天的奖励已经领满", "{slot}");
            let _ = std::fs::remove_file(log_file(slot));
        }
    }

    #[test]
    fn rests_for_a_new_version_only_after_it_has_left_the_battle() {
        let (bot, _farm, battles, _tell, _asked) = warrior(132);
        let state = bot.state.clone();
        let (wake, woken) = channel();
        let worker = std::thread::spawn(move || bot.run("已更新到 1.0.1", woken));
        battles.recv_timeout(SOON).expect("a battle begins");
        lock(&state).leaving = true;
        wake.send(()).unwrap();
        let since = Instant::now();
        while !lock(&state).resting {
            assert!(since.elapsed() < SOON, "it never comes to rest");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(lock(&state).battle.is_none());
        assert!(lock(&state).log.iter().any(|entry| entry.contains("峡谷狂潮：用阿卡丽在青铜坚持了")), "the battle is over and written down");
        drop(wake);
        worker.join().unwrap();
        let _ = std::fs::remove_file(log_file(132));
    }

    #[test]
    fn ends_a_battle_that_everybody_has_left() {
        let (mut bot, farm, battles, _tell, asked) = warrior(133);
        farm.lock().unwrap()["me"]["wild"]["cur"] = json!({"id": "w7", "seen": now() - 60.0});
        bot.check().unwrap();
        assert!(asked.try_recv().is_err() && battles.try_recv().is_err(), "the player may be fighting");
        farm.lock().unwrap()["me"]["wild"]["cur"]["seen"] = json!(now() - 200.0);
        bot.check().unwrap();
        // Like the page, it says nothing about how the battle went. The game counts what it had heard.
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), [json!({"action": "wild_end", "id": "w7", "late": true})]);
        assert_eq!(entries(&bot), ["峡谷狂潮：结算了没打完的一局"]);
        let _ = std::fs::remove_file(log_file(133));
    }

    #[test]
    fn a_battle_that_failed_is_tried_again_later() {
        let (mut bot, _farm, battles, tell, _asked) = warrior(134);
        bot.check().unwrap();
        battles.recv_timeout(SOON).unwrap();
        tell.send(Err("网页停住了".into())).unwrap();
        check_until_over(&mut bot);
        assert_eq!(entries(&bot), ["峡谷狂潮：网页停住了，过会儿再试"]);
        bot.check().unwrap();
        assert!(battles.try_recv().is_err());
        let _ = std::fs::remove_file(log_file(134));
    }

    #[test]
    fn stays_off_the_island_without_the_switch() {
        let host = Host::new(now() - 2.0, [540.0, 60.0], 1.2, 8, |most, _| most <= 3, 4);
        let (mut bot, _host, asked) = digger(71, false, host);
        bot.check().unwrap();
        assert_eq!(asked.try_iter().map(|(route, ..)| route).collect::<Vec<_>>(), [""]);
        assert_eq!(lock(&bot.state).contest, "");
        let _ = std::fs::remove_file(log_file(71));
    }

    #[test]
    fn drops_everything_shortly_before_the_treasure_contest() {
        let (seen, asked) = channel();
        let server = game(move |route, _| {
            seen.send(route.to_owned()).unwrap();
            json!({"ok": true, "msg": "好了", "neighbor": {"plots": []}})
        });
        let config = Config { farm_url: format!("{FARM_PREFIX}test"), treasure: true, ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { slot: 72, config, ..Default::default() }));
        lock(&state).neighbors.push(Neighbor { pid: "a72".into(), ..Default::default() });
        let mut bot = Bot { server, ..Bot::new(state.clone()).unwrap() };
        let jobs = || vec![menu::act("收获", json!({"action": "harvest"}))];
        let start = now() + 10.0;
        bot.treasure = Some([start, start + 540.0, start + 600.0]);
        assert!(bot.called());
        bot.run_jobs(jobs(), &json!({})).unwrap();
        bot.watch_neighbors().unwrap();
        assert!(asked.try_recv().is_err(), "all of it can wait");

        // Later on there is time for short work, but not for a trip.
        bot.treasure = Some([start + 45.0, start + 585.0, start + 645.0]);
        assert!(!bot.called() && bot.quiet_for(20.0) && !bot.quiet_for(TRIP_TIME));
        // The same goes for the big chest, for which the farm comes back. After that it is done.
        let began = start - 500.0;
        bot.hunted = Some((began, false));
        bot.treasure = Some([began, start + 45.0, start + 105.0]);
        assert!(!bot.called() && bot.quiet_for(20.0) && !bot.quiet_for(TRIP_TIME));
        bot.treasure = Some([began, start, start + 60.0]);
        assert!(bot.called());
        bot.hunted = Some((began, true));
        assert!(!bot.called() && bot.quiet_for(TRIP_TIME));
        lock(&state).config.treasure = false;
        bot.treasure = Some([start + 45.0, start + 585.0, start + 645.0]);
        assert!(bot.quiet_for(TRIP_TIME), "it does not take part");
        bot.treasure = Some([start, start + 540.0, start + 600.0]);
        assert!(!bot.called());
        bot.run_jobs(jobs(), &json!({})).unwrap();
        assert_eq!(asked.try_recv().unwrap(), "/act");
        let _ = std::fs::remove_file(log_file(72));
    }

    #[test]
    fn no_new_version_takes_over_when_a_treasure_contest_is_about_to_begin() {
        let config = Config { treasure: true, ..Default::default() };
        let state: State = Arc::new(Mutex::new(Shared { config, ..Default::default() }));
        let mut bot = Bot::new(state.clone()).unwrap();
        let farm = |start: f64| json!({"now": now(), "me": {"plots": []}, "contest": {"on": false}, "dig": {"start": start, "end": start + 600.0}});
        bot.apply(&farm(now() + 300.0));
        assert_eq!(lock(&state).contest, "");
        bot.apply(&farm(now() + 60.0));
        assert_eq!(lock(&state).contest, "挖宝大赛马上开始");
        // Neither does one while the farm waits for the big chest.
        for (left, done, told) in [(300.0, false, ""), (60.0, false, "大宝箱马上出来"), (60.0, true, "")] {
            let start = now().ceil() + left - 540.0;
            bot.hunted = Some((start, done));
            bot.apply(&farm(start));
            assert_eq!(lock(&state).contest, told, "{left} s before it, done: {done}");
        }
        lock(&state).config.treasure = false;
        bot.apply(&farm(now() + 60.0));
        assert_eq!(lock(&state).contest, "");
    }

    #[test]
    fn helps_only_plots_that_need_water_outdoors() {
        let plot = |crop: Value, ripe: bool, help: Value| json!({"crop": crop, "ripe": ripe, "help_w": help, "fert_full": false});
        let mut plots = vec![plot(json!("wheat"), false, Value::Null), plot(json!("wheat"), true, Value::Null), plot(Value::Null, false, Value::Null),
            plot(json!("wheat"), false, json!("somebody")), plot(json!("wheat"), false, Value::Null), plot(json!("wheat"), false, Value::Null)];
        plots[4]["fert_full"] = json!(true);
        assert_eq!(thirsty_plots(&json!({"plots": plots}), 6), [0, 5]);
        assert_eq!(thirsty_plots(&json!({"plots": plots}), 5), [0], "the last plot is in the greenhouse");
        assert!(thirsty_plots(&json!({}), 6).is_empty());
    }

    #[test]
    fn never_steals_from_listed_neighbors() {
        let state = State::default();
        lock(&state).config.never_steal.insert("friend".into());
        let bot = Bot::new(state.clone()).unwrap();
        let neighbor = |pid: &str| Neighbor { pid: pid.into(), stealable: 3, ..Default::default() };
        assert!(!bot.may_steal(&neighbor("friend")));
        assert!(bot.may_steal(&neighbor("other")));
        lock(&state).config.never_steal.clear();
        assert!(bot.may_steal(&neighbor("friend")));
    }

    #[test]
    fn a_dog_is_no_reason_to_pass_a_farm_by() {
        // There was a switch for that. Settings that were saved with it still have it.
        let config = read_config(r#"{"farm_url": "x", "steal": true, "skip_dogs": true}"#).unwrap();
        let bot = Bot::new(Arc::new(Mutex::new(Shared { config, ..Default::default() }))).unwrap();
        assert!(bot.may_steal(&Neighbor { pid: "guarded".into(), dog: true, stealable: 3, ..Default::default() }));
    }

    #[test]
    fn farms_have_their_own_files() {
        assert_eq!(file_name("config", 0, ".json"), "config.json");
        assert_eq!(file_name("config", 1, ".json"), "config-2.json");
        assert_eq!(file_name("farm-helper", 2, ".log"), "farm-helper-3.log");
        let used: Vec<usize> = (0..MAX_FARMS).collect();
        assert_eq!(free_slot(&used), None);
        // Which one is free depends on the files of earlier runs.
        assert!(free_slot(&used[..2]).is_some_and(|slot| slot >= 2));
    }

    #[test]
    fn reads_settings_saved_before_new_options_existed() {
        let config = read_config(r#"{"fish": true, "crop": "tomato"}"#).unwrap();
        assert!(config.fish && !config.land_big_fish && config.never_steal.is_empty());
        assert_eq!(config.steal_pause, [4.0, 8.0]);
        // Who takes part in one contest also does in the one that came later.
        let digs = |settings: &str| read_config(settings).unwrap().treasure;
        assert!(digs(r#"{"contest": true}"#) && !digs(r#"{"contest": false}"#) && !digs("{}"));
        assert!(!digs(r#"{"contest": true, "treasure": false}"#) && digs(r#"{"contest": false, "treasure": true}"#));
        // Up to version 1.8.1 a second switch let the app dig on for the first place.
        let config = read_config(r#"{"treasure": true, "treasure_join": false}"#).unwrap();
        assert!(config.treasure && !serde_json::to_string(&config).unwrap().contains("treasure_join"));
    }
}

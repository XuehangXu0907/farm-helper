//! Friends: whom the app asks to be one, whom it says yes to, and when it gives up waiting for an answer.
//!
//! Crops can be stolen from neighbors and from friends. Everybody on the same server is a neighbor already, so the app
//! looks for friends elsewhere.

use crate::bot::{Config, Neighbor};
use crate::menu::{is_true, list, number, text, Request};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

/// Between two looks at a farm that the game picks.
pub const STROLL: Duration = Duration::from_secs(10 * 60);
/// The break after the game refused a request. It does not tell how many it allows.
pub const REFUSED: Duration = Duration::from_secs(60 * 60);
/// Between two poops that the app leaves by itself, so that they are spread over several rounds.
pub const POOP_PAUSE: Duration = Duration::from_secs(60);
const SPARE: i64 = 5; // Places that stay free for people whom the player adds
const LEAST_LEVEL: i64 = 8; // What grows on farms below that is hardly worth the way
const STILL_PLAYS: f64 = 12.0 * 3600.0; // Who planted nothing for longer than this will hardly answer
const PATIENCE: i64 = 3 * 86_400; // Then a request without an answer makes room for the next one

/// How a person and their farm are called in the window.
pub fn who(person: &Value) -> String {
    let (name, farm) = (text(&person["name"]), text(&person["farm_name"]));
    if farm.is_empty() { name.to_owned() } else { format!("{farm} ({name})") }
}

/// One message to the game about a person.
pub fn request(op: &str, person: &Value) -> Request {
    let what = match op {
        "add" => "加好友",
        "accept" => "同意加好友",
        "decline" => "拒绝加好友",
        "cancel" => "撤回好友申请",
        _ => "删好友",
    };
    Request { name: format!("{what} {}", text(&person["name"])), route: "/friend", body: json!({"op": op, "pid": person["pid"]}) }
}

/// Leaves a poop at one farm, or without a person at every farm that gets one today.
pub fn poop(person: &Value) -> Request {
    let name = format!("拉屎 {}", text(&person["name"]));
    Request { name: name.trim_end().to_owned(), route: "/poop", body: json!({"pid": person["pid"]}) }
}

/// Whose farms get a poop today, as many as the game still allows. The player's own farms come first, because the fertilizer
/// stays with the player. The others take turns from day to day.
pub fn poop_today<'a>(near: &'a [Neighbor], own: &BTreeSet<String>, done: &HashSet<String>, left: i64, day: f64) -> Vec<&'a Neighbor> {
    let turn = |pid: &str| {
        let mut hasher = DefaultHasher::new();
        (pid, day.to_bits()).hash(&mut hasher);
        hasher.finish()
    };
    let mut friends: Vec<&Neighbor> = near.iter().filter(|n| n.friend && !done.contains(&n.pid)).collect();
    friends.sort_by_key(|n| (!own.contains(&n.pid), turn(&n.pid)));
    friends.truncate(left.max(0) as usize);
    friends
}

/// Says yes to everybody who asks, and takes back what the app asked long ago.
pub fn answers(game: &Value, config: &Config) -> Vec<Request> {
    let (friends, now) = (&game["friends"], number(&game["now"]));
    let free = (number(&friends["max"]) - number(&friends["count"])).max(0) as usize;
    let welcome = |person: &&Value| !config.not_friends.contains(text(&person["pid"]));
    let silent = |person: &&Value| config.asked.get(text(&person["pid"])).is_some_and(|&at| at > 0 && now - at > PATIENCE);
    let accept = list(&friends["in"]).filter(welcome).take(free).map(|person| request("accept", person));
    accept.chain(list(&friends["out"]).filter(silent).map(|person| request("cancel", person))).collect()
}

/// Whether the app may ask one more person. All open requests can still be accepted, so they count too.
pub fn has_room(friends: &Value) -> bool {
    number(&friends["count"]) + (list(&friends["out"]).count() as i64) < number(&friends["max"]) - SPARE
}

/// Whether the app has nothing to ask of this person: they are close already, or were asked before.
pub fn is_known(game: &Value, config: &Config, pid: &str) -> bool {
    let people = [&game["neighbors"], &game["friends"]["in"], &game["friends"]["out"]];
    let close = people.into_iter().flat_map(list).chain([&game["me"]]).any(|person| person["pid"] == pid);
    close || config.asked.contains_key(pid) || config.not_friends.contains(pid)
}

/// Whether the owner of this farm still plays and grows something worth stealing.
pub fn is_worth_asking(farm: &Value, time: f64, config: &Config) -> bool {
    let planted = list(&farm["plots"]).filter_map(|plot| plot["planted_at"].as_f64()).fold(0.0, f64::max);
    let guarded = config.steal && config.skip_dogs && is_true(&farm["dog"]);
    number(&farm["level"]) >= LEAST_LEVEL && time - planted < STILL_PLAYS && !guarded
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_000_000.0;

    fn game(count: i64, asking: &[&str], asked: &[&str]) -> Value {
        let people = |pids: &[&str]| pids.iter().map(|pid| json!({"pid": pid, "name": pid, "farm_name": "", "level": 9})).collect::<Vec<_>>();
        json!({"now": NOW, "me": {"pid": "me"}, "neighbors": [{"pid": "near"}],
               "friends": {"count": count, "max": 50, "in": people(asking), "out": people(asked)}})
    }

    fn deeds(requests: &[Request]) -> Vec<String> {
        requests.iter().map(|r| format!("{} {} {}", r.route, text(&r.body["op"]), text(&r.body["pid"]))).collect()
    }

    #[test]
    fn says_yes_to_everybody_who_asks_while_there_is_a_place() {
        let config = Config { not_friends: ["cat".to_owned()].into(), ..Default::default() };
        let yes = |count| deeds(&answers(&game(count, &["ant", "cat", "bee"], &[]), &config));
        assert_eq!(yes(12), ["/friend accept ant", "/friend accept bee"], "the player said no to the cat");
        assert_eq!(yes(49), ["/friend accept ant"]);
        assert!(yes(50).is_empty());
    }

    #[test]
    fn takes_back_only_its_own_requests_that_nobody_answered() {
        let long_ago = NOW as i64 - PATIENCE - 1;
        let asked = [("late", long_ago), ("new", NOW as i64 - PATIENCE + 60), ("answered", long_ago), ("again by the player", 0)];
        let config = Config { asked: asked.map(|(pid, at)| (pid.to_owned(), at)).into(), ..Default::default() };
        let back = answers(&game(12, &[], &["late", "new", "by the player", "again by the player"]), &config);
        assert_eq!(deeds(&back), ["/friend cancel late"]);
    }

    #[test]
    fn leaves_some_places_to_the_player() {
        let room = |count: i64, open: usize| has_room(&game(count, &[], &vec!["ant"; open])["friends"]);
        assert!(room(12, 14) && room(44, 0) && room(30, 14));
        assert!(!room(31, 14) && !room(45, 0), "all open requests may still be accepted");
        assert!(!has_room(&Value::Null), "nothing is known about friends yet");
    }

    #[test]
    fn asks_nobody_who_is_close_or_was_asked_before() {
        let config = Config { asked: [("asked".to_owned(), 5)].into(), not_friends: ["unwanted".to_owned()].into(), ..Default::default() };
        let game = game(3, &["asking"], &["waiting"]);
        for pid in ["me", "near", "asking", "waiting", "asked", "unwanted"] {
            assert!(is_known(&game, &config, pid), "{pid}");
        }
        assert!(!is_known(&game, &config, "stranger"));
    }

    #[test]
    fn asks_only_who_still_plays_and_grows_something_good() {
        let farm = |level: i64, hours: f64, dog: bool| {
            let plot = |hours: f64| json!({"crop": "wheat", "planted_at": NOW - hours * 3600.0});
            json!({"level": level, "dog": dog, "plots": [plot(hours + 30.0), null, plot(hours), {"crop": null}]})
        };
        let config = Config::default();
        assert!(is_worth_asking(&farm(8, 0.5, true), NOW, &config) && is_worth_asking(&farm(20, 11.0, false), NOW, &config));
        assert!(!is_worth_asking(&farm(7, 0.5, false), NOW, &config), "a beginner");
        assert!(!is_worth_asking(&farm(20, 13.0, false), NOW, &config), "gone for half a day");
        assert!(!is_worth_asking(&json!({"level": 20, "plots": []}), NOW, &config), "nothing grows there");
        let careful = Config { skip_dogs: true, ..Default::default() };
        assert!(is_worth_asking(&farm(9, 1.0, false), NOW, &careful));
        assert!(!is_worth_asking(&farm(9, 1.0, true), NOW, &careful), "the app would not steal there");
        assert!(is_worth_asking(&farm(9, 1.0, true), NOW, &Config { steal: false, ..careful }));
    }

    #[test]
    fn every_friend_gets_a_poop_in_turn_and_the_own_farms_first() {
        let near = |pid: &str, friend: bool| Neighbor { pid: pid.to_owned(), friend, ..Default::default() };
        let mut people: Vec<Neighbor> = (0..20).map(|i| near(&format!("a{i}"), true)).collect();
        people.extend([near("stranger", false), near("mine", true)]);
        let own = ["mine", "far away"].map(str::to_owned).into();
        let today = |done: &[String], left: i64, day: f64| -> Vec<String> {
            poop_today(&people, &own, &done.iter().cloned().collect(), left, day).into_iter().map(|n| n.pid.clone()).collect()
        };
        let first = today(&[], 10, 1.0);
        assert_eq!((first.len(), first.first().map(String::as_str)), (10, Some("mine")));
        assert_eq!(today(&[], 99, 1.0).len(), 21, "a stranger gets none");
        assert_eq!(today(&first[..4], 6, 1.0), first[4..], "the others keep their places");
        assert_ne!(today(&[], 10, 2.0), first, "other friends have their turn on the next day");
        assert!(today(&[], 0, 1.0).is_empty());
    }

    #[test]
    fn the_log_tells_what_was_said_to_whom() {
        let person = |farm: &str| json!({"pid": "a", "name": "阿星", "farm_name": farm});
        assert_eq!([who(&person("星光农场")), who(&person(""))], ["星光农场 (阿星)", "阿星"]);
        let names = ["add", "accept", "decline", "cancel", "remove"].map(|op| request(op, &person("星光农场")).name);
        assert_eq!(names, ["加好友 阿星", "同意加好友 阿星", "拒绝加好友 阿星", "撤回好友申请 阿星", "删好友 阿星"]);
    }
}

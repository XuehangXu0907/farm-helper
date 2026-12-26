//! Fishes from a boat in the sea contest.
//!
//! The game puts everybody who comes into the arena on a boat. The captain says where to go, and the boat waits for the
//! lines of all others before it sails. So the app is a passenger who never keeps anybody waiting: it agrees with the
//! captain, casts only while the boat lies still, and hands the helm over when it gets it.

use crate::menu::{is_true, list, number, text};
use serde_json::{json, Value};

/// The places with the best fish, by the names that the game has for them.
const DEEP: [(&str, f64, f64); 3] = [("d0", 290.0, 330.0), ("d1", 880.0, 260.0), ("d2", 1430.0, 220.0)];
const PIER: (f64, f64) = (900.0, 1080.0); // Where the boats start
/// Where the seats are, seen from the middle of the boat.
const SEATS: [(f64, f64); 8] =
    [(-34.0, -9.0), (32.0, -9.0), (-26.0, -20.0), (38.0, -20.0), (-2.0, -9.0), (6.0, -20.0), (-48.0, -9.0), (50.0, -20.0)];

#[derive(Debug, PartialEq)]
pub enum Move {
    /// Where the player stands on board, and where the float goes.
    Cast { stand: (f64, f64), float: (i64, i64) },
    /// An answer or an order for the boat.
    Say(Value),
    Wait,
    /// No more fish bite in this contest.
    Over,
}

/// What to do next, by what the arena tells about the boats at this time.
pub fn next_move(sail: &Value, time: f64) -> Move {
    let (me, phase) = (&sail["me"], text(&sail["phase"]));
    if ["boss", "done"].contains(&phase) {
        return Move::Over; // Everybody pulls the sea monster then
    }
    if !me.is_object() || !["play", "after"].contains(&phase) {
        return Move::Wait;
    }
    let (boat, way) = (&sail["boats"][number(&me["boat"]) as usize], &me["way"]);
    let leg = |i: usize| boat["leg"][i].as_f64();
    if is_true(&me["cap"]) {
        // The next one in line gets the helm when a captain goes away.
        if let Some(other) = list(&boat["crew"]).find(|one| one[0] != boat["cap"] && number(&one[3]) == 1) {
            return Move::Say(json!({"op": "give", "who": other[0]}));
        }
    } else if way["st"] == "ask" && number(&way["my"]) == 0 {
        return Move::Say(json!({"op": "vote", "yes": true}));
    }
    if way.is_object() || leg(6).is_some_and(|arrival| time < arrival) {
        return Move::Wait;
    }
    let place = leg(4).zip(leg(5));
    // The fish elsewhere are worth less than their bait.
    if !["reef", "deep"].contains(&text(&me["zone"])) || number(&me["stock"]) == 0 {
        let (x, y) = place.unwrap_or(PIER);
        let far = |place: &&(&str, f64, f64)| (place.1 - x).hypot(place.2 - y);
        let next = DEEP.iter().filter(|place| me["patch"] != place.0).min_by(|a, b| far(a).total_cmp(&far(b)));
        return match next {
            Some((_, x, y)) if is_true(&me["cap"]) => Move::Say(json!({"op": "sail", "x": *x as i64, "y": *y as i64})),
            _ => Move::Wait, // The captain knows it too
        };
    }
    let Some((x, y)) = place else { return Move::Wait };
    let seat = SEATS[number(&me["seat"]).rem_euclid(8) as usize];
    let side = leg(7).filter(|side| *side != 0.0).unwrap_or(1.0);
    let aside = (time as i64 * 7).rem_euclid(61) - 30;
    Move::Cast { stand: (x + side * seat.0, y + seat.1), float: (x as i64 + aside, y as i64 + 60) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// A boat with three others, one of them away. It came to rest at (640, 565) in the reef some time ago.
    fn boat(change: impl FnOnce(&mut Value)) -> Value {
        let crew = json!([["cap", "甲", 0, 1], ["gone", "乙", 1, 0], ["me", "我", 4, 1], ["here", "丙", 2, 1]]);
        let mut sail = json!({"phase": "play", "boats": [
            {"id": 0, "cap": null, "crew": [], "leg": null},
            {"id": 1, "cap": "cap", "crew": crew, "leg": [3, 900.0, 800.0, 50.0, 640.0, 565.0, 90.0, -1, 0]},
        ], "me": {"boat": 1, "seat": 4, "cap": false, "zone": "reef", "stock": 2, "way": null, "ask": []}});
        change(&mut sail);
        sail
    }

    fn steer(sail: &mut Value, others: bool) {
        (sail["me"]["cap"], sail["boats"][1]["cap"]) = (json!(true), json!("me"));
        for who in [0, 3] {
            sail["boats"][1]["crew"][who][3] = json!(others as i64);
        }
    }

    #[test]
    fn casts_beside_the_boat_while_it_lies_still() {
        let Move::Cast { stand, float } = next_move(&boat(|_| ()), 100.0) else { panic!("the boat lies still") };
        let (dx, dy) = ((float.0 - 640) as f64, (float.1 - 565) as f64);
        assert!(dx.hypot(dy) < 184.0, "the rod does not reach further");
        assert!(dx.abs() > 92.0 || !(-56.0..26.0).contains(&dy), "that is the boat itself: {float:?}");
        assert!((stand.0 - 640.0).abs() < 60.0 && (stand.1 - 565.0).abs() < 30.0, "on board: {stand:?}");
        for (what, sail) in [
            ("on its way", boat(|s| s["boats"][1]["leg"][6] = json!(101.0))),
            ("waits for the last lines", boat(|s| s["me"]["way"] = json!({"st": "hold", "my": 1}))),
            ("sails", boat(|s| s["me"]["way"] = json!({"st": "go"}))),
            ("the others still decide", boat(|s| s["me"]["way"] = json!({"st": "ask", "my": 1}))),
            ("at the pier", boat(|s| s["boats"][1]["leg"] = json!(null))),
            ("not on board yet", boat(|s| s["me"] = json!(null))),
            ("before the start", boat(|s| s["phase"] = json!("wait"))),
            ("the small fish among the weed are not worth their bait", boat(|s| s["me"]["zone"] = json!("weed"))),
            ("hardly any fish out here", boat(|s| s["me"]["zone"] = json!("open"))),
            ("nearly all are caught", boat(|s| s["me"]["stock"] = json!(0))),
        ] {
            assert_eq!(next_move(&sail, 100.0), Move::Wait, "{what}");
        }
    }

    #[test]
    fn agrees_with_the_captain_and_hands_the_helm_over() {
        let asked = boat(|s| s["me"]["way"] = json!({"st": "ask", "my": 0, "zone": "deep"}));
        assert_eq!(next_move(&asked, 100.0), Move::Say(json!({"op": "vote", "yes": true})));
        assert_eq!(next_move(&boat(|s| steer(s, true)), 100.0), Move::Say(json!({"op": "give", "who": "cap"})), "somebody who is there");
    }

    #[test]
    fn takes_the_boat_to_the_fish_when_nobody_else_is_there() {
        let alone = |change: fn(&mut Value)| {
            next_move(&boat(|s| { steer(s, false); change(s) }), 100.0)
        };
        assert!(matches!(alone(|_| ()), Move::Cast { .. }), "there are fish here");
        let pier = |s: &mut Value| (s["me"]["zone"], s["boats"][1]["leg"]) = (json!("open"), json!(null));
        assert_eq!(alone(pier), Move::Say(json!({"op": "sail", "x": 880, "y": 260})), "the deep has the best fish");
        let empty = |s: &mut Value| (s["me"]["stock"], s["me"]["patch"]) = (json!(0), json!("d1"));
        let Move::Say(order) = alone(empty) else { panic!("no fish are left here") };
        assert!(order["op"] == "sail" && order["x"] != 880, "another place: {order}");
    }

    #[test]
    fn is_done_when_the_sea_monster_comes() {
        for phase in ["boss", "done"] {
            assert_eq!(next_move(&boat(|s| s["phase"] = json!(phase)), 100.0), Move::Over);
        }
        assert!(matches!(next_move(&boat(|s| s["phase"] = json!("after")), 100.0), Move::Cast { .. }), "it was caught, and fishing goes on");
    }
}

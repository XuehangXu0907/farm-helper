//! Lands a big fish by playing the real farm page in a hidden Edge window.
//!
//! The page runs the fight and reports the result itself. This module only reads what the page
//! shows and holds or releases the reel key, so a fish can still get away.

use crate::browser::{with_page, Browser};
use std::path::Path;
use std::time::{Duration, Instant};

const LOAD_LIMIT: Duration = Duration::from_secs(45); // For the page to show the fight
const RESULT_LIMIT: Duration = Duration::from_secs(20); // From the end of the fight to its result
const TOTAL_LIMIT: Duration = Duration::from_secs(180);
const MAX_RESENDS: u32 = 5; // Presses of the page's "try again" button after network trouble

// Line tension, from 0 to 1. The line snaps at 1.
const RELEASE_AT: f64 = 0.60;
const REEL_AGAIN_AT: f64 = 0.35;
const RELEASE_ON_WARNING_AT: f64 = 0.45;

/// What the fight panel shows, or the result once it is over.
const CUES: &str = r"(() => {
    const fight = document.querySelector('.fg-fight');
    if (fight) {
        const button = fight.querySelector('.fg-fight-btn');
        const tension = fight.querySelector('.is-ten i')?.style.clipPath.match(/([\d.]+)%/);
        return {
            fight: true,
            offline: !button?.hasAttribute('aria-label'),
            canResend: !!button && !button.hasAttribute('aria-label') && !button.disabled,
            holding: !!button?.classList.contains('is-hold'),
            struggling: fight.classList.contains('is-surge'),
            warning: fight.classList.contains('is-warn'),
            tension: tension ? 1 - tension[1] / 100 : 1,
        };
    }
    const card = document.querySelector('.fg-catch');
    const missed = document.querySelector('.fg-fishbar p');
    const text = card ? [...card.querySelectorAll('.fg-rarity, h2, p')] : missed ? [missed] : [];
    return { fight: false, caught: !!card, result: text.map(e => e.innerText.trim()).join(' ') };
})()";

pub struct Outcome {
    pub caught: bool,
    pub text: String,
}

/// Plays the waiting fight on the farm page at `url`.
///
/// `profile` keeps the browser's data between fights, so the page's own count of protected
/// beginner fights keeps going like it does for any player.
pub fn play(url: &str, profile: &Path) -> Result<Outcome, String> {
    with_page(url, profile, fight)
}

fn should_hold(holding: bool, struggling: bool, warning: bool, tension: f64) -> bool {
    let limit = if holding { RELEASE_AT } else { REEL_AGAIN_AT };
    !struggling && tension < limit && !(warning && tension > RELEASE_ON_WARNING_AT)
}

fn fight(browser: &mut Browser) -> Result<Outcome, String> {
    let started = Instant::now();
    let mut last_seen: Option<Instant> = None;
    let mut resends = 0;
    while started.elapsed() < TOTAL_LIMIT {
        let cues = browser.evaluate(CUES)?;
        let shows = |name: &str| cues[name].as_bool().unwrap_or(false);
        if shows("fight") {
            last_seen = Some(Instant::now());
            if shows("offline") {
                // The fight is over, but the page could not send its result.
                if shows("canResend") {
                    if resends == MAX_RESENDS {
                        return Err("网页连不上游戏".into());
                    }
                    resends += 1;
                    browser.evaluate("document.querySelector('.fg-fight-btn').click()")?;
                }
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            let holding = shows("holding");
            let tension = cues["tension"].as_f64().unwrap_or(1.0);
            let hold = should_hold(holding, shows("struggling"), shows("warning"), tension);
            if hold != holding {
                browser.hold_e(hold)?;
            }
            std::thread::sleep(Duration::from_millis(25));
            continue;
        }
        if let Some(seen) = last_seen {
            let text = cues["result"].as_str().unwrap_or_default();
            if !text.is_empty() {
                return Ok(Outcome { caught: shows("caught"), text: text.replace('\n', " ") });
            }
            if seen.elapsed() > RESULT_LIMIT {
                return Err("网页没有显示结果".into());
            }
        } else if started.elapsed() > LOAD_LIMIT {
            return Err("网页上没看到鱼".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("溜得太久了".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn releases_when_the_fish_struggles_or_the_line_is_tight() {
        assert!(should_hold(false, false, false, 0.15));
        assert!(should_hold(true, false, false, 0.5));
        assert!(!should_hold(false, false, false, 0.5), "waits for the line to relax");
        assert!(!should_hold(true, false, false, 0.6));
        assert!(!should_hold(true, true, false, 0.0));
        assert!(should_hold(true, false, true, 0.3));
        assert!(!should_hold(true, false, true, 0.5));
    }

    /// Plays against a local copy of the farm page with made-up fish. Needs the test server.
    /// Each scenario is `name:fights:caught`.
    #[test]
    #[ignore]
    fn plays_the_real_page() {
        let server = std::env::var("FARM_TEST_SERVER").unwrap();
        let folder = PathBuf::from(std::env::var("FARM_TEST_PROFILES").unwrap());
        let scenarios = std::env::var("FARM_TEST_SCENARIOS").unwrap();
        let runs = scenarios.split(',').map(|scenario| {
            let parts: Vec<String> = scenario.split(':').map(str::to_owned).collect();
            let (server, profile) = (server.clone(), folder.join(&parts[0]));
            std::thread::spawn(move || {
                for round in 1..=parts[1].parse().unwrap() {
                    let started = Instant::now();
                    let outcome = play(&format!("{server}/farm/{}", parts[0]), &profile).unwrap();
                    let seconds = started.elapsed().as_secs();
                    println!("{} {round}: caught={} in {seconds}s: {}", parts[0], outcome.caught, outcome.text);
                    assert_eq!(outcome.caught.to_string(), parts[2]);
                }
            })
        });
        let failed = runs.collect::<Vec<_>>().into_iter().filter_map(|run| run.join().err()).count();
        assert_eq!(failed, 0);
    }
}

//! Catches bugs on the real farm page.
//!
//! The page shows a shrinking ring and decides itself whether the key was pressed at the right moment.

use crate::browser::{with_page, Browser, GAME, VIEW};
use crate::menu::{is_true, list};
use std::path::Path;
use std::time::{Duration, Instant};

const LOAD_LIMIT: Duration = Duration::from_secs(45);
const TOTAL_LIMIT: Duration = Duration::from_secs(120);
const MAX_TRIES: u32 = 12; // Drags and clicks without a new bug on the hook

/// The ring while a bug is being caught, otherwise where the bugs are.
fn cues() -> String {
    let ring = r"
    const catching = document.querySelector('.fg-bugc');
    if (catching) {
        const radius = name => Number(catching.querySelector(name)?.getAttribute('r'));
        const box = catching.querySelector('.fg-bugc-box');
        return {
            ring: radius('.fg-bugc-ring'), outer: radius('.fg-bugc-band'), inner: radius('.fg-bugc-hole'),
            caught: box.classList.contains('is-hit'), missed: box.classList.contains('is-miss'),
        };
    }";
    let farm = r"
    if (!game?.spawns || !game.cameras.main.worldView.width) return {};
    const bugs = game.spawns.filter(s => s.img.visible && s.kind === 'bug').map(s => {
        const box = s.img.getBounds();
        return place(game, box.x + box.width / 2, box.y + box.height / 2);
    });
    return { bugs, popup };";
    format!("(() => {{{ring}{GAME}{farm}}})()")
}

/// Whether a key press now would land in the middle of the band.
fn on_target(ring: f64, outer: f64, inner: f64) -> bool {
    let (middle, half) = ((outer + inner) / 2.0, (outer - inner) / 2.0);
    (ring - middle).abs() <= half * 0.6
}

/// Tries every bug on the farm once. Returns for each whether the page called it a catch.
pub fn play(url: &str, profile: &Path) -> Result<Vec<bool>, String> {
    with_page(url, profile, catch_all)
}

fn catch_all(browser: &mut Browser) -> Result<Vec<bool>, String> {
    browser.show_all()?;
    let cues = cues();
    let started = Instant::now();
    let (mut results, mut tries, mut loaded, mut empty) = (Vec::new(), 0, false, 0);
    while started.elapsed() < TOTAL_LIMIT {
        let seen = browser.evaluate(&cues)?;
        if let Some(ring) = seen["ring"].as_f64() {
            tries = 0;
            if is_true(&seen["caught"]) || is_true(&seen["missed"]) {
                results.push(is_true(&seen["caught"]));
                std::thread::sleep(Duration::from_millis(1500));
            } else if on_target(ring, seen["outer"].as_f64().unwrap_or(0.0), seen["inner"].as_f64().unwrap_or(0.0)) {
                browser.hold_e(true)?;
                browser.hold_e(false)?;
            } else {
                std::thread::sleep(Duration::from_millis(8));
            }
            continue;
        }
        if !seen["bugs"].is_array() {
            if !loaded && started.elapsed() > LOAD_LIMIT {
                return Err("网页打开太慢".into());
            }
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        loaded = true;
        if is_true(&seen["popup"]) {
            browser.escape()?;
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        let Some(bug) = list(&seen["bugs"]).next() else {
            // The page may still be drawing them.
            empty += 1;
            if empty > 5 {
                return Ok(results);
            }
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        tries += 1;
        if tries > MAX_TRIES {
            return if results.is_empty() { Err("够不着虫子".into()) } else { Ok(results) };
        }
        let at = (bug["x"].as_f64().unwrap_or(0.0), bug["y"].as_f64().unwrap_or(0.0));
        if is_true(&bug["clear"]) && (60.0..VIEW.0 - 60.0).contains(&at.0) {
            browser.click(at)?;
        } else {
            // Pull the farm sideways, so the bug comes to the middle.
            let middle = (VIEW.0 / 2.0, VIEW.1 / 2.0);
            let step = (middle.0 - at.0).clamp(-260.0, 260.0);
            let up = if is_true(&bug["clear"]) { 0.0 } else { (middle.1 - at.1).clamp(-260.0, 260.0) };
            browser.drag((middle.0 - step / 2.0, middle.1 - up / 2.0), (middle.0 + step / 2.0, middle.1 + up / 2.0))?;
        }
        std::thread::sleep(Duration::from_millis(350));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_only_well_inside_the_band() {
        assert!(!on_target(40.0, 31.0, 13.0));
        assert!(on_target(27.0, 31.0, 13.0));
        assert!(on_target(17.0, 31.0, 13.0));
        assert!(!on_target(14.0, 31.0, 13.0), "too close to the edge");
        assert!(!on_target(f64::NAN, 31.0, 13.0));
    }

    /// Plays against a local copy of the farm page. Needs the test server.
    #[test]
    #[ignore]
    fn catches_bugs_on_a_copy_of_the_page() {
        let server = std::env::var("FARM_TEST_SERVER").unwrap();
        let folder = std::path::PathBuf::from(std::env::var("FARM_TEST_PROFILES").unwrap());
        let started = Instant::now();
        let results = play(&format!("{server}/farm/bug77"), &folder.join("bugs")).unwrap();
        println!("{results:?} in {}s", started.elapsed().as_secs());
        assert_eq!(results, [true; 4]);
    }
}

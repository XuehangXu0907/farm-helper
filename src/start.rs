//! How the app was started: by the player, by Windows at sign-in, or by another version that made way for this one.

use crate::update::VERSION;

pub const TRAY: &str = "--tray";
const TOOK_OVER: &str = "--took-over";
const FAILED: &str = "--failed";
const WINDOW: &str = "--window";

/// Where the window of the version before was, so that the player finds it there again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// Left, top, right and bottom while it is not maximized.
    pub edges: [i32; 4],
    /// The window right above it, or 0.
    pub above: isize,
}

impl Place {
    fn read(text: &str) -> Option<Self> {
        let numbers: Vec<isize> = text.split(',').map(|number| number.parse().ok()).collect::<Option<_>>()?;
        let [left, top, right, bottom, above] = numbers[..] else { return None };
        Some(Self { edges: [left, top, right, bottom].map(|edge| edge as i32), above })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    /// The window stays hidden. Windows starts the app like this at sign-in, when nobody asked to see it.
    pub tray: bool,
    /// Another version made way for this one, and may still need a moment to end.
    pub took_over: bool,
    /// A newer version that did not run here, so this one came back.
    pub failed: Option<String>,
    pub place: Option<Place>,
}

impl Start {
    /// Leaves out what it does not know, because a newer version may have written it.
    pub fn read(args: impl IntoIterator<Item = String>) -> Self {
        let mut start = Self::default();
        for arg in args {
            match arg.split_once('=').unwrap_or((&arg, "")) {
                (TRAY, _) => start.tray = true,
                (TOOK_OVER, _) => start.took_over = true,
                (FAILED, version) => start.failed = Some(version.into()),
                (WINDOW, place) => start.place = Place::read(place),
                _ => {}
            }
        }
        start
    }

    /// What the log of each farm says about it.
    pub fn hello(&self) -> String {
        match &self.failed {
            Some(version) => format!("{version} 没能启动，已经换回 {VERSION}"),
            None if self.took_over => format!("已更新到 {VERSION}"),
            None => "已启动".into(),
        }
    }

    /// The same as arguments for the next version.
    pub fn args(&self) -> Vec<String> {
        let place = |Place { edges: [left, top, right, bottom], above }| format!("{WINDOW}={left},{top},{right},{bottom},{above}");
        [
            self.tray.then(|| TRAY.into()),
            self.took_over.then(|| TOOK_OVER.into()),
            self.failed.as_ref().map(|version| format!("{FAILED}={version}")),
            self.place.map(place),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Start {
        Start::read(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn tells_the_next_version_how_to_start() {
        let place = Some(Place { edges: [-1580, 0, -503, 919], above: 0x1f0a2c });
        let hidden = Start { tray: true, took_over: true, failed: None, place };
        let back = Start { tray: false, took_over: true, failed: Some("1.10.2".into()), place: None };
        for start in [Start::default(), hidden, back] {
            assert_eq!(Start::read(start.args()), start);
        }
    }

    #[test]
    fn the_log_tells_when_the_version_changed() {
        let start = |took_over, failed: Option<&str>| Start { took_over, failed: failed.map(str::to_owned), ..Default::default() }.hello();
        assert_eq!(start(false, None), "已启动");
        assert_eq!(start(true, None), format!("已更新到 {VERSION}"));
        assert_eq!(start(true, Some("9.0.1")), format!("9.0.1 没能启动，已经换回 {VERSION}"));
    }

    #[test]
    fn starts_like_before_without_the_new_words() {
        assert_eq!(read(&[]), Start::default());
        // The shortcut that starts the app at sign-in was made before the app could update itself.
        assert_eq!(read(&["--tray"]), Start { tray: true, ..Default::default() });
        assert_eq!(read(&["--from-the-future=1", "--window=1,2", "--window=a,b,c,d,e", "--tray"]), Start { tray: true, ..Default::default() });
    }
}

//! Looks for new versions on GitHub and lets them take the place of this one.
//!
//! A new version is downloaded and checked in the background. It takes over once no farm is in the middle of something and
//! the player does not notice it.

use crate::bot;
use crate::handover::{self, beside};
use crate::home;
use crate::start::Start;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_VIRUS_DELETED, ERROR_VIRUS_INFECTED};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/XuehangXu0907/farm-helper/releases/latest";
pub const RELEASES: &str = "https://github.com/XuehangXu0907/farm-helper/releases";
const PROGRAM: &str = "FarmHelper.exe"; // The name of the program in every release
const SETTINGS: &str = "update.json";
const FIRST_LOOK: Duration = Duration::from_secs(60); // After the start, when the farms were looked at
const LOOK_EVERY: Duration = Duration::from_secs(60 * 60); // GitHub answers 60 times an hour to everybody at this address
const LARGEST: u64 = 200 << 20; // No program of ours is larger, in bytes
const AWAY: Duration = Duration::from_secs(5 * 60); // Nobody uses the computer when nothing was touched for this long
const PATIENCE: Duration = Duration::from_secs(30); // For a program that only has to tell its version
const REST: i64 = 3 * 24 * 60 * 60; // For a version that did not run here, in seconds. A false alarm may be corrected by then

/// A version that can be downloaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    file: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Nothing newer is known. Holds when the app looked last.
    Latest(Option<i64>),
    Looking,
    Found(Release),
    Loading(Release),
    /// It is downloaded and checked, and waits for the right moment.
    Ready(Release),
    /// It runs, so this version has to end.
    TakenOver,
    Failed(String),
}

impl Default for Stage {
    fn default() -> Self {
        Self::Latest(None)
    }
}

/// What the player asks for with a button, or the window by itself.
#[derive(Debug, PartialEq)]
pub enum Ask {
    Look,
    Load,
    /// Another version lies in the place of this one, although it does not run here.
    PutBack,
}

/// Where new versions come from. Tests use their own.
struct Source {
    latest: String,
    releases: String,
}

#[derive(Default)]
struct Progress {
    /// New versions are downloaded and take over without being asked.
    auto: bool,
    stage: Stage,
    /// The player does not want to wait for a better moment.
    hurry: bool,
    refused: Option<Refused>,
    /// Where the settings are saved.
    file: PathBuf,
}

/// A version that did not run here, maybe because of a virus scanner, and when that was. It is not tried again by itself for a
/// while, because the scanner would give the same alarm each time.
#[derive(Clone, Serialize, Deserialize)]
struct Refused {
    version: String,
    at: i64,
}

impl Refused {
    fn holds(&self, version: &str) -> bool {
        self.version == version && bot::now() as i64 - self.at < REST
    }
}

impl Progress {
    /// Goes on from what was saved in this file the last time.
    fn read(file: PathBuf, start: &Start) -> Self {
        let saved = std::fs::read_to_string(&file).unwrap_or_default();
        let Settings { auto, refused } = serde_json::from_str(&saved).unwrap_or_default();
        let mut progress = Self { auto, refused, file, ..Default::default() };
        if let Some(version) = &start.failed {
            progress.refuse(version);
            progress.stage = Stage::Failed(start.hello());
        } else if let Some(Refused { version, .. }) = progress.refused.as_ref().filter(|last| is_newer(&last.version, VERSION)) {
            progress.stage = Stage::Failed(format!("{version} 在这台电脑上没能用，先不自动下载了。想再试，就点「检查更新」"));
        }
        progress
    }

    fn refuse(&mut self, version: &str) {
        self.refused = Some(Refused { version: version.into(), at: bot::now() as i64 });
        // At worst it is tried once more after the next start.
        let _ = self.save();
    }

    fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string(&Settings { auto: self.auto, refused: self.refused.clone() }).map_err(|e| e.to_string())?;
        home::replace(&self.file, &text).map_err(|error| format!("{SETTINGS}: {error}"))
    }
}

fn lock(progress: &Mutex<Progress>) -> MutexGuard<'_, Progress> {
    progress.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The numbers of a version like "1.10.2".
fn numbers(version: &str) -> Option<[u32; 3]> {
    let numbers: Vec<u32> = version.split('.').map(|number| number.parse().ok()).collect::<Option<_>>()?;
    numbers.try_into().ok()
}

fn is_newer(version: &str, than: &str) -> bool {
    numbers(version).zip(numbers(than)).is_some_and(|(version, than)| version > than)
}

impl Release {
    fn read(reply: &Value, releases: &str) -> Result<Self, String> {
        let tag = reply["tag_name"].as_str().unwrap_or_default();
        let version = tag.strip_prefix('v').filter(|version| numbers(version).is_some()).ok_or("看不懂新版的版本号")?;
        let mut files = reply["assets"].as_array().into_iter().flatten();
        let program = files.find(|file| file["name"] == PROGRAM).ok_or("新版里没有程序")?;
        let sha256 = program["digest"].as_str().and_then(|digest| digest.strip_prefix("sha256:"));
        let sha256 = sha256.filter(|hash| hash.len() == 64).ok_or("新版没有校验值")?;
        Ok(Self { version: version.into(), file: format!("{releases}/download/{tag}/{PROGRAM}"), sha256: sha256.to_lowercase() })
    }
}

/// What the player and the farms are doing.
pub struct Moment {
    /// The window is hidden in the tray.
    pub hidden: bool,
    /// How long nobody has touched the mouse or the keyboard.
    pub untouched: Duration,
    /// A game, a film or a presentation fills the screen.
    pub full_screen: bool,
    pub contest: bool,
}

/// Whether a game, a film or a presentation fills the screen.
pub fn full_screen() -> bool {
    let mut screen = 0;
    // SAFETY: a plain Win32 call that fills in what it is given.
    let known = unsafe { SHQueryUserNotificationState(&mut screen) == 0 };
    known && [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&screen)
}

impl Moment {
    pub fn now(hidden: bool, contest: bool) -> Self {
        let mut input = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: plain Win32 calls that fill in what they are given.
        let (known, time) = unsafe { (GetLastInputInfo(&mut input) != 0, GetTickCount()) };
        Self {
            hidden,
            // Both times start again from 0 after 49 days.
            untouched: if known { Duration::from_millis(time.wrapping_sub(input.dwTime).into()) } else { Duration::ZERO },
            full_screen: full_screen(),
            contest,
        }
    }

    /// Whether the app can start again without the player noticing it.
    fn fits(&self) -> bool {
        !self.full_screen && !self.contest && (self.hidden || self.untouched >= AWAY)
    }
}

fn trouble(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(403 | 429, _) => "GitHub 说问得太频繁".into(),
        ureq::Error::Status(status, _) => format!("GitHub 回复异常（HTTP {status}）"),
        ureq::Error::Transport(error) => format!("网络问题（{}）", error.kind()),
    }
}

/// Looks for new versions and downloads them, in a thread of its own.
struct Scout {
    source: Source,
    agent: ureq::Agent,
    /// The program file that a new version replaces.
    exe: PathBuf,
    progress: Arc<Mutex<Progress>>,
}

impl Scout {
    fn new(progress: Arc<Mutex<Progress>>) -> Result<Self, String> {
        let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
        // Without a limit for the whole download, which can take long.
        let agent = ureq::AgentBuilder::new().tls_connector(Arc::new(tls)).user_agent(&format!("farm-helper/{VERSION}"));
        let agent = agent.timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(30)).build();
        Ok(Self { source: Source { latest: LATEST.into(), releases: RELEASES.into() }, agent, exe: handover::place(), progress })
    }

    fn run(self, first_look: Duration, asked: Receiver<Ask>) {
        let (begun, mut settled) = (Instant::now(), false);
        loop {
            let ask = match asked.recv_timeout(if settled { LOOK_EVERY } else { first_look.saturating_sub(begun.elapsed()) }) {
                Ok(ask) => Some(ask),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if ask == Some(Ask::PutBack) {
                handover::come_back(&self.exe);
                continue;
            }
            if begun.elapsed() >= first_look {
                self.settle();
                settled = true;
            }
            self.step(ask);
        }
    }

    /// Clears up beside the program. This version has run for long enough, so the one before does not come back any more.
    fn settle(&self) {
        // Nobody else takes over as long as this is locked.
        let progress = lock(&self.progress);
        if progress.stage == Stage::TakenOver {
            return; // The next version may not run here.
        }
        let [fresh, old] = beside(&self.exe);
        let _ = std::fs::remove_file(old);
        if !matches!(progress.stage, Stage::Ready(_)) {
            let _ = std::fs::remove_file(fresh);
        }
        home::settle();
    }

    /// Returns false when this version is about to end, so nothing may change any more.
    fn show(&self, stage: Stage) -> bool {
        let mut progress = lock(&self.progress);
        let goes_on = progress.stage != Stage::TakenOver;
        if goes_on {
            progress.hurry &= !matches!(stage, Stage::Failed(_));
            progress.stage = stage;
        }
        goes_on
    }

    /// Does what a button asks for, or what is due by itself.
    fn step(&self, ask: Option<Ask>) {
        let (auto, stage) = {
            let progress = lock(&self.progress);
            (progress.auto, progress.stage.clone())
        };
        let release = match (ask, stage) {
            (None, _) if !auto => None,
            (Some(Ask::Load), Stage::Found(release)) => Some(release),
            (Some(Ask::Load), _) => None,
            (ask, stage) => self.look(auto, ask.is_some(), stage),
        };
        let Some(release) = release.filter(|release| self.show(Stage::Loading(release.clone()))) else { return };
        let [fresh, _] = beside(&self.exe);
        let loaded = self.download(&release, &fresh).map_err(|error| format!("没能下载 {}：{error}", release.version));
        let result = loaded.and_then(|()| {
            check(&fresh, &release.version).map_err(|error| {
                // It is complete, so it would be the same an hour later.
                lock(&self.progress).refuse(&release.version);
                format!("{} 用不了：{error}", release.version)
            })
        });
        self.show(match result {
            Ok(()) => Stage::Ready(release),
            Err(error) => {
                let _ = std::fs::remove_file(&fresh);
                Stage::Failed(error)
            }
        });
    }

    /// Looks for a newer version. Returns it when it should be downloaded now.
    fn look(&self, auto: bool, by_hand: bool, before: Stage) -> Option<Release> {
        if by_hand {
            self.show(Stage::Looking);
        }
        let stage = match self.latest() {
            Ok(Some(release)) if is_newer(&release.version, VERSION) => {
                let refused = lock(&self.progress).refused.as_ref().is_some_and(|last| last.holds(&release.version));
                if before == Stage::Ready(release.clone()) || refused && !by_hand {
                    before
                } else if auto && !refused {
                    return Some(release);
                } else {
                    Stage::Found(release)
                }
            }
            Ok(_) => Stage::Latest(Some(bot::now() as i64)),
            // What is downloaded can still take over.
            Err(_) if matches!(before, Stage::Ready(_)) => before,
            Err(error) => Stage::Failed(format!("没能检查更新：{error}")),
        };
        self.show(stage);
        None
    }

    /// The latest release, if there is one.
    fn latest(&self) -> Result<Option<Release>, String> {
        let reply = match self.agent.get(&self.source.latest).call() {
            Ok(reply) => reply,
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(error) => return Err(trouble(error)),
        };
        let reply = reply.into_json().map_err(|_| "看不懂 GitHub 的回复")?;
        Release::read(&reply, &self.source.releases).map(Some)
    }

    fn download(&self, release: &Release, to: &Path) -> Result<(), String> {
        let mut reply = self.agent.get(&release.file).call().map_err(trouble)?.into_reader().take(LARGEST);
        let unwritable = |error: std::io::Error| format!("存不下（{error}）");
        let mut file = File::create(to).map_err(unwritable)?;
        let (mut hash, mut part) = (Sha256::new(), vec![0; 1 << 16]);
        loop {
            let size = reply.read(&mut part).map_err(|error| format!("网络断了（{}）", error.kind()))?;
            if size == 0 {
                break;
            }
            hash.update(&part[..size]);
            file.write_all(&part[..size]).map_err(unwritable)?;
        }
        // Otherwise the computer may be switched off after the programs were swapped, but before all of the new one is on the disk.
        file.sync_all().map_err(unwritable)?;
        let hash: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if hash == release.sha256 { Ok(()) } else { Err("文件不完整".into()) }
    }
}

/// Why Windows did not start a new program. A virus scanner that does not know it yet may stop it or take it away.
fn reason(error: &std::io::Error) -> String {
    match error.raw_os_error().map(|code| code as u32) {
        Some(ERROR_VIRUS_INFECTED | ERROR_VIRUS_DELETED) => "杀毒软件拦下了它".into(),
        Some(ERROR_FILE_NOT_FOUND) => "下载好的文件不见了，可能被杀毒软件删掉了".into(),
        _ => format!("Windows 不让它运行（{error}）"),
    }
}

/// Makes sure that Windows lets a new program run, and that it is the version it should be.
fn check(program: &Path, version: &str) -> Result<(), String> {
    let refused = |error: std::io::Error| reason(&error);
    let mut command = Command::new(program);
    command.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(refused)?;
    let since = Instant::now();
    while child.try_wait().map_err(refused)?.is_none() {
        if since.elapsed() > PATIENCE {
            let _ = child.kill();
            return Err("它没有反应".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut told = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut told);
    }
    match told.trim() {
        told if told == version => Ok(()),
        "" => Err("它没能启动".into()),
        told => Err(format!("里面是 {told}")),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    auto: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    refused: Option<Refused>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { auto: true, refused: None }
    }
}

/// What the window knows about new versions, and what it can ask for.
pub struct Updates {
    progress: Arc<Mutex<Progress>>,
    ask: Sender<Ask>,
}

impl Updates {
    pub fn start(start: &Start) -> Self {
        let progress = Arc::new(Mutex::new(Progress::read(home::file(SETTINGS), start)));
        let (ask, asked) = channel();
        if std::env::current_exe().is_ok_and(|exe| exe != handover::place()) {
            let _ = ask.send(Ask::PutBack);
        }
        let shared = progress.clone();
        std::thread::spawn(move || match Scout::new(shared.clone()) {
            Ok(scout) => scout.run(FIRST_LOOK, asked),
            Err(error) => lock(&shared).stage = Stage::Failed(format!("没能检查更新：{error}")),
        });
        Self { progress, ask }
    }

    pub fn stage(&self) -> Stage {
        lock(&self.progress).stage.clone()
    }

    pub fn is_auto(&self) -> bool {
        lock(&self.progress).auto
    }

    /// Whether the new version takes over as soon as the farms are at rest.
    pub fn in_a_hurry(&self) -> bool {
        lock(&self.progress).hurry
    }

    pub fn set_auto(&self, auto: bool) -> Result<(), String> {
        lock(&self.progress).auto = auto;
        if auto {
            self.look();
        }
        lock(&self.progress).save()
    }

    pub fn look(&self) {
        let _ = self.ask.send(Ask::Look);
    }

    /// Takes the new version without waiting for a better moment, and downloads it first if need be.
    pub fn take(&self) {
        lock(&self.progress).hurry = true;
        let _ = self.ask.send(Ask::Load);
    }

    /// Whether a new version is here that takes over at the next good moment.
    pub fn waits(&self) -> bool {
        let progress = lock(&self.progress);
        matches!(progress.stage, Stage::Ready(_)) && (progress.hurry || progress.auto)
    }

    /// Whether a new version should take over now, so that no farm starts anything new.
    pub fn due(&self, moment: impl FnOnce() -> Moment) -> bool {
        let progress = lock(&self.progress);
        match progress.stage {
            Stage::Ready(_) => progress.hurry || progress.auto && moment().fits(),
            Stage::TakenOver => true,
            _ => false,
        }
    }

    /// Starts the new version in the place of this one. Returns whether this one has to end now.
    pub fn take_over(&self, start: Start) -> bool {
        self.make_way(&handover::place(), crate::PORT, start)
    }

    fn make_way(&self, exe: &Path, port: u16, start: Start) -> bool {
        let mut progress = lock(&self.progress);
        let Stage::Ready(release) = progress.stage.clone() else { return false };
        let old = &beside(exe)[1];
        let _ = std::fs::remove_file(old);
        let leftover = old.exists();
        match handover::hand_over(exe, port, release.version.clone(), start) {
            Ok(next) => {
                next.takes_over();
                progress.stage = Stage::TakenOver;
                true
            }
            Err(error) => {
                progress.refuse(&release.version);
                (progress.stage, progress.hurry) = (Stage::Failed(format!("没能换上 {}：{}", release.version, reason(&error))), false);
                // An even older version that cannot be deleted must not take the place of this one.
                if !leftover {
                    let _ = self.ask.send(Ask::PutBack);
                }
                false
            }
        }
    }
}

#[cfg(test)]
impl Updates {
    /// Nobody looks for new versions here. The receiver gets what the player asks for.
    pub fn at(stage: Stage, auto: bool) -> (Self, Receiver<Ask>) {
        let (ask, asked) = channel();
        let progress = Progress { auto, stage, file: home::file(SETTINGS), ..Default::default() };
        (Self { progress: Arc::new(Mutex::new(progress)), ask }, asked)
    }
}

#[cfg(test)]
impl Release {
    pub fn of(version: &str) -> Self {
        Self { version: version.into(), file: String::new(), sha256: String::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handover::tests::{free_port, installed};
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::fs::OpenOptionsExt;

    /// Stands in for GitHub. It answers each address with a status and a body.
    fn github(answer: impl Fn(&str) -> (u16, Vec<u8>) + Send + 'static) -> Source {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = BufReader::new(stream.unwrap());
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") && stream.read_line(&mut head).unwrap() > 0 {}
                let (status, body) = answer(head.split(' ').nth(1).unwrap());
                let head = format!("HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.get_mut().write_all(&[head.as_bytes(), &body].concat());
            }
        });
        Source { latest: format!("{address}/latest"), releases: format!("{address}/releases") }
    }

    fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// What GitHub tells about a release with this program.
    fn reply(tag: &str, program: &[u8]) -> Value {
        let file = |name: &str, bytes: &[u8]| json!({"name": name, "size": bytes.len(), "digest": format!("sha256:{}", sha256(bytes))});
        json!({"tag_name": tag, "assets": [file("Source.zip", b"something else"), file(PROGRAM, program)]})
    }

    fn scout(source: Source, exe: &Path, progress: Progress) -> Scout {
        Scout { source, agent: ureq::Agent::new(), exe: exe.into(), progress: Arc::new(Mutex::new(progress)) }
    }

    fn stage(scout: &Scout) -> Stage {
        lock(&scout.progress).stage.clone()
    }

    #[test]
    fn knows_which_version_is_newer() {
        assert_eq!(numbers("1.10.2"), Some([1, 10, 2]));
        for (version, than) in [("1.0.1", "1.0.0"), ("1.10.0", "1.9.9"), ("2.0.0", "1.99.99")] {
            assert!(is_newer(version, than) && !is_newer(than, version), "{version} {than}");
        }
        for version in ["1.0.0", "", "1.0", "1.0.0.1", "1.0.1-beta", "latest"] {
            assert!(!is_newer(version, "1.0.0"), "{version:?}");
        }
        assert!(numbers(VERSION).is_some(), "the releases are compared with it");
    }

    #[test]
    fn reads_what_github_tells_about_a_release() {
        let release = Release::read(&reply("v1.2.3", b"program"), "https://files").unwrap();
        assert_eq!(release, Release { version: "1.2.3".into(), file: "https://files/download/v1.2.3/FarmHelper.exe".into(), sha256: sha256(b"program") });
        let broken = |change: fn(&mut Value)| {
            let mut reply = reply("v1.2.3", b"program");
            change(&mut reply);
            Release::read(&reply, "https://files").unwrap_err()
        };
        assert!(broken(|r| r["tag_name"] = json!("../v1.2.3")).contains("版本号"));
        assert!(broken(|r| r["assets"] = json!([])).contains("程序"));
        // Without it nobody can tell whether the download is right.
        assert!(broken(|r| r["assets"][1]["digest"] = Value::Null).contains("校验"));
        assert!(broken(|r| r["assets"][1]["digest"] = json!("sha256:12")).contains("校验"));
    }

    #[test]
    fn waits_until_the_player_does_not_notice_it() {
        let quiet = || Moment { hidden: true, untouched: Duration::ZERO, full_screen: false, contest: false };
        assert!(quiet().fits());
        assert!(!Moment { full_screen: true, ..quiet() }.fits(), "a game must not stutter or lose the keyboard");
        assert!(!Moment { contest: true, ..quiet() }.fits());
        assert!(!Moment { hidden: false, ..quiet() }.fits(), "somebody may look at the window");
        assert!(!Moment { hidden: false, untouched: AWAY - Duration::from_secs(1), ..quiet() }.fits());
        assert!(Moment { hidden: false, untouched: AWAY, ..quiet() }.fits());
        assert!(!Moment { hidden: false, untouched: AWAY, full_screen: true, ..quiet() }.fits(), "somebody may watch a film");
    }

    /// A batch file is the smallest program that can tell a version.
    fn program(version: &str) -> Vec<u8> {
        format!("@echo {version}\r\n").into_bytes()
    }

    #[test]
    fn only_a_program_that_runs_and_tells_the_right_version_is_used() {
        let file = installed("check").with_file_name("program.cmd");
        std::fs::write(&file, program("1.2.3")).unwrap();
        assert_eq!(check(&file, "1.2.3"), Ok(()));
        assert!(check(&file, "1.2.4").unwrap_err().contains("1.2.3"));
        std::fs::write(&file, "@exit 1").unwrap();
        assert!(check(&file, "1.2.3").is_err());
        let broken = file.with_file_name("broken.exe");
        std::fs::write(&broken, "no program at all").unwrap();
        assert!(check(&broken, "1.2.3").unwrap_err().contains("Windows"));
        assert_eq!(check(&file.with_file_name("gone.exe"), "1.2.3").unwrap_err(), "下载好的文件不见了，可能被杀毒软件删掉了");
        assert_eq!(reason(&std::io::Error::from_raw_os_error(225)), "杀毒软件拦下了它");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn says_what_is_wrong_when_it_cannot_look() {
        let exe = installed("look");
        let ask = |status: u16, body: &'static str| {
            let scout = scout(github(move |_| (status, body.into())), &exe, Progress { auto: true, ..Default::default() });
            scout.step(None);
            stage(&scout)
        };
        assert!(matches!(ask(404, "{}"), Stage::Latest(Some(_))), "nothing was released yet");
        assert!(matches!(ask(403, "{}"), Stage::Failed(why) if why.contains("频繁")));
        assert!(matches!(ask(500, "{}"), Stage::Failed(why) if why.contains("500")));
        assert!(matches!(ask(200, "<html>"), Stage::Failed(_)));
        let nobody = Source { latest: "http://127.0.0.1:9/latest".into(), releases: String::new() };
        let scout = scout(nobody, &exe, Progress { auto: true, ..Default::default() });
        scout.step(None);
        assert!(matches!(stage(&scout), Stage::Failed(why) if why.contains("网络")));
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_damaged_download_is_thrown_away() {
        let exe = installed("damaged");
        let source = github(|address| match address {
            "/latest" => (200, reply("v99.0.0", b"what was released").to_string().into()),
            _ => (200, b"something else".into()),
        });
        let scout = scout(source, &exe, Progress { auto: true, ..Default::default() });
        scout.step(None);
        assert!(matches!(stage(&scout), Stage::Failed(why) if why.contains("不完整")), "{:?}", stage(&scout));
        assert!(!beside(&exe)[0].exists());
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_program_that_windows_refuses_is_thrown_away_and_not_loaded_again() {
        let exe = installed("refused");
        let (load, loads) = channel();
        let source = github(move |address| match address {
            "/latest" => (200, reply("v99.0.0", b"no program").to_string().into()),
            "/releases/download/v99.0.0/FarmHelper.exe" => {
                load.send(()).unwrap();
                (200, b"no program".into())
            }
            other => panic!("nobody asks for {other}"),
        });
        let scout = scout(source, &exe, Progress { auto: true, ..Default::default() });
        for _ in 0..2 {
            scout.step(None);
            assert!(matches!(stage(&scout), Stage::Failed(why) if why.starts_with("99.0.0 用不了：Windows")), "{:?}", stage(&scout));
            assert!(!beside(&exe)[0].exists());
        }
        assert_eq!(loads.try_iter().count(), 1, "an hour later it would be the same");
        scout.step(Some(Ask::Look));
        assert!(matches!(stage(&scout), Stage::Found(_)), "the player can try it once more");
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    /// Offers version 99.0.0 with this program. The receiver hears about each download.
    fn offer(program: &'static [u8]) -> (Source, Receiver<()>) {
        let (load, loads) = channel();
        let source = github(move |address| match address {
            "/latest" => (200, reply("v99.0.0", program).to_string().into()),
            _ => {
                load.send(()).unwrap();
                (200, program.into())
            }
        });
        (source, loads)
    }

    #[test]
    fn a_version_that_a_virus_scanner_took_away_is_not_loaded_again() {
        let exe = installed("taken");
        // It was downloaded and checked, and vanished while it waited for the right moment.
        let updates = Updates::at(Stage::Ready(Release::of("99.0.0")), true).0;
        lock(&updates.progress).file = exe.with_file_name(SETTINGS);
        assert!(!updates.make_way(&exe, free_port(), Start::default()));
        assert_eq!(updates.stage(), Stage::Failed("没能换上 99.0.0：下载好的文件不见了，可能被杀毒软件删掉了".into()));
        assert!(exe.exists(), "this version stays usable");
        let (source, loads) = offer(b"no program");
        Scout { source, agent: ureq::Agent::new(), exe: exe.clone(), progress: updates.progress.clone() }.step(None);
        assert_eq!(loads.try_iter().count(), 0, "the same alarm would come every hour");
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_version_that_windows_refuses_does_not_stay_in_the_place_of_this_one() {
        let exe = installed("put-back");
        let [fresh, old] = beside(&exe);
        std::fs::write(&fresh, "no program at all").unwrap();
        let (updates, asked) = Updates::at(Stage::Ready(Release::of("99.0.0")), true);
        lock(&updates.progress).file = exe.with_file_name(SETTINGS);
        assert!(!updates.make_way(&exe, free_port(), Start::default()));
        assert!(matches!(updates.stage(), Stage::Failed(why) if why.starts_with("没能换上 99.0.0：Windows")));
        assert_eq!(asked.try_recv(), Ok(Ask::PutBack), "the window does not wait until that is possible");
        // This time a virus scanner still reads the new version.
        std::fs::rename(&exe, &old).unwrap();
        std::fs::write(&exe, "no program at all").unwrap();
        let held = File::options().read(true).share_mode(1).open(&exe).unwrap();
        let scout = scout(github(|address| panic!("nobody asks for {address}")), &exe, Progress::default());
        let (ask, asked) = channel();
        let worker = std::thread::spawn(move || scout.run(FIRST_LOOK, asked));
        ask.send(Ask::PutBack).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        drop(held);
        let since = Instant::now();
        while old.exists() {
            assert!(since.elapsed() < Duration::from_secs(20), "the shortcut leads to a version that does not run here");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "the version before");
        // Now it is in its place, and the next version may already wait beside it.
        std::fs::write(&fresh, "the next version").unwrap();
        ask.send(Ask::PutBack).unwrap();
        drop(ask);
        worker.join().unwrap();
        assert!(fresh.exists());
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_version_from_long_ago_does_not_come_back() {
        let exe = installed("long-ago");
        let [fresh, old] = beside(&exe);
        std::fs::write(&fresh, "the new version").unwrap();
        std::fs::write(&old, "a version from long ago").unwrap();
        let held = File::options().read(true).share_mode(1).open(&old).unwrap();
        let (updates, asked) = Updates::at(Stage::Ready(Release::of("99.0.0")), true);
        lock(&updates.progress).file = exe.with_file_name(SETTINGS);
        assert!(!updates.make_way(&exe, free_port(), Start::default()), "there would be no way back to this version");
        assert!(matches!(updates.stage(), Stage::Failed(_)));
        assert!(asked.try_recv().is_err(), "otherwise it takes the place of this version as soon as it can");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "the version before");
        drop(held);
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_restart_does_not_bring_the_same_alarm_back() {
        let exe = installed("restart");
        let file = exe.with_file_name(SETTINGS);
        let start = || {
            let (source, loads) = offer(b"no program");
            (scout(source, &exe, Progress::read(file.clone(), &Start::default())), loads)
        };
        let (before, loads) = start();
        assert_eq!(stage(&before), Stage::default());
        before.step(None);
        assert_eq!(loads.try_iter().count(), 1);
        let (after, loads) = start();
        assert!(matches!(stage(&after), Stage::Failed(why) if why.starts_with("99.0.0 在这台电脑上没能用")), "{:?}", stage(&after));
        after.step(None);
        assert_eq!(loads.try_iter().count(), 0, "the same alarm would come after each start");
        after.step(Some(Ask::Look));
        assert!(matches!(stage(&after), Stage::Found(_)), "the player can try it once more");
        // False alarms are corrected after some days.
        std::fs::write(&file, json!({"auto": true, "refused": {"version": "99.0.0", "at": bot::now() as i64 - REST - 1}}).to_string()).unwrap();
        let (later, loads) = start();
        later.step(None);
        assert_eq!(loads.try_iter().count(), 1);
        // The version that runs now got here in another way.
        std::fs::write(&file, json!({"auto": true, "refused": {"version": VERSION, "at": bot::now() as i64}}).to_string()).unwrap();
        assert_eq!(stage(&start().0), Stage::default());
        // It took over, but ended at once, so this version came back.
        std::fs::remove_file(&file).unwrap();
        let back = Progress::read(file.clone(), &Start { failed: Some("99.0.0".into()), ..Default::default() });
        assert!(back.auto && matches!(back.stage, Stage::Failed(why) if why.contains("没能启动")));
        let (after, loads) = start();
        after.step(None);
        assert_eq!(loads.try_iter().count(), 0);
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn looks_by_itself_only_when_the_player_wants_that() {
        let exe = installed("auto");
        let source = || github(|_| (200, reply("v99.0.0", b"program").to_string().into()));
        let off = scout(source(), &exe, Progress::default());
        off.step(None);
        assert_eq!(stage(&off), Stage::Latest(None), "it does not even ask GitHub");
        off.step(Some(Ask::Look));
        assert!(matches!(stage(&off), Stage::Found(release) if release.version == "99.0.0"), "the player decides about the rest");
        // The same version again after it did not run here.
        let refused = Progress { auto: true, refused: Some(Refused { version: "99.0.0".into(), at: bot::now() as i64 }), stage: Stage::Failed("99.0.0 没能启动".into()), ..Default::default() };
        let refused = scout(source(), &exe, refused);
        refused.step(None);
        assert_eq!(stage(&refused), Stage::Failed("99.0.0 没能启动".into()));
        refused.step(Some(Ask::Look));
        assert!(matches!(stage(&refused), Stage::Found(_)), "the player can try it once more");
        // A download that waits is not loaded again, and no trouble with the network takes it away.
        for source in [source(), github(|_| (500, vec![]))] {
            let release = Release::read(&reply("v99.0.0", b"program"), &source.releases).unwrap();
            let ready = scout(source, &exe, Progress { auto: true, stage: Stage::Ready(release.clone()), ..Default::default() });
            ready.step(None);
            assert_eq!(stage(&ready), Stage::Ready(release.clone()));
        }
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn this_version_is_not_loaded_again() {
        let exe = installed("same");
        let source = github(|_| (200, reply(&format!("v{VERSION}"), b"program").to_string().into()));
        let scout = scout(source, &exe, Progress { auto: true, ..Default::default() });
        scout.step(None);
        assert!(matches!(stage(&scout), Stage::Latest(Some(at)) if at > 1_700_000_000));
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_version_before_stays_until_this_one_has_run_for_a_while() {
        let exe = installed("settle");
        let [fresh, old] = beside(&exe);
        let begin = |first_look: Duration, stage: Stage| {
            std::fs::write(&old, "the version before that").unwrap();
            std::fs::write(&fresh, "another version").unwrap();
            let scout = scout(github(|_| (404, b"{}".into())), &exe, Progress { stage, ..Default::default() });
            let (ask, asked) = channel();
            (ask, scout.progress.clone(), std::thread::spawn(move || scout.run(first_look, asked)))
        };
        let until = |is: &dyn Fn() -> bool| {
            let since = Instant::now();
            while !is() {
                assert!(since.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let (ask, progress, worker) = begin(Duration::from_secs(2), Stage::default());
        ask.send(Ask::Look).unwrap();
        until(&|| matches!(lock(&progress).stage, Stage::Latest(Some(_))));
        assert!(old.exists(), "the player asks early, but this version may still break");
        until(&|| !old.exists() && !fresh.exists());
        drop(ask);
        worker.join().unwrap();
        // Another program reads it at that time, so it goes later.
        let (ask, _, worker) = begin(Duration::from_secs(1), Stage::default());
        let held = File::options().read(true).share_mode(1).open(&old).unwrap();
        until(&|| !fresh.exists());
        assert!(old.exists());
        drop(held);
        ask.send(Ask::Look).unwrap();
        until(&|| !old.exists());
        drop(ask);
        worker.join().unwrap();
        // A download that waits for the right moment is no leftover.
        let (ask, _, worker) = begin(Duration::ZERO, Stage::Ready(Release::of("99.0.0")));
        until(&|| !old.exists());
        drop(ask);
        worker.join().unwrap();
        assert!(fresh.exists());
        // This version has just made way for the next one, and comes back when that does not run here.
        let (ask, _, worker) = begin(Duration::ZERO, Stage::TakenOver);
        ask.send(Ask::Look).unwrap();
        drop(ask);
        worker.join().unwrap();
        assert!(old.exists());
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_new_version_takes_over_at_the_right_moment_or_at_once() {
        let release = Release::of("99.0.0");
        let moment = |hidden: bool| Moment { hidden, untouched: Duration::ZERO, full_screen: false, contest: false };
        let due = |auto: bool, hurry: bool, hidden: bool, stage: &Stage| {
            let (updates, _) = Updates::at(stage.clone(), auto);
            lock(&updates.progress).hurry = hurry;
            assert_eq!(updates.waits(), matches!(stage, Stage::Ready(_)) && (auto || hurry));
            updates.due(|| moment(hidden))
        };
        let ready = Stage::Ready(release.clone());
        assert!(due(true, false, true, &ready) && !due(true, false, false, &ready));
        assert!(due(true, true, false, &ready) && due(false, true, false, &ready), "the player asked for it");
        assert!(!due(false, false, true, &ready), "the player does not want it to happen by itself");
        for stage in [Stage::Latest(None), Stage::Found(release.clone()), Stage::Loading(release), Stage::Failed("x".into())] {
            assert!(!due(true, true, true, &stage), "{stage:?}");
        }
        assert!(due(false, false, false, &Stage::TakenOver), "the farms stay at rest until this version ends");
    }
}

//! What is new in the game: its announcements, and what the app itself finds changed after an update.
//!
//! Every update gives the files of the farm page new names. Then the rules and the texts of the page are compared with those from
//! before. All farms get the same page and the same rules, so they share this.

use crate::bot::{now, GAME};
use crate::changes::{self, Fresh};
use crate::home;
use crate::menu;
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const NAME: &str = "托子的小警察农场 · "; // Of the game, at the beginning of many announcements
const FILE: &str = "news.json";
const CHATTER: &str = "folkLines"; // Scripts with what the people in the town say. A new one would bury everything else
const FORMAT: u32 = 1; // Of the texts in the file. When the app reads them in another way, they cannot be compared any more
const FIRST_LOOK: Duration = Duration::from_secs(60); // After the start, when the farms have read the rules
const LOOK_EVERY: Duration = Duration::from_secs(10 * 60);
const PATIENCE: Duration = Duration::from_secs(60); // For one file of the page
const LARGEST: u64 = 16 << 20; // Bytes of such a file
const QUIET: i64 = 10 * 60; // Seconds without another update. The author often makes several in a row
const LATE: i64 = 60 * 60; // Seconds after an update in which other rules still belong to it
const KEPT: usize = 20; // Updates, and announcements

/// What changed with one update of the game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Update {
    /// Unix seconds.
    pub at: i64,
    pub read: bool,
    pub rules: Vec<String>,
    pub page: Fresh,
}

/// Something that the author tells all players.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notice {
    id: i64,
    /// Unix seconds.
    pub at: i64,
    pub read: bool,
    pub title: String,
    /// An empty one divides two paragraphs.
    pub lines: Vec<String>,
}

/// The scripts of the page with their texts. The name of a script changes with what is inside.
type Scripts = Vec<(String, Vec<String>)>;

/// How the game was when the app looked last, and what was new since then.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    format: u32,
    /// The file that names all others of the page.
    page: String,
    scripts: Scripts,
    rules: Value,
    /// When the game was updated the last time, in Unix seconds.
    pub updated: i64,
    /// The latest comes first, here and among the announcements.
    pub updates: Vec<Update>,
    pub notices: Vec<Notice>,
    /// Why the app could not look at the page.
    #[serde(skip)]
    pub trouble: String,
    /// The rules as the farms read them last, and the names that the game has for them.
    #[serde(skip)]
    offered: Value,
    #[serde(skip)]
    versions: HashSet<String>,
    /// Where this is saved. Tests have no file.
    #[serde(skip)]
    file: Option<PathBuf>,
    #[serde(skip)]
    wake: Option<Sender<()>>,
}

#[derive(Clone, Default)]
pub struct News(Arc<Mutex<Known>>);

/// The page after an update.
struct Page {
    name: String,
    at: i64,
    scripts: Scripts,
}

impl Update {
    fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.page.names.is_empty() && self.page.texts.is_empty()
    }
}

impl Notice {
    fn new(notice: &Value) -> Self {
        let mut lines: Vec<String> = menu::text(&notice["text"]).trim().lines().map(plain).collect();
        lines.dedup_by(|line, before| line.is_empty() && before.is_empty());
        let title = plain(menu::text(&notice["title"]));
        let title = title.strip_prefix(NAME).unwrap_or(&title).to_owned();
        Self { id: menu::number(&notice["id"]), at: menu::number(&notice["at"]), read: false, title, lines }
    }
}

/// An announcement without the signs for bold letters, and without the little pictures, which look odd in the window.
fn plain(text: &str) -> String {
    let is_picture = |chr: char| matches!(chr, '\u{200d}' | '\u{2300}'..='\u{23ff}' | '\u{2600}'..='\u{27bf}' | '\u{fe0f}' | '\u{1f000}'..);
    text.replace("**", "").replace(is_picture, "").trim().to_owned()
}

impl Known {
    /// Takes the page after an update, if there is a new one, and the rules. Whatever is different from before is told.
    fn learn(&mut self, page: Option<Page>, time: i64) {
        let (is_new, mut update) = (page.is_some(), Update::default());
        if let Some(Page { name, at, scripts }) = page {
            // The first time, there is nothing to compare it with.
            if !self.page.is_empty() {
                // It does not matter in which of the scripts something stands.
                let all = |scripts: &Scripts| scripts.iter().flat_map(|(_, texts)| texts).cloned().collect::<Vec<_>>();
                update.page = changes::fresh(&all(&self.scripts), &all(&scripts));
            }
            (self.page, self.scripts, self.updated) = (name, scripts, at);
        }
        let other_rules = !self.offered.is_null() && self.offered != self.rules;
        if other_rules {
            let before = std::mem::replace(&mut self.rules, self.offered.clone());
            if !before.is_null() {
                update.rules = changes::rules(&before, &self.rules);
            }
        }
        if !is_new && !other_rules {
            return;
        }
        update.at = if is_new || time - self.updated < LATE { self.updated } else { time };
        match self.updates.first_mut().filter(|last| last.at == update.at) {
            _ if update.is_empty() => {}
            Some(last) => {
                last.read = false;
                last.rules.extend(update.rules);
            }
            None => self.updates.insert(0, update),
        }
        self.updates.truncate(KEPT);
        self.save();
    }

    fn save(&mut self) {
        self.format = FORMAT;
        if let Some((file, text)) = self.file.as_ref().zip(serde_json::to_string(self).ok()) {
            // At worst, something is told once more after the next start.
            let _ = home::replace(file, &text);
        }
    }

    /// How many updates and announcements the player has not seen yet.
    pub fn unread(&self) -> usize {
        self.updates.iter().filter(|update| !update.read).count() + self.notices.iter().filter(|notice| !notice.read).count()
    }
}

impl News {
    /// Goes on from what was saved, and looks for updates from now on.
    pub fn start() -> Self {
        let news = Self::read(home::file(FILE));
        if let Ok(watcher) = Watcher::new(news.clone()) {
            let (wake, woken) = channel();
            news.lock().wake = Some(wake);
            std::thread::spawn(move || watcher.run(woken));
        }
        news
    }

    /// Goes on from what was saved in this file the last time.
    pub fn read(file: PathBuf) -> Self {
        let saved = std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok());
        let mut known: Known = saved.unwrap_or_default();
        if known.format != FORMAT {
            known = Known { updates: known.updates, notices: known.notices, ..Default::default() };
        }
        known.file = Some(file);
        Self(Arc::new(Mutex::new(known)))
    }

    /// One that has no file, and tells when it should look for an update.
    #[cfg(test)]
    pub fn watched() -> (Self, Receiver<()>) {
        let (news, (wake, woken)) = (Self::default(), channel());
        news.lock().wake = Some(wake);
        (news, woken)
    }

    /// Nobody may ask for this twice at the same time, not even in one line.
    pub fn lock(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the rules that a farm got from the game. `version` is what the game calls them.
    pub fn offer(&self, version: &str, catalog: &Value) {
        let mut known = self.lock();
        if known.versions.contains(version) {
            return;
        }
        let rules = changes::lasting(catalog);
        if rules != known.offered {
            known.versions.clear();
            known.offered = rules;
        }
        // The same rules have several names, because the day does not end at the same time on every farm.
        known.versions.extend(Some(version.to_owned()).filter(|version| !version.is_empty()));
    }

    /// Takes the announcements that a farm got from the game.
    pub fn announce(&self, notices: &Value) {
        let mut known = self.lock();
        let last = known.notices.iter().map(|notice| notice.id).max();
        let mut fresh: Vec<Notice> = menu::list(notices).map(Notice::new).filter(|notice| last.is_none_or(|last| notice.id > last)).collect();
        if fresh.is_empty() {
            return;
        }
        // Whoever starts the app for the first time knows the game already.
        fresh.iter_mut().for_each(|notice| notice.read = last.is_none());
        fresh.sort_by_key(|notice| Reverse(notice.id));
        known.notices.splice(..0, fresh);
        known.notices.truncate(KEPT);
        known.save();
    }

    /// The game was away for a while, which is how an update begins.
    pub fn look_soon(&self) {
        if let Some(wake) = &self.lock().wake {
            let _ = wake.send(());
        }
    }

    pub fn set_read(&self) {
        let mut known = self.lock();
        if known.unread() > 0 {
            known.updates.iter_mut().for_each(|update| update.read = true);
            known.notices.iter_mut().for_each(|notice| notice.read = true);
            known.save();
        }
    }
}

/// Unix seconds of a time like "Wed, 30 Dec 2026 15:36:23 GMT".
fn http_time(text: &str) -> Option<i64> {
    let mut words = text.split([' ', ':']).skip(1);
    let day: i64 = words.next()?.parse().ok()?;
    let month = "JanFebMarAprMayJunJulAugSepOctNovDec".find(words.next()?)? as i64 / 3;
    let mut number = || words.next()?.parse::<i64>().ok();
    let (year, hours, minutes, seconds) = (number()?, number()?, number()?, number()?);
    // A year that begins with March has its odd day at the end.
    let (year, month) = if month < 2 { (year - 1, month + 10) } else { (year, month - 2) };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day - 719_469;
    Some(((days * 24 + hours) * 60 + minutes) * 60 + seconds)
}

/// The scripts that are named in there. All those of the page have a "-" before the part that changes.
fn scripts(text: &str) -> impl Iterator<Item = &str> {
    let ends = text.match_indices(".js").map(|(at, dot)| at + dot.len());
    ends.filter(|end| !text[*end..].starts_with(|chr: char| chr.is_ascii_alphanumeric())).filter_map(|end| {
        let name = text[..end].rsplit(|chr: char| !chr.is_ascii_alphanumeric() && !"._-".contains(chr)).next()?;
        name.contains('-').then_some(name)
    })
}

fn named<'t>(text: &'t str, start: &str) -> Option<&'t str> {
    scripts(text).find(|name| name.starts_with(start))
}

/// A file of the page.
#[derive(Default)]
struct File {
    text: String,
    /// When it was put there, and what time it is there now.
    updated: Option<i64>,
    time: Option<i64>,
}

/// What the app finds when it looks at the page.
enum Look {
    Same,
    New(Page),
    /// The last update came so many seconds ago that another one may follow.
    Young(i64),
}

/// Looks for updates, in a thread of its own.
struct Watcher {
    /// Where the page of the game is.
    server: String,
    agent: ureq::Agent,
    news: News,
}

impl Watcher {
    fn new(news: News) -> Result<Self, String> {
        let tls = native_tls::TlsConnector::new().map_err(|error| error.to_string())?;
        Ok(Self { server: GAME.into(), agent: ureq::AgentBuilder::new().tls_connector(Arc::new(tls)).build(), news })
    }

    fn run(self, woken: Receiver<()>) {
        let mut wait = FIRST_LOOK;
        loop {
            match woken.recv_timeout(wait) {
                Err(RecvTimeoutError::Disconnected) => return,
                // Every farm notices that the game was away.
                _ => while woken.try_recv().is_ok() {},
            }
            wait = self.look();
        }
    }

    /// Compares the game with how it was before, once there was no other update for a while. Returns when to look again.
    fn look(&self) -> Duration {
        // Everybody can open this page, so no farm link is needed.
        let front = self.get("/farm");
        let time = front.as_ref().ok().and_then(|front| front.time).unwrap_or_else(|| now() as i64);
        let (page, trouble) = match front.and_then(|front| self.page(&front.text, time)) {
            Ok(Look::Young(age)) => return Duration::from_secs((QUIET - age.max(0)) as u64),
            Ok(Look::Same) => (None, String::new()),
            Ok(Look::New(page)) => (Some(page), String::new()),
            Err(error) => (None, error),
        };
        let mut known = self.news.lock();
        known.learn(page, time);
        known.trouble = trouble;
        LOOK_EVERY
    }

    /// Reads all texts of the page, if it is not the one from before.
    fn page(&self, front: &str, time: i64) -> Result<Look, String> {
        const UNREADABLE: &str = "看不懂游戏的网页";
        let name = named(front, "manifest-").ok_or(UNREADABLE)?.to_owned();
        let before = {
            let known = self.news.lock();
            if known.page == name {
                return Ok(Look::Same);
            }
            known.scripts.clone()
        };
        let list = self.get(&format!("/assets/{name}"))?;
        let at = list.updated.unwrap_or(time);
        if time - at < QUIET {
            return Ok(Look::Young(time - at));
        }
        let farm = named(&list.text, "farm._token-").ok_or(UNREADABLE)?;
        let code = self.get(&format!("/assets/{farm}"))?.text;
        let mut read: Scripts = vec![(farm.to_owned(), changes::texts(&code))];
        // Most of them hold only pictures, but texts move from one to another.
        for script in scripts(&code).filter(|script| !script.starts_with(CHATTER)) {
            if read.iter().any(|(name, _)| name == script) {
                continue;
            }
            let same = before.iter().find(|(name, _)| name == script).map(|(_, texts)| texts.clone());
            let texts = match same {
                Some(texts) => texts,
                None => changes::texts(&self.get(&format!("/assets/{script}"))?.text),
            };
            read.push((script.to_owned(), texts));
        }
        Ok(Look::New(Page { name, at, scripts: read }))
    }

    fn get(&self, path: &str) -> Result<File, String> {
        let reply = match self.agent.get(&format!("{}{path}", self.server)).set("Accept-Encoding", "gzip").timeout(PATIENCE).call() {
            Ok(reply) => reply,
            // Not everything that looks like the name of a file is one.
            Err(ureq::Error::Status(404, _)) => return Ok(File::default()),
            Err(ureq::Error::Status(status, _)) => return Err(format!("游戏回复异常（HTTP {status}）")),
            Err(ureq::Error::Transport(error)) => return Err(format!("网络问题（{}）", error.kind())),
        };
        let [updated, time] = ["Last-Modified", "Date"].map(|name| reply.header(name).and_then(http_time));
        let packed = reply.header("Content-Encoding") == Some("gzip");
        let broken = |error: std::io::Error| format!("网络断了（{}）", error.kind());
        // The connection serves for the next file only when this one was read to its very end.
        let mut body = Vec::new();
        reply.into_reader().take(LARGEST).read_to_end(&mut body).map_err(broken)?;
        let mut text = String::new();
        let read = if packed { GzDecoder::new(&body[..]).take(LARGEST).read_to_string(&mut text) } else { body.as_slice().read_to_string(&mut text) };
        read.map_err(broken)?;
        Ok(File { text, updated, time })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot;
    use flate2::{write::GzEncoder, Compression};
    use serde_json::json;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};

    /// Stands in for the web server of the game.
    #[derive(Default)]
    struct Site {
        files: HashMap<String, String>,
        /// When its files were put there, and what its clock shows.
        updated: String,
        time: String,
        asked: Vec<String>,
        /// How often somebody connected to it.
        visits: usize,
    }

    const FIRST: &str = "Tue, 29 Dec 2026 15:00:00 GMT";
    const SECOND: &str = "Wed, 30 Dec 2026 15:36:23 GMT";

    impl Site {
        /// Replaces the page. `texts` stand in its three scripts.
        fn publish(&mut self, name: &str, texts: [&str; 3], updated: &str, time: &str) {
            let quote = |text: &str| text.split('|').map(|text| format!("f({text:?});")).collect::<String>();
            self.files = [
                ("/farm".into(), format!(r#"<link rel="modulepreload" href="/assets/manifest-{name}.js"/>"#)),
                (format!("/assets/manifest-{name}.js"), format!(r#"{{"module":"/assets/farm._token-{name}.js","imports":["/assets/kit-1.js"]}}"#)),
                (format!("/assets/farm._token-{name}.js"), format!(r#"import"./FarmScene-{name}.js";import("./walk-{name}.js");{}"#, quote(texts[0]))),
                (format!("/assets/FarmScene-{name}.js"), quote(texts[1])),
                (format!("/assets/walk-{name}.js"), quote(texts[2])),
            ]
            .into();
            (self.updated, self.time) = (updated.into(), time.into());
        }
    }

    fn site() -> (Arc<Mutex<Site>>, String) {
        let site = Arc::new(Mutex::new(Site::default()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (address, shared) = (format!("http://{}", listener.local_addr().unwrap()), site.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                shared.lock().unwrap().visits += 1;
                let (stream, shared) = (BufReader::new(stream.unwrap()), shared.clone());
                std::thread::spawn(move || serve(stream, &shared));
            }
        });
        (site, address)
    }

    /// Answers one visitor until they hang up.
    fn serve(mut stream: BufReader<std::net::TcpStream>, site: &Mutex<Site>) {
        loop {
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                if stream.read_line(&mut head).unwrap_or(0) == 0 {
                    return;
                }
            }
            let path = head.split(' ').nth(1).unwrap().to_owned();
            let mut site = site.lock().unwrap();
            site.asked.push(path.clone());
            let (status, text) = match site.files.get(&path).map(String::as_str) {
                None => (502, "<html>502</html>"),
                Some("404") => (404, "<b title='没有这个页面'>404</b>"),
                Some(text) => (200, text),
            };
            // Like the real one, it sends the page as it is, and the files packed and in pieces whose length stands before them.
            let (encoding, body) = if path != "/farm" && status == 200 {
                let mut packer = GzEncoder::new(Vec::new(), Compression::fast());
                packer.write_all(text.as_bytes()).unwrap();
                let packed = packer.finish().unwrap();
                let size = format!("{:x}\r\n", packed.len());
                ("Content-Encoding: gzip\r\nTransfer-Encoding: chunked".to_owned(), [size.as_bytes(), &packed, b"\r\n0\r\n\r\n"].concat())
            } else {
                (format!("Content-Length: {}", text.len()), text.as_bytes().to_vec())
            };
            let head = format!("HTTP/1.1 {status} OK\r\nDate: {}\r\nLast-Modified: {}\r\n{encoding}\r\n\r\n", site.time, site.updated);
            let _ = stream.get_mut().write_all(&[head.as_bytes(), &body].concat());
        }
    }

    // Each of these takes one thing out, because nobody can lock it twice at the same time.
    fn told(news: &News) -> Vec<Update> {
        news.lock().updates.clone()
    }

    fn notices(news: &News) -> Vec<Notice> {
        news.lock().notices.clone()
    }

    fn updated(news: &News) -> i64 {
        news.lock().updated
    }

    fn unread(news: &News) -> usize {
        news.lock().unread()
    }

    fn trouble(news: &News) -> String {
        news.lock().trouble.clone()
    }

    fn watcher(server: String, news: &News) -> Watcher {
        Watcher { server, agent: ureq::Agent::new(), news: news.clone() }
    }

    const OLD: [&str; 3] = ["开始种地|去城镇看看", "树上有果子，可以摘", "欢迎来到镇上"];
    const NEW: [&str; 3] = ["开始种地|去城镇看看|沙漠绿洲", "树上有果子，跳起来可以摘", "欢迎来到镇上|骆驼每天要喝三次水"];

    /// The app has looked at the game before its update.
    fn before_the_update() -> (Arc<Mutex<Site>>, Watcher, News) {
        let ((site, address), news) = (site(), News::default());
        site.lock().unwrap().publish("aa11", OLD, FIRST, "Tue, 29 Dec 2026 20:00:00 GMT");
        news.offer("r1", &json!({"feed_price": 1, "items": [{"id": "wheat", "name": "小麦", "today": 2}]}));
        let watcher = watcher(address, &news);
        assert_eq!(watcher.look(), LOOK_EVERY);
        assert_eq!((unread(&news), told(&news).len(), updated(&news)), (0, 0, 1_798_556_400), "the first time, nothing is new");
        site.lock().unwrap().asked.clear();
        (site, watcher, news)
    }

    #[test]
    fn reads_the_times_of_a_web_server() {
        assert_eq!(http_time("Thu, 01 Jan 1970 00:00:10 GMT"), Some(10));
        assert_eq!(http_time(SECOND), Some(1_798_644_983));
        assert_eq!(http_time("Tue, 29 Feb 2028 23:59:59 GMT"), Some(1_835_481_599));
        assert_eq!((http_time("yesterday"), http_time("Wed, 30 Dez 2026 15:36:23 GMT")), (None, None));
    }

    #[test]
    fn finds_the_files_of_the_page() {
        let text = r#"import"./sidewalk-9.js";import"/assets/walk-DRJWHd9l.js";["farm.$token","/assets/farm._token-On_5-n4.js"],"walk-2.css""#;
        assert_eq!(named(text, "farm._token-"), Some("farm._token-On_5-n4.js"));
        assert_eq!(named(text, "manifest-"), None);
        let text = format!(r#"{text};"site-data.json";`three.js`;import("./walk-DRJWHd9l.js")"#);
        assert_eq!(scripts(&text).collect::<Vec<_>>(), ["sidewalk-9.js", "walk-DRJWHd9l.js", "farm._token-On_5-n4.js", "walk-DRJWHd9l.js"]);
    }

    #[test]
    fn looks_only_at_one_small_page_while_nothing_changes() {
        let (site, watcher, news) = before_the_update();
        news.offer("r2", &json!({"feed_price": 1, "items": [{"id": "wheat", "name": "小麦", "today": 9}]}));
        assert_eq!(watcher.look(), LOOK_EVERY);
        assert_eq!(site.lock().unwrap().asked, ["/farm"]);
        assert_eq!(unread(&news), 0, "prices change every day");
    }

    #[test]
    fn tells_what_an_update_changed() {
        let (site, watcher, news) = before_the_update();
        site.lock().unwrap().publish("bb22", NEW, SECOND, "Wed, 30 Dec 2026 16:00:00 GMT");
        news.offer("r2", &json!({"feed_price": 2, "items": [{"id": "wheat", "name": "小麦", "today": 9}]}));
        assert_eq!(watcher.look(), LOOK_EVERY);
        let page = Fresh {
            names: vec!["沙漠绿洲".into()],
            texts: vec![("树上有果子，跳起来可以摘".into(), "树上有果子，可以摘".into()), ("骆驼每天要喝三次水".into(), String::new())],
            more: 0,
        };
        assert_eq!(told(&news), [Update { at: 1_798_644_983, read: false, rules: vec!["饲料价：1 → 2".into()], page }]);
        assert_eq!((unread(&news), updated(&news)), (1, 1_798_644_983));
        assert_eq!(site.lock().unwrap().visits, 1, "one connection is enough for all files");
        watcher.look();
        assert_eq!(told(&news).len(), 1, "it is told once");
        news.set_read();
        assert_eq!((unread(&news), told(&news)[0].read), (0, true));
    }

    #[test]
    fn finds_the_texts_in_whichever_script_they_are() {
        let (site, watcher, news) = before_the_update();
        site.lock().unwrap().publish("bb22", OLD, SECOND, "Wed, 30 Dec 2026 16:00:00 GMT");
        // What the town says stands in another script now, and there is one more for the chatter of its people.
        let farm = r#"import"./clock-bb22.js";import("./FarmScene-aa11.js");import("./folkLinesOasis-1.js");import("./lost-1.js");f("开始种地");f("去城镇看看")"#;
        let clock = r#"f("欢迎来到镇上");f("骆驼每天要喝三次水")"#;
        site.lock().unwrap().files.retain(|path, _| !path.contains("FarmScene") && !path.contains("walk"));
        let files = [("/assets/farm._token-bb22.js", farm), ("/assets/clock-bb22.js", clock), ("/assets/lost-1.js", "404")];
        site.lock().unwrap().files.extend(files.map(|(path, text)| (path.to_owned(), text.to_owned())));
        watcher.look();
        assert_eq!((trouble(&news).as_str(), told(&news).len()), ("", 1));
        assert_eq!(told(&news)[0].page, Fresh { texts: vec![("骆驼每天要喝三次水".into(), String::new())], ..Fresh::default() });
        let asked = ["/farm", "/assets/manifest-bb22.js", "/assets/farm._token-bb22.js", "/assets/clock-bb22.js", "/assets/lost-1.js"];
        assert_eq!(site.lock().unwrap().asked, asked, "a script with the same name is the same");
    }

    #[test]
    fn waits_while_one_update_follows_the_other() {
        let (site, watcher, news) = before_the_update();
        site.lock().unwrap().publish("bb22", OLD, "Wed, 30 Dec 2026 15:30:00 GMT", "Wed, 30 Dec 2026 15:32:00 GMT");
        news.offer("r2", &json!({"feed_price": 2}));
        assert_eq!(watcher.look(), Duration::from_secs(8 * 60), "it is only two minutes old");
        site.lock().unwrap().publish("cc33", NEW, SECOND, "Wed, 30 Dec 2026 15:40:23 GMT");
        assert_eq!(watcher.look(), Duration::from_secs(6 * 60));
        assert_eq!(unread(&news), 0);
        site.lock().unwrap().time = "Wed, 30 Dec 2026 15:46:23 GMT".into();
        assert_eq!(watcher.look(), LOOK_EVERY);
        assert_eq!((told(&news).len(), told(&news)[0].at), (1, 1_798_644_983), "both are told together");
        assert_eq!(site.lock().unwrap().asked.iter().filter(|path| path.contains("walk")).count(), 1, "only the last one was read");
    }

    #[test]
    fn an_update_can_have_nothing_to_tell() {
        let (site, watcher, news) = before_the_update();
        site.lock().unwrap().publish("bb22", [OLD[0], OLD[1], "欢迎来到镇上|种地"], SECOND, "Wed, 30 Dec 2026 16:00:00 GMT");
        assert_eq!(watcher.look(), LOOK_EVERY);
        assert_eq!((unread(&news), told(&news).len(), updated(&news)), (0, 0, 1_798_644_983), "one more button with an old word is no news");
    }

    #[test]
    fn rules_that_come_later_belong_to_the_same_update() {
        let (site, watcher, news) = before_the_update();
        site.lock().unwrap().publish("bb22", NEW, SECOND, "Wed, 30 Dec 2026 16:00:00 GMT");
        watcher.look();
        news.set_read();
        news.offer("r2", &json!({"feed_price": 2}));
        watcher.look();
        let known = news.lock();
        assert_eq!((known.updates.len(), known.updates[0].read, known.updates[0].page.names.len()), (1, false, 1));
        assert_eq!(known.updates[0].rules, ["饲料价：1 → 2", "物品：没有了小麦"]);
    }

    #[test]
    fn says_why_it_cannot_look() {
        let (site, watcher, news) = before_the_update();
        site.lock().unwrap().files.clear();
        assert_eq!(watcher.look(), LOOK_EVERY);
        assert_eq!(trouble(&news), "游戏回复异常（HTTP 502）");
        site.lock().unwrap().files.insert("/farm".into(), "<html>a page of another kind</html>".into());
        news.offer("r2", &json!({"feed_price": 2, "items": [{"id": "wheat", "name": "小麦"}]}));
        watcher.look();
        assert_eq!(trouble(&news), "看不懂游戏的网页");
        assert_eq!(told(&news)[0].rules, ["饲料价：1 → 2"], "the rules do not come from the page");
        site.lock().unwrap().publish("aa11", OLD, FIRST, SECOND);
        watcher.look();
        assert_eq!(trouble(&news), "");
        let nobody = super::tests::watcher("http://127.0.0.1:9".into(), &news);
        nobody.look();
        assert!(trouble(&news).starts_with("网络问题（"));
    }

    fn notice(id: i64, title: &str, text: &str, new: bool) -> Value {
        json!({"id": id, "at": 1000 + id, "kind": "update", "title": title, "text": text, "new": new, "up": 3})
    }

    #[test]
    fn announces_what_the_player_has_not_read_yet() {
        let news = News::default();
        news.announce(&Value::Null);
        news.announce(&json!([notice(2, "🏝️ **托子的小警察农场 · 沙漠绿洲开了**", "**骆驼**来了 ⛲\n\n🐪\n- 每天能骑一次\n", true), notice(1, "欢迎", "", false)]));
        assert_eq!(unread(&news), 0, "whoever starts the app for the first time knows the game already");
        let first = Notice { id: 2, at: 1002, read: true, title: "沙漠绿洲开了".into(), lines: vec!["骆驼来了".into(), String::new(), "- 每天能骑一次".into()] };
        assert_eq!(notices(&news)[0], first);
        let later = json!([notice(4, "赛骆驼", "", true), notice(3, "换时间", "", false), notice(2, "沙漠绿洲开了", "", true)]);
        news.announce(&later);
        news.announce(&later);
        let known = news.lock();
        assert_eq!(known.notices.iter().map(|notice| (notice.id, notice.read)).collect::<Vec<_>>(), [(4, false), (3, false), (2, true), (1, true)]);
        drop(known);
        assert_eq!(unread(&news), 2, "the game forgets what is new once anybody opens its page");
        news.set_read();
        assert_eq!(unread(&news), 0);
    }

    #[test]
    fn every_farm_passes_on_the_rules() {
        let news = News::default();
        let state: bot::State = Arc::new(Mutex::new(bot::Shared { news: news.clone(), ..Default::default() }));
        let bot = bot::Bot::new(state).unwrap();
        bot.apply(&json!({"me": {"plots": []}, "ver": {"catalog": "r1"}, "catalog": {"feed_price": 3, "items": []}}));
        bot.apply(&json!({"me": {"plots": []}}));
        assert_eq!(news.lock().offered["feed_price"], 3, "not every answer repeats them");
    }

    #[test]
    fn goes_on_after_a_restart() {
        let file = std::env::temp_dir().join(format!("farm-helper-news-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let (site, address) = site();
        site.lock().unwrap().publish("aa11", OLD, FIRST, "Tue, 29 Dec 2026 20:00:00 GMT");
        let news = News::read(file.clone());
        news.offer("r1", &json!({"feed_price": 1}));
        watcher(address.clone(), &news).look();

        // The game is updated while the app does not run.
        site.lock().unwrap().publish("bb22", NEW, SECOND, "Thu, 31 Dec 2026 08:00:00 GMT");
        let news = News::read(file.clone());
        news.offer("r2", &json!({"feed_price": 3}));
        news.announce(&json!([notice(1, "欢迎", "", true)]));
        watcher(address.clone(), &news).look();
        assert_eq!((unread(&news), told(&news)[0].rules.len(), told(&news)[0].page.names.len()), (1, 1, 1));
        let updates = told(&news);
        let news = News::read(file.clone());
        assert_eq!((unread(&news), told(&news), notices(&news).len()), (1, updates, 1));
        news.set_read();
        assert_eq!(unread(&News::read(file.clone())), 0, "nothing is told twice");

        // Whatever cannot be compared is taken as it is.
        let mut other: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        (other["format"], other["scripts"]) = (json!(0), json!([]));
        for saved in [other.to_string(), "{damaged".into()] {
            std::fs::write(&file, saved).unwrap();
            let news = News::read(file.clone());
            watcher(address.clone(), &news).look();
            assert_eq!((unread(&news), updated(&news)), (0, 1_798_644_983));
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn keeps_only_the_latest() {
        let (site, watcher, news) = before_the_update();
        for day in 1..=25 {
            news.offer(&format!("r{day}"), &json!({"feed_price": day + 1}));
            let time = format!("{day:02} Jan 2027 10:00:00 GMT");
            site.lock().unwrap().publish(&format!("d{day}"), OLD, &format!("Mon, {time}"), &format!("Mon, {}", time.replace("10:", "11:")));
            watcher.look();
        }
        assert_eq!((told(&news).len(), told(&news)[0].rules[0].as_str()), (KEPT, "饲料价：25 → 26"));
    }
}

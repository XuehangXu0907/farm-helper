//! The languages of the window.
//!
//! The game, the app and its log speak Chinese. For the other languages the words are exchanged right before they are
//! shown, so the switches, the log and the accounts work the same in all of them.
//!
//! Each line of the tables has a Chinese text, the English and the Korean one. Holes stand for what differs from time to
//! time: `{}` for other words of the tables, `{#}` for a number, and `{=}` for the name of a player, which stays as it
//! is. A translation takes them in the same order, or by their place like `{2}`.

use crate::bot;
use crate::home;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

/// What the app is called.
pub const APP: &str = "农场助手";
const FILE: &str = "language.json";
const TABLES: [&str; 3] = [include_str!("lang/app.txt"), include_str!("lang/game.txt"), include_str!("lang/names.txt")];
/// Marks that divide a text, the strongest first, and what stands there in the other languages.
const MARKS: [(&str, &str); 8] =
    [("\n", "\n"), ("；", "; "), ("。", ". "), ("：", ": "), ("，", ", "), ("、", ", "), (" · ", " · "), ("   ", "   ")];
/// Korean words that depend on whether the word before them ends with a consonant or with a vowel.
const PARTICLES: [(&str, &str); 5] = [("을", "를"), ("이", "가"), ("은", "는"), ("과", "와"), ("으로", "로")];
const KEPT: usize = 5000; // Translations that are remembered, because the window asks for them many times a second

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    Chinese,
    English,
    Korean,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Chinese, Self::English, Self::Korean];

    /// What its speakers call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Chinese => "中文",
            Self::English => "English",
            Self::Korean => "한국어",
        }
    }
}

#[cfg(not(test))]
mod chosen {
    use super::Language;
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

    static CHOSEN: AtomicU8 = AtomicU8::new(0);

    pub fn language() -> Language {
        Language::ALL[CHOSEN.load(Relaxed) as usize]
    }

    /// Everything that is shown from now on is in this language.
    pub fn choose(language: Language) {
        CHOSEN.store(language as u8, Relaxed);
    }
}

/// Tests run side by side, so there every thread has its own language.
#[cfg(test)]
mod chosen {
    use super::Language;
    use std::cell::Cell;

    thread_local!(static CHOSEN: Cell<Language> = const { Cell::new(Language::Chinese) });

    pub fn language() -> Language {
        CHOSEN.get()
    }

    pub fn choose(language: Language) {
        CHOSEN.set(language);
    }
}

pub use chosen::{choose, language};

/// Takes the language that was chosen before.
pub fn start() {
    let saved = std::fs::read_to_string(home::file(FILE)).ok().and_then(|text| serde_json::from_str(&text).ok());
    choose(saved.unwrap_or_else(|| {
        let language = first(bot::was_used(), unsafe { GetUserDefaultUILanguage() });
        // From the second start on, the app was used before. Without the file it would speak Chinese then.
        let _ = save(language);
        language
    }));
}

pub fn save(language: Language) -> Result<(), String> {
    let text = serde_json::to_string(&language).map_err(|e| e.to_string())?;
    home::save(FILE, &text)
}

/// The language for the first start: the one of Windows, unless the app was used before there was a choice.
fn first(used: bool, windows: u16) -> Language {
    match windows & 0x3ff {
        _ if used => Language::Chinese,
        0x04 => Language::Chinese,
        0x12 => Language::Korean,
        _ => Language::English,
    }
}

/// The text in the language of the window.
pub fn say(text: &str) -> String {
    static BOOKS: [OnceLock<Book>; 2] = [const { OnceLock::new() }; 2];
    thread_local!(static SAID: RefCell<[HashMap<String, String>; 2]> = RefCell::default());
    let language = language();
    let Some(other) = (language as usize).checked_sub(1).filter(|_| text.chars().any(|c| !c.is_ascii())) else {
        return text.to_owned();
    };
    SAID.with_borrow_mut(|said| {
        let said = &mut said[other];
        if let Some(meaning) = said.get(text) {
            return meaning.clone();
        }
        if said.len() >= KEPT {
            said.clear();
        }
        let meaning = BOOKS[other].get_or_init(|| Book::read(&TABLES, language)).say(text);
        said.insert(text.to_owned(), meaning.clone());
        meaning
    })
}

/// The text in the language of the window, for words that go on with a sentence.
pub fn go_on(text: &str) -> String {
    let said = say(text);
    let mut chars = said.chars();
    chars.next().into_iter().flat_map(char::to_lowercase).chain(chars).collect()
}

/// The name of a champion on the page. The game's own word for most of them is the English name without spaces and signs.
pub fn champion(word: &str) -> Option<&'static str> {
    static NAMES: OnceLock<HashMap<String, &str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let mut names = HashMap::new();
        for line in TABLES[2].lines().skip_while(|line| *line != "# Champions") {
            let mut columns = line.split(" | ");
            let Some((name, english)) = columns.next().zip(columns.next()) else { continue };
            let word = english.chars().filter(char::is_ascii_alphabetic).collect::<String>().to_ascii_lowercase();
            names.entry(word).or_insert(name); // Somebody with two names has the one of the page first
        }
        names
    });
    names.get(word).copied()
}

fn is_chinese(chr: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&chr)
}

pub fn count_chinese(text: &str) -> usize {
    text.chars().filter(|chr| is_chinese(*chr)).count()
}

#[derive(Clone, Copy)]
enum Hole {
    Words,
    Number,
    Name,
}

impl Hole {
    /// Few names have a mark that divides a text, so only `any_name` allows it.
    fn takes(self, text: &str, any_name: bool) -> bool {
        match self {
            // Words belong to one part of a sentence, so that no translation pulls apart what follows.
            Hole::Words => !text.trim().is_empty() && !text.contains(['\n', '；', '。', '：', '，', '（', '）']),
            Hole::Number => {
                let digits = text.trim_start_matches(['+', '-']);
                digits.starts_with(|c: char| c.is_ascii_digit()) && digits.chars().all(|c| c.is_ascii_digit() || ",.:".contains(c))
            }
            Hole::Name => !text.is_empty() && (any_name || !text.contains(['\n', '；', '。', '：', '（', '）'])),
        }
    }
}

/// A text with holes and its translation.
struct Frame {
    /// The words before, between and behind the holes.
    words: Vec<&'static str>,
    holes: Vec<Hole>,
    has_name: bool,
    /// How many Chinese characters stand outside of the holes.
    known: usize,
    meaning: &'static str,
}

impl Frame {
    fn read(text: &'static str, meaning: &'static str) -> Self {
        let (mut words, mut holes, mut rest) = (Vec::new(), Vec::new(), text);
        while let Some((before, (mark, after))) = rest.split_once('{').and_then(|(before, hole)| Some((before, hole.split_once('}')?))) {
            words.push(before);
            holes.push(match mark {
                "#" => Hole::Number,
                "=" => Hole::Name,
                _ => Hole::Words,
            });
            rest = after;
        }
        words.push(rest);
        let has_name = holes.iter().any(|hole| matches!(hole, Hole::Name));
        Self { known: words.iter().map(|word| count_chinese(word)).sum(), has_name, words, holes, meaning }
    }

    /// What stands in the holes, if the text has this form.
    fn fit<'t>(&self, text: &'t str, any_name: bool) -> Option<Vec<&'t str>> {
        fit(&self.words[1..], &self.holes, text.strip_prefix(self.words[0])?, any_name)
    }
}

fn fit<'t>(words: &[&str], holes: &[Hole], text: &'t str, any_name: bool) -> Option<Vec<&'t str>> {
    let ((hole, holes), (word, words)) = holes.split_first().zip(words.split_first())?;
    if holes.is_empty() {
        return text.strip_suffix(word).filter(|inside| hole.takes(inside, any_name)).map(|inside| vec![inside]);
    }
    let mut ends: Vec<usize> = text.match_indices(word).map(|(at, _)| at).filter(|at| hole.takes(&text[..*at], any_name)).collect();
    // The words behind a name can also be a part of it.
    if matches!(hole, Hole::Name) {
        ends.reverse();
    }
    ends.into_iter().find_map(|at| {
        let mut found = fit(words, holes, &text[at + word.len()..], any_name)?;
        found.insert(0, &text[..at]);
        Some(found)
    })
}

/// A translation, and how many Chinese characters are left because nobody translated them.
type Said = (String, usize);
/// The translations of all parts of a text that were looked at so far.
type Parts<'t> = HashMap<&'t str, Said>;

/// The words of one language.
struct Book {
    language: Language,
    /// Texts without holes.
    words: HashMap<&'static str, &'static str>,
    /// The ones that say the most come first.
    frames: Vec<Frame>,
}

impl Book {
    fn read(tables: &[&'static str], language: Language) -> Self {
        let mut book = Self { language, words: HashMap::new(), frames: Vec::new() };
        for line in tables.iter().flat_map(|table| table.lines()) {
            let mut columns = line.split(" | ");
            let Some((text, meaning)) = columns.next().zip(columns.nth(language as usize - 1)) else { continue };
            if text.contains('{') {
                book.frames.push(Frame::read(text, meaning));
            } else {
                book.words.insert(text, meaning);
            }
        }
        book.frames.sort_by_cached_key(|frame| std::cmp::Reverse((frame.known, frame.words.concat().len())));
        book
    }

    fn say(&self, text: &str) -> String {
        let (said, left) = self.translate(text, &mut HashMap::new());
        let changed = said != text || left < count_chinese(text);
        if self.language == Language::English && changed { with_capitals(&said) } else { said }
    }

    fn translate<'t>(&self, text: &'t str, parts: &mut Parts<'t>) -> Said {
        if let Some(said) = parts.get(text) {
            return said.clone();
        }
        let core = text.trim();
        let said = if core.len() < text.len() && !core.is_empty() {
            let before = &text[..text.len() - text.trim_start().len()];
            let (said, left) = self.translate(core, parts);
            (format!("{before}{said}{}", &text[before.len() + core.len()..]), left)
        } else if let Some(meaning) = self.words.get(text) {
            ((*meaning).to_owned(), 0)
        } else if text.is_ascii() {
            (text.to_owned(), 0)
        } else {
            self.work_out(text, parts)
        };
        parts.insert(text, said.clone());
        said
    }

    /// Puts together the translation of a text that is not in the tables as a whole.
    fn work_out<'t>(&self, text: &'t str, parts: &mut Parts<'t>) -> Said {
        let unknown = count_chinese(text);
        let mut best = (text.to_owned(), unknown);
        for any_name in [false, true] {
            for frame in self.frames.iter().filter(|frame| !any_name || frame.has_name) {
                let Some(found) = frame.fit(text, any_name) else { continue };
                let said = self.fill(frame, &found, parts);
                if said.1 == 0 {
                    return said;
                }
                // A single character is not enough to know what is meant.
                if frame.known > 1 && said.1 < best.1 {
                    best = said;
                }
            }
            if any_name {
                break;
            }
            if let Some(said) = self.apart(text, parts).filter(|said| said.1 < best.1 || unknown == 0) {
                best = said;
            }
            if best.1 == 0 {
                break;
            }
        }
        best
    }

    /// Divides the text at its strongest mark, where the most of it can be translated, or before the brackets at its end.
    fn apart<'t>(&self, text: &'t str, parts: &mut Parts<'t>) -> Option<Said> {
        let mut join = |before: &'t str, mark: &str, after: &'t str, end: &str| {
            let (before, after) = (self.translate(before, parts), self.translate(after, parts));
            (format!("{}{mark}{}{end}", before.0, after.0), before.1 + after.1)
        };
        let mut best: Option<Said> = None;
        if let Some((mark, other)) = MARKS.iter().find(|(mark, _)| outside(text, mark).next().is_some()) {
            for at in outside(text, mark) {
                let after = &text[at + mark.len()..];
                let said = join(&text[..at], if after.is_empty() { other.trim_end_matches(' ') } else { other }, after, "");
                if said.1 == 0 {
                    return Some(said);
                }
                best = best.filter(|best| best.1 <= said.1).or(Some(said));
            }
        }
        if let Some((before, inside)) = text.strip_suffix('）').and_then(|text| text.split_once('（')) {
            let open = if before.is_empty() || self.language == Language::Korean { "(" } else { " (" };
            let said = join(before, open, inside, ")");
            best = best.filter(|best| best.1 <= said.1).or(Some(said));
        }
        best
    }

    fn fill<'t>(&self, frame: &Frame, found: &[&'t str], parts: &mut Parts<'t>) -> Said {
        let mut left = 0;
        let mut value = |(text, hole): (&&'t str, &Hole)| match hole {
            Hole::Words => {
                let (said, unknown) = self.translate(text.trim(), parts);
                left += unknown;
                said
            }
            _ => (*text).to_owned(),
        };
        let values: Vec<String> = found.iter().zip(&frame.holes).map(&mut value).collect();
        let mut pieces = frame.meaning.split('{');
        let mut said = pieces.next().unwrap_or_default().to_owned();
        for (i, piece) in pieces.enumerate() {
            let (place, words) = piece.split_once('}').unwrap_or(("", piece));
            let value = place.parse::<usize>().map_or(values.get(i), |place| values.get(place - 1)).map_or("", String::as_str);
            if let Some(before) = said.strip_suffix("a(n) ") {
                said = before.to_owned() + if value.starts_with(['a', 'e', 'i', 'o', 'u']) { "an " } else { "a " };
            }
            said += value;
            said += &match self.language {
                Language::Korean => with_particle(value, words),
                _ => words.replace("(s)", if value == "1" { "" } else { "s" }),
            };
        }
        (said, left)
    }
}

/// Where a mark stands outside of brackets.
fn outside<'t>(text: &'t str, mark: &'t str) -> impl Iterator<Item = usize> + 't {
    let mut depth = 0;
    text.char_indices().filter_map(move |(at, chr)| {
        match chr {
            '（' => depth += 1,
            '）' => depth -= 1,
            _ => {}
        }
        (depth == 0 && text[at..].starts_with(mark)).then_some(at)
    })
}

/// The words after a value. They start with both forms of a particle, like 을/를, when it depends on the value.
fn with_particle(value: &str, words: &str) -> String {
    let both = PARTICLES.iter().find_map(|(closed, open)| Some((closed, open, words.strip_prefix(closed)?.strip_prefix('/')?.strip_prefix(open)?)));
    let Some((closed, open, rest)) = both else { return words.to_owned() };
    // The number of the last consonant in the order of the alphabet. 8 is the L, which counts as a vowel before 로.
    let last = match value.chars().next_back() {
        Some(chr @ '가'..='힣') => Some((chr as u32 - '가' as u32) % 28),
        Some(chr) => chr.to_digit(10).map(|digit| [21, 8, 0, 16, 0, 0, 1, 8, 8, 0][digit as usize]),
        None => None,
    };
    match last {
        Some(0) => format!("{open}{rest}"),
        Some(8) if *open == "로" => format!("{open}{rest}"),
        Some(_) => format!("{closed}{rest}"),
        None => format!("{closed}({open}){rest}"),
    }
}

/// Starts every sentence and every entry of a list with a capital letter.
fn with_capitals(text: &str) -> String {
    let (mut start, mut last) = (true, '\n');
    let mut capital = |chr: char| {
        start |= last == '\n' || chr == ' ' && ['.', ' '].contains(&last);
        let shown = if start { chr.to_ascii_uppercase() } else { chr };
        start &= !chr.is_alphanumeric() && chr != ',';
        last = chr;
        shown
    };
    text.chars().map(&mut capital).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::{BTreeSet, HashSet};

    const WORDS: &str = "
# What the tests know
面包 | bread | 빵
胡萝卜 | carrot | 당근
番茄 | tomato | 토마토
鸡蛋 | egg | 달걀
收获 | harvest | 수확
偷菜 | steal | 서리
卖给别人 | sell | 팔기
收了 {} | got {} | {} 거둠
{} ×{#} | {} ×{} | {} {}개
升到 {#} 级，奖励 {#} 金币 | reached level {}, {} gold as a reward | 레벨 {} 달성, 보상 {}골드
{#} 级，{} | level {}: {} | 레벨 {}: {}
从 {=} 家偷了 {#} 个{} | {3} ×{2} from {1} | {1} 농장에서 {3} {2}개
做{} | make {} | {} 만들기
没有{}了 | no {} left | {}이/가 없음
改回{} | back to {} | {}으로/로 되돌림
偷了 {#} 次 | {} time(s) | {}번
今天用完了。明天再来 | used up today. Try again tomorrow | 오늘은 다 씀. 내일 다시
偷成 {#} 次，共 {#} 个 | {2} item(s) in {1} theft(s) | {}번 서리해 모두 {}개
{}后去偷 {=} | {2} is next in {1} | {1} 후 {2}에서 서리
帮{=}的{}浇了水 | watered {2} of {1} | {}의 {}에 물 줌
捡到一个{} | found a(n) {} | {} 주움
{#} 恢复 | full again at {} | {}에 회복
{#} 分钟 | {} min | {}분
";

    fn in_english(text: &str) -> String {
        Book::read(&[WORDS], Language::English).say(text)
    }

    fn in_korean(text: &str) -> String {
        Book::read(&[WORDS], Language::Korean).say(text)
    }

    #[test]
    fn exchanges_words_and_what_stands_between_them() {
        assert_eq!((in_english("面包"), in_korean("面包")), ("Bread".into(), "빵".into()));
        assert_eq!((in_english("收了 胡萝卜 ×3"), in_korean("收了 胡萝卜 ×3")), ("Got carrot ×3".into(), "당근 3개 거둠".into()));
        assert_eq!(in_english("5 级，胡萝卜"), "Level 5: carrot", "a sentence starts with a capital letter");
        assert_eq!(in_english(" 面包  "), " Bread  ", "the space around it stays");
        assert_eq!(in_english("今天用完了。明天再来"), "Used up today. Try again tomorrow");
        assert_eq!(in_english("面包   番茄 ×2"), "Bread   Tomato ×2", "so does each entry of a list");
        assert_eq!((in_english("1.3.1"), in_english("")), ("1.3.1".into(), String::new()));
    }

    #[test]
    fn takes_a_long_text_apart() {
        let entry = "收获：收了 胡萝卜 ×3、面包 ×2；升到 5 级，奖励 35 金币";
        assert_eq!(in_english(entry), "Harvest: got carrot ×3, bread ×2; reached level 5, 35 gold as a reward");
        assert_eq!(in_korean(entry), "수확: 당근 3개, 빵 2개 거둠; 레벨 5 달성, 보상 35골드");
        assert_eq!(in_english("卖给别人（胡萝卜 ×3，面包）：没有鸡蛋了。\n面包"), "Sell (carrot ×3, bread): no egg left.\nBread");
        assert_eq!(in_english("，面包"), ", bread");
    }

    #[test]
    fn keeps_together_what_belongs_together() {
        let stolen = "鸡蛋，偷成 3 次，共 12 个，5 分钟后去偷 甲，乙";
        assert_eq!(in_english(stolen), "Egg, 12 items in 3 thefts, 甲，乙 is next in 5 min");
        assert_eq!(in_korean(stolen), "달걀, 3번 서리해 모두 12개, 5분 후 甲，乙에서 서리");
        assert_eq!(in_korean("面包（鸡蛋 ×2）"), "빵(달걀 2개)", "Korean has no space there");
        assert_eq!(in_english("16:05 恢复"), "Full again at 16:05");
        assert_eq!(["捡到一个面包", "捡到一个鸡蛋"].map(in_english), ["Found a bread", "Found an egg"]);
    }

    #[test]
    fn the_name_of_a_player_stays_as_it_is() {
        assert_eq!(in_english("偷菜：从 面包 家偷了 2 个胡萝卜"), "Steal: carrot ×2 from 面包");
        assert_eq!(in_korean("偷菜：从 你好，面包：1 家偷了 2 个胡萝卜"), "서리: 你好，面包：1 농장에서 당근 2개");
        assert_eq!(in_english("帮我的面包的胡萝卜浇了水"), "Watered carrot of 我的面包", "the name goes as far as possible");
    }

    #[test]
    fn what_nobody_translated_stays_chinese() {
        assert_eq!(in_english("收了 新菜 ×3、面包 ×1"), "Got 新菜 ×3, bread ×1");
        assert_eq!(in_english("天上掉下来新菜"), "天上掉下来新菜");
        assert_eq!(in_english("做新菜"), "做新菜", "a single character is not enough to know what is meant");
        assert_eq!(in_english("收获：新的消息，面包"), "Harvest: 新的消息, bread");
    }

    #[test]
    fn small_words_fit_what_stands_before_them() {
        let missing = ["面包", "番茄", "鸡蛋"].map(|item| in_korean(&format!("没有{item}了")));
        assert_eq!(missing, ["빵이 없음", "토마토가 없음", "달걀이 없음"]);
        let back = ["面包", "番茄", "鸡蛋", "3", "7", "9", "PY"].map(|item| in_korean(&format!("改回{item}")));
        assert_eq!(back, ["빵으로 되돌림", "토마토로 되돌림", "달걀로 되돌림", "3으로 되돌림", "7로 되돌림", "9로 되돌림", "PY으로(로) 되돌림"]);
        assert_eq!(["偷了 1 次", "偷了 11 次"].map(in_english), ["1 time", "11 times"]);
    }

    fn is_korean(chr: char) -> bool {
        ('가'..='힣').contains(&chr)
    }

    /// The lines of all tables with their three columns.
    fn lines() -> Vec<Vec<&'static str>> {
        let lines = TABLES.iter().flat_map(|table| table.lines()).filter(|line| !line.is_empty() && !line.starts_with('#'));
        lines.map(|line| line.split(" | ").collect()).collect()
    }

    #[test]
    fn every_line_has_all_languages_with_the_same_holes() {
        let mut seen = HashSet::new();
        assert!(lines().len() > 1000, "there is much to say");
        for line in lines() {
            let [chinese, english, korean] = line[..] else { panic!("{line:?}") };
            assert!(chinese.chars().any(is_chinese) || chinese.contains('{'), "{chinese}");
            assert!(!english.is_empty() && !english.chars().any(|c| is_chinese(c) || is_korean(c) || "，。：；（）、？！".contains(c)), "{english}");
            assert!(!korean.is_empty() && !korean.chars().any(|c| is_chinese(c) || "，。：；（）、？！".contains(c)), "{korean}");
            assert!(seen.insert(chinese), "{chinese} is there twice");
            let holes = chinese.matches('{').count();
            for meaning in [english, korean] {
                let mut used: Vec<&str> = meaning.split('{').skip(1).map(|rest| rest.split_once('}').unwrap().0).collect();
                used.sort_unstable();
                let ordered: Vec<String> = (1..=holes).map(|i| i.to_string()).collect();
                assert!(used.iter().all(|mark| mark.is_empty()) && used.len() == holes || used == ordered, "{chinese}: {meaning}");
            }
        }
    }

    /// Every text in quotation marks, without comments and tests.
    fn quoted(source: &str) -> Vec<String> {
        let source = source.replace("\r\n", "\n");
        let source = ["mod ", "pub(crate) mod "].iter().fold(&source[..], |source, tests| source.split(&format!("\n#[cfg(test)]\n{tests}")).next().unwrap());
        let (mut found, mut chars) = (Vec::new(), source.chars().peekable());
        while let Some(chr) = chars.next() {
            match chr {
                '/' if chars.peek() == Some(&'/') => while chars.next().is_some_and(|c| c != '\n') {},
                '\'' if chars.peek() == Some(&'"') => drop(chars.next()),
                '"' => {
                    let mut text = String::new();
                    while let Some(chr) = chars.next().filter(|c| *c != '"') {
                        match (chr, chars.peek()) {
                            ('\\', Some('\n')) => while chars.next_if(|c| c.is_whitespace()).is_some() {},
                            ('\\', _) => text.push(if chars.next() == Some('n') { '\n' } else { '"' }),
                            _ => text.push(chr),
                        }
                    }
                    found.push(text);
                }
                _ => {}
            }
        }
        found
    }

    /// The text with all that the app could write into its holes: a number, an amount of gold or a time.
    fn filled(text: &str) -> Vec<String> {
        let mut parts = text.split('{');
        let start = vec![parts.next().unwrap().to_owned()];
        parts.fold(start, |all, part| {
            let rest = part.split_once('}').map_or("", |(_, rest)| rest);
            all.iter().flat_map(|before| ["1", "1 金币", "明天"].map(|value| format!("{before}{value}{rest}"))).collect()
        })
    }

    /// Texts that are only looked for in the log or on the page of the game, or that get their other half before they are shown.
    const NOT_SHOWN: [&str; 52] = [
        "刚熟", "卖给", "卖给 ", "挖矿：{ate}{place}{found}", " 金币", " 金", "先押 ", "退回 ",
        "；升到", "升到 ", "升到 {} 级，奖励 ", "{}（花了 {taken} 金币）{}", "{catch}（鱼饵花了 {gold} 金币）{rest}", "{}（得 {} 金币）{}", "卖了 ", "鱼王", " 拉上来了", "从 ", " 家偷了 ", " 个",
        "先给更赚的单", "今天的额度{limit}，{}恢复后交", "小", "一般", "赚头{small}，占 {:.0} 点额度只多赚 {gain:.0} 金币", "领奖励（",
        "全服交了 {}/{} 个，交满后发奖{share}", "买 {count} 份 ", "{}后{}", "再喂", "能收", "{}长大 {}/{}，{detail}", "{}在产房里", "放{}配 ",
        "用{hero}打赢{level}{won}，用时 {time}", "用{hero}在{level}坚持了 {time}{won}", "，通关的英雄 {won}/{}", "用{hero}打{level}", "{RIFT}：结算了没打完的一局{}",
        "买母的 ", "买公的 ", "训练 ", "一共偷成 {}。被咬和没偷到的不算", "挖宝大赛：第 {rank} 名{prize}", "下载", "桌面",
        "农场暂时连不上", "托子的小警察农场 · ", "徽记", "{coin}换（{goods}）", "{price} 枚{token}换 1 张，有 {owned} 枚", "先用 {price} 枚{token}换寻宝鼹鼠，有 {owned} 枚",
    ];

    #[test]
    fn everything_that_the_app_says_is_translated() {
        let books = [Language::English, Language::Korean].map(|language| Book::read(&TABLES, language));
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let files = |folder| std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path()).filter(|path| path.extension().is_some_and(|e| e == "rs"));
        let (mut missing, mut unused) = (Vec::new(), HashSet::from(NOT_SHOWN));
        for file in files(folder.clone()).chain(files(folder.join("ui"))).filter(|file| !file.ends_with("tests.rs") && !file.ends_with("lang.rs")) {
            // Programs for the page of the game are not shown.
            let texts = quoted(&std::fs::read_to_string(&file).unwrap()).into_iter().filter(|text| !text.contains("document."));
            for text in texts.filter(|text| text.contains(is_chinese)) {
                let said = |book: &Book| filled(&text).iter().any(|text| !book.say(text).contains(is_chinese));
                if !unused.remove(text.as_str()) && !NOT_SHOWN.contains(&text.as_str()) && !books.iter().all(said) {
                    missing.push(format!("{}: {text}", file.file_name().unwrap().to_string_lossy()));
                }
            }
        }
        assert!(missing.is_empty(), "{} texts:\n{}", missing.len(), missing.join("\n"));
        assert!(unused.is_empty(), "nobody says {unused:?}");
    }

    /// Lines of the log and of the pages, with names that nobody has.
    const LINES: [(&str, &str, &str); 86] = [
        ("镇民委托（莫甘娜）：莫甘娜给了你 91 金币、24 经验；莫甘娜送了你肥料 ×3", "Errand (Morgana): Morgana gave you 91 gold, 24 XP; Morgana gave you fertilizer ×3", "마을 의뢰(모르가나): 모르가나에게서 91골드 받음, 경험치 24; 모르가나에게서 비료 3개 받음"),
        ("镇民：跟 9 个人说了话，送了 洋葱 ×5、小麦 ×4，好感 +31，得 拉克丝碎片 ×1、肥料 ×3", "Townspeople: talked to 9 people, gave onion ×5, wheat ×4, 31 more affection, got Lux shards ×1, fertilizer ×3", "마을 사람: 9명과 이야기함, 양파 5개, 밀 4개 선물함, 호감도 +31, 럭스 조각 1개, 비료 3개 획득"),
        ("好感 7，再有 5 点送艾克碎片 ×1。喜欢南瓜", "Affection 7, Ekko shards ×1 for 5 more. Likes pumpkin", "호감도 7, 5점 더 모으면 에코 조각 1개. 호박 좋아함"),
        ("好感 13，再有 9 点送动物零食 ×5、金鱼饵 ×3。喜欢南瓜、番茄", "Affection 13, animal treats ×5, golden bait ×3 for 9 more. Likes pumpkin, tomato", "호감도 13, 9점 더 모으면 동물 간식 5개, 황금 미끼 3개. 호박, 토마토 좋아함"),
        ("试了 1/7 次。配成给 60 金币、4 个银轮和 1 瓶药剂", "1/7 tries used. Pays 60 gold, 4 silver wheels and 1 potion when it is right", "1/7번 시도함. 맞히면 60골드, 은바퀴 4개와 물약 1병"),
        ("盖好 2/6，正在盖彭斯卡泵站，进度 25%", "2/6 built, now the Penska pumping station, 25% done", "2/6 완공, 펜스카 펌프장 짓는 중, 진행도 25%"),
        ("买肥料：买了 5 个肥料（25 金币）", "Buy fertilizer: bought fertilizer ×5 (25 gold)", "비료 구매: 비료 5개 구매함(25골드)"),
        ("买动物：买了一只母蚯蚓（27 金币），记得喂饲料", "Buy animal: bought a female earthworm (27 gold), remember to give it feed", "동물 구매: 지렁이 암컷 구매함(27골드), 사료 주는 것 잊지 말기"),
        ("买缺的货（羊毛 ×2，112 金币）：买了 小满 的 2 个羊毛，花了 112 金币", "Buy missing goods (wool ×2, 112 gold): bought wool ×2 from 小满, for 112 gold", "부족한 물건 구매(양털 2개, 112골드): 小满에게서 양털 2개 구매함, 112골드 씀"),
        ("交订单：交了提莫的单子，拿到 121 金币", "Deliver order: delivered the order for Teemo, got 121 gold", "주문 납품: 티모 주문을 납품함, 121골드 받음"),
        ("做番茄酱：开始做番茄酱 ×2", "Make ketchup: started to make ketchup ×2", "케첩 만들기: 케첩 2개 만들기 시작함"),
        ("健身：耐力练到第 3 级：体力上限 +10（花了 300 金币）", "Gym: endurance trained to level 3: energy limit +10 (for 300 gold)", "체육관: 지구력 훈련으로 레벨 3 달성: 최대 체력 +10(300골드 씀)"),
        ("偷菜：从 小满 家偷了 2 个可可；升到 5 级，奖励 35 金币", "Steal: cocoa ×2 from 小满; reached level 5, 35 gold as a reward", "서리: 小满 농장에서 카카오 2개; 레벨 5 달성, 보상 35골드"),
        ("偷菜：被 小满 家的看门狗咬住，这次什么都没偷到", "Steal: bitten by the watchdog of 小满, got nothing this time", "서리: 小满 농장의 경비견에게 물림, 이번에는 빈손"),
        ("出错：收获：农场暂时连不上，过一会儿再试", "Error: harvest: the farm cannot be reached right now, try again in a while", "오류: 수확: 지금은 농장에 연결할 수 없음, 잠시 후 다시 시도"),
        ("加好友 小满：申请发给 小满 了", "Add friend 小满: request sent to 小满", "친구 추가 小满: 小满에게 신청 보냄"),
        ("做面包（有人求购）：开始做面包 ×2", "Make bread (for a buy request): started to make bread ×2", "빵 만들기(구매 요청용): 빵 2개 만들기 시작함"),
        ("卖给 小满（鹅绒 ×2，到手 56 金币）：卖给 小满 2 个鹅绒，到手 56 金币", "Sell to 小满 (goose down ×2, 56 gold after the fee): sold goose down ×2 to 小满, 56 gold after the fee", "小满에게 판매(거위 솜털 2개, 실수령 56골드): 小满에게 거위 솜털 2개 판매함, 실수령 56골드"),
        ("大鱼：少见 桃花鱼 0.39 kg · 卖了 12 金图鉴新收录+3 分", "Big fish: uncommon peach blossom fish 0.39 kg · sold for 12 gold, new in the fish book, 3 points", "대어: 고급 복사꽃 물고기 0.39 kg · 12골드에 판매, 도감에 새로 등록, 3점"),
        ("大鱼：深海鱼王 海怪巨鱿王 拉上来了 · 1,600 金 · 300 经验", "Big fish: landed kraken king, king of the deep sea · 1,600 gold · 300 XP", "대어: 심해의 왕 바다괴물 오징어왕 끌어올림 · 1,600골드 · 경험치 300"),
        ("钓鱼：钓到少见的鲶鱼（1.8 kg），卖了 4 金币，图鉴新收录；完成悬赏：20 金币、金鱼饵 ×2", "Fishing: caught an uncommon catfish (1.8 kg), sold for 4 gold, new in the fish book; bounty done: 20 gold, golden bait ×2", "낚시: 고급 메기 낚음(1.8 kg), 4골드에 판매, 도감에 새로 등록; 현상금 달성: 20골드, 황금 미끼 2개"),
        ("钓鱼：钓上来一个烂木头……（鱼饵花了 3 金币）", "Fishing: pulled up a rotten wood… (bait cost 3 gold)", "낚시: 썩은 나무 낚음…(미끼값 3골드)"),
        ("帮浇水：帮小满的小麦浇了水", "Water: watered wheat of 小满", "물주기: 小满의 밀에 물 줌"),
        ("幼崽进牧场：2星公魔沼蛙幼崽住进牧场了，能陪你 12 天", "Young to the ranch: a young male gromp of 2 stars moved to the ranch, stays for 12 days", "새끼를 목장으로: 별 2개 새끼 심술두꺼비 수컷이 목장에 들어옴, 12일 동안 함께함"),
        ("打扫：扫了 3 坨，得到肥料 ×3", "Clean: swept up 3, got fertilizer ×3", "청소: 3덩이 치움, 비료 3개 얻음"),
        ("拉屎 小满：在小满家拉了一坨", "Poop at 小满: left one at 小满", "똥 싸기 小满: 小满네 집에 한 덩이 쌈"),
        ("挖矿：吃了 7 个面包，挖了第 6、26、81 层，得 紫水晶 ×3、99 金币", "Mining: ate bread ×7, dug on levels 6, 26, 81, got amethyst ×3, 99 gold", "채굴: 빵 7개 먹음, 6, 26, 81층에서 캠, 자수정 3개, 99골드 획득"),
        ("挖矿：挖了第 6 层，什么也没挖到", "Mining: dug on level 6, found nothing", "채굴: 6층에서 캠, 아무것도 못 캠"),
        ("挖矿：吃了 2 个面包，从第 1 层挖到第 12 层，得 石头 ×30、煤 ×7、58 金币", "Mining: ate bread ×2, from level 1 down to level 12, got stone ×30, coal ×7, 58 gold", "채굴: 빵 2개 먹음, 1층부터 12층까지, 돌 30개, 석탄 7개, 58골드 획득"),
        ("捐博物馆：捐给博物馆：小麦、胡萝卜、番茄 等 5 件", "Donate to the museum: donate to the museum: wheat, carrot, tomato and more, 5 in all", "박물관 기증: 박물관에 기증: 밀, 당근, 토마토 등 5개"),
        ("换掉赚头小的订单（占 40 点额度，只多赚 12 金币）：已放弃这一单，下一单 30 分钟后来", "Swap an order that earns little (only 12 gold more for 40 points of the limit): dropped this order, the next one comes in 30 min", "벌이가 적은 주문 교체(한도 40점에 12골드만 더 벎): 이 주문은 그만둠, 다음 주문은 30분 후에 옴"),
        ("求购（鹅绒 ×2，每个 26 金币）：挂出去了：收 2 个鹅绒，一个 26 金币（先押 52 金币）", "Buy request (goose down ×2, 26 gold each): posted: buying goose down ×2, 26 gold each (52 gold as a deposit)", "구매 요청(거위 솜털 2개, 개당 26골드): 올림: 거위 솜털 2개 구매, 개당 26골드(보증금 52골드)"),
        ("潜水：捞到 珍珠 ×1、扇贝壳 ×2，氧气用完了，丢了一半，任务奖金 58 金币，今天还能下水 1 次", "Diving: brought up pearl ×1, scallop shell ×2, the oxygen ran out, half of it was lost, 58 gold for the task, 1 dive left today", "잠수: 진주 1개, 가리비 껍데기 2개 건짐, 산소가 떨어짐, 절반을 잃음, 임무 보상 58골드, 오늘 잠수 1번 남음"),
        ("解锁英雄（ahri）：用 阿狸碎片 4、万能碎片 36 解锁了阿狸", "Unlock heroes (ahri): unlocked Ahri with Ahri shards ×4, wild shards ×36", "영웅 잠금 해제(ahri): 아리 조각 4개, 만능 조각 36개로 아리 잠금 해제"),
        ("训练宠物：小猫升到 3 级：钓到稀有、史诗、传说的概率 +12%（花了 300 金币）", "Train pet: kitten reached level 3: 12% better chance of rare, epic and legendary fish (for 300 gold)", "펫 훈련: 아기 고양이 레벨 3 달성: 희귀, 영웅, 전설 물고기 확률 12% 증가(300골드 씀)"),
        ("配种（放豆浆，幼崽多一星）：两只鸡配上了，8 小时后生（花了 40 金币）", "Breed (放豆浆, one more star for the young): chicken pair mated, young after 8h (for 40 gold)", "교배(放豆浆, 새끼 별 하나 추가): 닭 두 마리 교배함, 8시간 후 출산(40골드 씀)"),
        ("领奖励（签到）：签到第 7 天，拿到 小麦 ×5，万能碎片 +3", "Claim reward (check-in): check-in day 7, got wheat ×5, 3 wild shards", "보상 받기(출석): 출석 7일째, 밀 5개 받음, 만능 조각 3개"),
        ("领奖励（本周活动）：丰收节第 2 档：100 金币、金鱼饵 ×2", "Claim reward (event of the week): harvest festival, tier 2: 100 gold, golden bait ×2", "보상 받기(이번 주 이벤트): 수확제 2단계: 100골드, 황금 미끼 2개"),
        ("领奖励（每日许愿）：许愿获得：动物零食 ×2", "Claim reward (daily wish): from the wishing fountain: animal treats ×2", "보상 받기(오늘의 소원): 소원 분수에서 받음: 동물 간식 2개"),
        ("施肥：给 1 块地施了肥，施肥效果已达上限", "Fertilize: fertilized 1 plot, this crop cannot go any faster", "비료 주기: 밭 1칸에 비료 줌, 이 작물은 더 앞당길 수 없음"),
        ("柯基叼回来", "Brought back by the corgi", "코기가 물어 옴"),
        ("23 个，每个 170 金币", "170 gold each, you have 23", "23개, 개당 170골드"),
        ("1 星，1 小时 40 分后能收，每分钟 0.31 金币", "1 star, ready in 1h 40m, 0.31 gold/min", "별 1개, 1시간 40분 후 완료, 분당 0.31골드"),
        ("有 0 个，1 个普通虫子做 4 个。不会钓到垃圾，鱼更重更值钱", "You have 0, takes common bugs ×1, makes 4. No junk, and fish are heavier and worth more", "0개 있음, 일반 곤충 1개로 4개 만듦. 잡동사니가 안 걸리고, 물고기가 더 무겁고 비쌈"),
        ("今天还有 1 次，氧气 57 秒，最深能到海草林", "1 left today, 57 s of oxygen, deepest place: kelp forest", "오늘 1번 남음, 산소 57초, 해초 숲까지 갈 수 있음"),
        ("挖宝大赛：挖了 320 下，开了 87 个宝箱（大 9 个，中 26 个，小 52 个），得 372 分，第 2 名", "Treasure contest: 320 digs, opened 87 chests (9 big, 26 medium, 52 small), 372 points, place 2", "보물찾기 대회: 320번 팜, 보물 상자 87개 엶(큰 것 9개, 중간 것 26개, 작은 것 52개), 372점, 2위"),
        ("挖宝大赛：第 2 名，奖 1,200 金币", "Treasure contest: place 2, 1,200 gold as a prize", "보물찾기 대회: 2위, 상금 1,200골드"),
        ("挖宝大赛：第 41 名，参与奖 肥料 ×3", "Treasure contest: place 41, fertilizer ×3 for taking part", "보물찾기 대회: 41위, 참가상 비료 3개"),
        ("装船：装好一箱松露，船长付了 480 金币；货船装满开走了，船长多给了 180 金币", "Load ship: loaded a crate of truffle, the captain paid 480 gold; the ship was full and left, the captain added 180 gold", "배에 싣기: 송로버섯 한 상자 실음, 선장이 480골드 지급; 화물선이 가득 차서 떠남, 선장이 180골드를 더 줌"),
        ("配种（放金蛋，幼崽多一星）：两只锋喙鸟配上了，12 小时后生（用了一个金蛋，保证升一星）（花了 60 金币）", "Breed (with golden egg, one more star for the young): raptor pair mated, young after 12h (with a golden egg, one more star for sure, for 60 gold)", "교배(황금알 넣음, 새끼 별 하나 추가): 칼날부리 두 마리 교배함, 12시간 후 출산(황금알 사용, 별 하나 확실히 추가, 60골드 씀)"),
        ("拉屎 小满：这家地上已经够多了，等主人扫一扫", "Poop at 小满: there are enough here already, wait until the owner sweeps", "똥 싸기 小满: 여기는 이미 충분함, 주인이 치울 때까지 기다리기"),
        ("交订单：今天的订单交满了，明天再来", "Deliver order: no more orders today, try again tomorrow", "주문 납품: 오늘 주문은 다 냈으니 내일 다시"),
        ("挖宝大赛进行中，还剩 5 分 11 秒", "Treasure contest running, 5 min 11 s left", "보물찾기 대회 진행 중, 5분 11초 남음"),
        ("挖宝大赛：挖了 12 下，得 3 分", "Treasure contest: 12 digs, 3 points", "보물찾기 대회: 12번 팜, 3점"),
        ("挖宝大赛：大宝箱挖了 3 铲，得 10 分", "Treasure contest: 3 strikes at the big chest, 10 points", "보물찾기 대회: 큰 보물 상자를 3번 팜, 10점"),
        ("挖宝大赛：第 38 名，参与奖 肥料 ×3，海盗金币 ×1", "Treasure contest: place 38, fertilizer ×3 for taking part, pirate coin ×1", "보물찾기 대회: 38위, 참가상 비료 3개, 해적 금화 1개"),
        ("大鱼：峡谷河道鱼王 熔岩鲟王 2,200 金币 已到账 350 经验", "Big fish: landed lava sturgeon king, king of the Rift river, for 2,200 gold and 350 XP", "대어: 협곡 강의 왕 용암 철갑상어왕 끌어올림, 2,200골드와 경험치 350"),
        ("浇水：浇了 9 块地，剩余时间 -20%", "Water: watered 9 plots, 20% less time left", "물주기: 밭 9칸에 물 줌, 남은 시간 20% 감소"),
        ("喂动物：喂了 3 只（饲料不够，还有没喂上的）", "Feed animals: fed 3 (not enough feed, some are still hungry)", "동물 먹이기: 3마리 먹임(사료가 모자라 못 먹인 동물이 있음)"),
        ("撤回好友申请 小满：申请撤回了", "Withdraw friend request to 小满: request withdrawn", "친구 신청 취소 小满: 신청 취소함"),
        ("领奖励（信箱）：领到了 800 金币", "Claim reward (mail): claimed 800 gold", "보상 받기(우편함): 800골드 받음"),
        ("领奖励（公会）：大订单奖励：131 金币、金鱼饵 ×2", "Claim reward (guild): reward for the big order: 131 gold, golden bait ×2", "보상 받기(길드): 큰 주문 보상: 131골드, 황금 미끼 2개"),
        ("领奖励（摸 5 次动物）：任务完成：122 金币", "Claim reward (pet animals 5 times): task done: 122 gold", "보상 받기(동물 5번 쓰다듬기): 임무 완료: 122골드"),
        ("钓鱼：收早了，鱼还没咬钩就吓跑了", "Fishing: too early, the fish fled before it took the bait", "낚시: 너무 이름, 물고기가 미끼를 물기 전에 달아남"),
        ("撒在生长中的作物上，剩余时间 -30%，最多省 3 小时，每茬限用一次", "Cuts the time left of a growing crop by 30%, at most by 3 hours, once for each crop", "자라는 작물에 뿌리면 남은 시간이 30% 줄어듦. 최대 3시간, 작물마다 한 번"),
        ("8 级，溜鱼更轻松，3 级起每轮对鱼王造成 2 点伤害", "Level 8, big fish are easier to land. From level 3 on, each round takes 2 points from a king fish", "레벨 8, 대어를 끌어올리기 쉬워짐. 레벨 3부터 왕 물고기의 체력을 한 번에 2씩 깎음"),
        ("2 级，敲矿石时 4% 概率多掉一个", "Level 2, 4% chance of one more from an ore", "레벨 2, 광석을 캘 때 4% 확률로 하나 더 나옴"),
        ("已更新到 1.4.0", "Updated to 1.4.0", "1.4.0으로 업데이트함"),
        ("峡谷狂潮：用阿卡丽打赢青铜，得 1,320 金币、15 枚徽记，用时 15 分 21 秒", "Rift Frenzy: Akali won Bronze, got 1,320 gold, 15 marks, in 15 min 21 s", "협곡 광란: 아칼리로 브론즈 승리, 1,320골드, 표식 15개 획득, 15분 21초 걸림"),
        ("峡谷狂潮：用阿卡丽在青铜坚持了 59 秒，今天的奖励已经领满，最高分 8,204", "Rift Frenzy: Akali held out 59 s on Bronze, the rewards of the day are full, best score now 8,204", "협곡 광란: 아칼리로 브론즈에서 59초 버팀, 오늘 보상은 모두 받음, 최고 점수 8,204"),
        ("峡谷狂潮：结算了没打完的一局，得 240 金币", "Rift Frenzy: settled a battle that was left open, got 240 gold", "협곡 광란: 끝나지 않은 판을 정산함, 240골드 획득"),
        ("峡谷狂潮：用易打赢青铜，得 肥料 ×5、易碎片 ×2，用时 15 分 0 秒，通关的英雄 3/21", "Rift Frenzy: Master Yi won Bronze, got fertilizer ×5, Master Yi shards ×2, in 15 min 0 s, heroes that have won 3/21", "협곡 광란: 마스터 이로 브론즈 승리, 비료 5개, 마스터 이 조각 2개 획득, 15분 0초 걸림, 승리한 영웅 3/21"),
        ("峡谷狂潮：用盖伦在青铜坚持了 14 分 0 秒，得 800 金币、10 枚徽记、阿卡丽碎片 ×2、万能碎片 ×1", "Rift Frenzy: Garen held out 14 min 0 s on Bronze, got 800 gold, 10 marks, Akali shards ×2, wild shards ×1", "협곡 광란: 가렌으로 브론즈에서 14분 0초 버팀, 800골드, 표식 10개, 아칼리 조각 2개, 만능 조각 1개 획득"),
        ("峡谷狂潮：网页停住了，过会儿再试", "Rift Frenzy: the page stood still, will try again later", "협곡 광란: 웹페이지가 멈춤, 잠시 후 다시 시도"),
        ("峡谷强化（霞阵）：霞阵升到 1 级（花了 150 金币）", "Rift upgrades (Twilight Shroud): Twilight Shroud reached level 1 (for 150 gold)", "협곡 강화(황혼의 장막): 황혼의 장막 레벨 1 달성(150골드 씀)"),
        ("正在用盖伦打白银，已经 5 分钟", "Garen is fighting on Silver, for 5 min so far", "가렌으로 실버 전투 중, 5분째"),
        ("21/21 个通关，还差 盖伦、易", "21/21 have won, still missing: Garen, Master Yi", "21/21명 승리, 남은 영웅: 가렌, 마스터 이"),
        ("21 个都通关了", "All 21 have won", "21명 모두 승리"),
        ("徽记换（藏宝图）：换到藏宝图", "Mark shop (treasure map): got treasure map", "표식 교환(보물 지도): 보물 지도 받음"),
        ("海盗金币换（藏宝图）：换到藏宝图", "Trade pirate coins (treasure map): got treasure map", "해적 금화 교환(보물 지도): 보물 지도 받음"),
        ("海盗金币换（寻宝鼹鼠）：换到寻宝鼹鼠", "Trade pirate coins (treasure mole): got treasure mole", "해적 금화 교환(보물찾기 두더지): 보물찾기 두더지 받음"),
        ("先用 20 枚海盗金币换寻宝鼹鼠，有 2 枚", "First 20 pirate coins for the treasure mole, you have 2", "먼저 해적 금화 20개로 보물찾기 두더지 교환, 2개 있음"),
        ("敲矿石时 2% 概率多掉一个，要 海盗金币 2/20", "2% chance of one more from an ore, needs pirate coin 2/20", "광석을 캘 때 2% 확률로 하나 더 나옴, 필요: 해적 금화 2/20"),
        ("藏宝图：红叉标在农场里了", "Treasure map: a red cross marks the place on the farm", "보물 지도: 농장에 붉은 X 표시가 생김"),
        ("藏宝图：挖出一箱东西：738 金币、红宝石 ×1、黑珍珠 ×1、珍珠 ×1、金蛋 ×1、肥料 ×5、金鱼饵 ×5", "Treasure map: dug up a chest: 738 gold, ruby ×1, black pearl ×1, pearl ×1, golden egg ×1, fertilizer ×5, golden bait ×5", "보물 지도: 상자를 파냄: 738골드, 루비 1개, 흑진주 1개, 진주 1개, 황금알 1개, 비료 5개, 황금 미끼 5개"),
        ("15 枚徽记换 1 张，有 105 枚，这周已经换完。5 枚海盗金币换 1 张，有 2 枚", "1 for 15 marks, you have 105, all taken for this week. 1 for 5 pirate coins, you have 2", "표식 15개로 1장 교환, 105개 있음, 이번 주는 모두 교환함. 해적 금화 5개로 1장 교환, 2개 있음"),
    ];

    #[test]
    fn whole_lines_of_the_log_are_translated() {
        let [english, korean] = [Language::English, Language::Korean].map(|language| Book::read(&TABLES, language));
        for (line, in_english, in_korean) in LINES {
            assert_eq!((english.say(line).as_str(), korean.say(line).as_str()), (in_english, in_korean));
        }
    }

    /// Lists what is still Chinese in the logs of real farms. Only names of players may be left.
    #[test]
    #[ignore]
    fn real_logs_are_translated() {
        let books = [Language::English, Language::Korean].map(|language| Book::read(&TABLES, language));
        let logs = std::env::var("FARM_TEST_LOGS").unwrap();
        let logs: Vec<String> = logs.split(',').map(|file| std::fs::read_to_string(file).unwrap()).collect();
        let lines: HashSet<&str> = logs.iter().flat_map(|log| log.lines()).filter_map(|line| Some(line.split_once(' ')?.1)).collect();
        let (mut costs, mut incomes) = Default::default();
        for (at, line) in lines.iter().enumerate() {
            crate::costs::add(&mut costs, at as i64, line);
            crate::income::add(&mut incomes, at as i64, line);
        }
        let amounts: HashSet<&str> = costs.iter().map(|cost| cost.what.as_str()).chain(incomes.iter().map(|income| income.what.as_str())).collect();
        println!("{} lines, {} amounts", lines.len(), amounts.len());
        for text in lines.into_iter().chain(amounts) {
            let left = books.iter().map(|book| book.say(text)).filter(|said| said.contains(is_chinese));
            left.for_each(|said| println!("LEFT {said}   <=   {text}"));
        }
    }

    /// Lists the texts of the game itself that nobody translated, from saved states of real farms. The window does not show
    /// all of them.
    #[test]
    #[ignore]
    fn real_games_are_translated() {
        fn collect(value: &Value, place: &str, found: &mut BTreeSet<(String, String)>) {
            match value {
                Value::String(text) if text.contains(is_chinese) => drop(found.insert((place.to_owned(), text.clone()))),
                Value::Array(all) => all.iter().for_each(|value| collect(value, place, found)),
                Value::Object(all) => all.iter().for_each(|(key, value)| {
                    let place = if place.matches('.').count() < 2 { format!("{place}.{key}") } else { place.to_owned() };
                    collect(value, &place, found);
                }),
                _ => {}
            }
        }
        let book = Book::read(&TABLES, Language::English);
        let mut found = BTreeSet::new();
        for file in std::env::var("FARM_TEST_STATES").unwrap().split(',') {
            let game: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
            collect(&game["catalog"], "", &mut found);
        }
        println!("{} texts", found.len());
        for (place, text) in &found {
            let said = book.say(text);
            if said.contains(is_chinese) {
                println!("LEFT {place}: {said}   <=   {text}");
            }
        }
    }

    #[test]
    fn starts_in_the_language_of_windows() {
        const ENGLISH: u16 = 0x0409;
        assert_eq!([0x0804, 0x0404, 0x0412, ENGLISH, 0x0407].map(|windows| first(false, windows)),
            [Language::Chinese, Language::Chinese, Language::Korean, Language::English, Language::English]);
        assert_eq!(first(true, ENGLISH), Language::Chinese, "nothing changes for those who know the app in Chinese");
    }
}

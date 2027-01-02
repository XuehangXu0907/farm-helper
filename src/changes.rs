//! What is different between two versions of the game: in its rules, and in the texts of its page.

use crate::lang::{champion, count_chinese};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::HashSet;

const LONGEST: usize = 200; // Characters. Whatever is longer is not a text
const LONGEST_NAME: usize = 8; // The same for a name
const TELLING: usize = 6; // Chinese characters. A sentence with less of them says nothing on its own
const ALIKE: f64 = 0.5; // The share of a text that stays the same when it is only changed
const SENTENCES: usize = 60; // New ones after an update
const DESCRIBED: usize = 3; // New things of one part that get a line each
const LISTED: usize = 12; // Names in one line
const LINES: usize = 8; // For each part of the rules

/// The parts of the rules, as the window calls them.
const PARTS: [(&str, &str); 62] = [
    ("achievements", "成就"), ("animals", "动物"), ("arena", "大赛广场"), ("bugs", "虫子"), ("champs", "英雄"), ("contest", "钓鱼大赛"),
    ("crops", "作物"), ("deco_max", "装饰上限"), ("decor", "装饰"), ("decos", "装饰"), ("dig", "挖宝大赛"), ("dive", "潜水"),
    ("dog", "看门狗"), ("drink_max", "饮料上限"), ("drinks", "饮料"), ("edit", "布置农场"), ("event_token", "大赛奖品"),
    ("events", "每周活动"), ("feed_price", "饲料价"), ("fertilizer_cut", "肥料效果"), ("fishing", "钓鱼"), ("folk", "镇民"),
    ("forage_slots", "采集点"), ("forages", "采集"), ("gold_bait_boost", "金鱼饵效果"), ("gym", "健身房"), ("hero", "英雄"),
    ("items", "物品"), ("love", "好感"), ("max_level", "最高等级"), ("mill", "磨坊"), ("mine_food", "下矿吃的"), ("order_skip_wait", "换订单要等"),
    ("order_wait", "订单要等"), ("ores", "矿石"), ("perks", "升级"), ("pet_gift_hours", "宠物礼物"), ("pet_gift_max", "宠物礼物"),
    ("pet_max", "宠物上限"), ("pets", "宠物"), ("plots_field", "田地"), ("props", "大赛奖品"), ("race", "魄罗赛跑"), ("ranch", "牧场"),
    ("rarities", "稀有度"), ("recipes", "配方"), ("run", "魄罗大赛"), ("scarecrows", "稻草人"), ("sea", "海里的东西"), ("season_days", "每季天数"),
    ("ship", "货船"), ("skins", "农场皮肤"), ("spots", "钓鱼点"), ("sprinkler", "洒水器"), ("stall", "摆摊"), ("supplies", "商店"),
    ("swap", "兑换摊"), ("tasks", "每日任务"), ("town", "城镇"), ("wild", "峡谷狂潮"), ("workshop", "加工坊"),
    ("zaun", "祖安"),
];
const OTHER: &str = "其他";

/// Numbers of the rules that a player knows.
const VALUES: [(&str, &str); 31] = [
    ("bait", "鱼饵价"), ("base", "基础价"), ("cap", "上限"), ("catch", "抓贼几率"), ("cost", "花费"), ("costs", "每级花费"),
    ("count", "每次产量"), ("feed", "每顿饲料"), ("fee", "手续费"), ("gold", "金币"), ("hours", "小时"), ("hp", "血量"), ("jobs_day", "每天的委托"),
    ("level", "等级"), ("mark", "徽记倍数"), ("mark_day", "每天的徽记"), ("max", "上限"), ("minutes", "分钟"), ("n", "数量"),
    ("needs", "材料"), ("pack", "每份"), ("pay", "报酬"), ("per", "每级"), ("per_day", "每天"), ("points", "分数"), ("price", "价格"),
    ("score", "分数倍数"), ("season", "季节加成"), ("seed", "种子价"), ("week", "每周限量"), ("yield", "每茬产量"),
];
const UNNAMED: &str = "数值有调整";
/// Where the rules describe a thing.
const TEXTS: [&str; 6] = ["desc", "perk", "how", "text", "bonus", "tip"];
/// What is different every day.
const DAILY: [&str; 3] = ["today", "past", "factor"];

/// The texts of a page that were not there before.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fresh {
    /// Words that no text had before. Those that most of the new texts speak of come first.
    pub names: Vec<String>,
    /// Sentences, each with the one that it replaces, if there is one.
    pub texts: Vec<(String, String)>,
    /// How many little ones are not listed.
    pub more: usize,
}

/// All Chinese texts in a script of the page, with "…" where the game fills something in.
pub fn texts(script: &str) -> Vec<String> {
    let mut reader = Reader { script, at: 0, found: vec![] };
    while reader.at < script.len() {
        reader.code();
    }
    let mut known = HashSet::new();
    reader.found.retain(|text| known.insert(text.clone()));
    reader.found
}

/// Whether this is a text on its own, and not the end of another one or a piece of a program.
fn is_whole(text: &str) -> bool {
    let is_mark = |text: &str| text.split_once(':').is_some_and(|(mark, _)| mark.chars().all(|chr| chr.is_ascii_lowercase() || chr == '_'));
    count_chinese(text) > 1
        && text.chars().count() <= LONGEST
        && !text.starts_with(|chr: char| chr.is_whitespace() || "，。、）：？！；」·~～%/".contains(chr))
        && !text.contains(['<', '{', ';'])
        && !is_mark(text)
}

/// Goes through a script and collects what stands in quotes.
struct Reader<'s> {
    script: &'s str,
    at: usize,
    found: Vec<String>,
}

impl Reader<'_> {
    fn next(&mut self) -> Option<char> {
        let chr = self.script[self.at..].chars().next()?;
        self.at += chr.len_utf8();
        Some(chr)
    }

    fn skip_past(&mut self, end: &str) {
        let rest = &self.script[self.at..];
        self.at += rest.find(end).map_or(rest.len(), |at| at + end.len());
    }

    /// Reads until the script ends, or until the bracket that closes a gap in a text.
    fn code(&mut self) {
        let mut open = 0;
        while let Some(chr) = self.next() {
            match chr {
                '"' | '\'' => self.quoted(chr),
                '`' => self.template(),
                '/' => self.slash(),
                '{' => open += 1,
                '}' if open == 0 => return,
                '}' => open -= 1,
                _ => {}
            }
        }
    }

    fn slash(&mut self) {
        match self.script.as_bytes().get(self.at) {
            Some(b'/') => self.skip_past("\n"),
            Some(b'*') => self.skip_past("*/"),
            _ if self.starts_pattern() => self.pattern(),
            _ => {}
        }
    }

    /// Whether the last slash begins a pattern, which can have quotes in it. Otherwise it divides.
    fn starts_pattern(&self) -> bool {
        let before = self.script[..self.at - 1].trim_end();
        let word = &before[before.trim_end_matches(|chr: char| chr.is_ascii_alphabetic()).len()..];
        if !word.is_empty() {
            return ["return", "typeof", "case", "in", "of", "else", "do", "void"].contains(&word);
        }
        let counts = before.ends_with("++") || before.ends_with("--");
        !counts && before.chars().next_back().is_none_or(|chr| "(,=:[!&|?{};+-*%~^<>".contains(chr))
    }

    fn pattern(&mut self) {
        let mut in_set = false;
        while let Some(chr) = self.next().filter(|chr| *chr != '\n') {
            match chr {
                '\\' => drop(self.next()),
                '[' => in_set = true,
                ']' => in_set = false,
                '/' if !in_set => return,
                _ => {}
            }
        }
    }

    fn quoted(&mut self, end: char) {
        let mut text = String::new();
        while let Some(chr) = self.next().filter(|chr| *chr != end && *chr != '\n') {
            text.extend(if chr == '\\' { self.escaped() } else { Some(chr) });
        }
        self.keep(&text);
    }

    fn template(&mut self) {
        let mut text = String::new();
        while let Some(chr) = self.next().filter(|chr| *chr != '`') {
            if chr == '$' && self.script[self.at..].starts_with('{') {
                self.at += 1;
                self.code();
                text.push('…');
            } else {
                text.extend(if chr == '\\' { self.escaped() } else { Some(chr) });
            }
        }
        self.keep(&text);
    }

    /// The character that stands for something else behind a backslash.
    fn escaped(&mut self) -> Option<char> {
        match self.next()? {
            'n' | 'r' | 't' | '\n' => Some(' '),
            'u' => self.character(4),
            'x' => self.character(2),
            chr => Some(chr),
        }
    }

    fn character(&mut self, digits: usize) -> Option<char> {
        let rest = &self.script[self.at..];
        let (number, length) = match rest.strip_prefix('{').and_then(|rest| rest.split_once('}')) {
            Some((number, _)) => (number, number.len() + 2),
            None => (rest.get(..digits)?, digits),
        };
        self.at += length;
        char::from_u32(u32::from_str_radix(number, 16).ok()?)
    }

    fn keep(&mut self, text: &str) {
        if is_whole(text) {
            self.found.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
}

/// What the page says now and did not say before.
pub fn fresh(old: &[String], new: &[String]) -> Fresh {
    let missing = |from: &[String], all: &[String]| {
        let mut known: HashSet<&String> = all.iter().collect();
        from.iter().filter(|text| known.insert(text)).cloned().collect::<Vec<_>>()
    };
    let (came, gone) = (missing(new, old), missing(old, new));
    let mut fresh = Fresh::default();
    for text in &came {
        let is_name = text.chars().count() <= LONGEST_NAME && text.chars().all(char::is_alphanumeric);
        if is_name && !old.iter().any(|old| old.contains(text)) {
            fresh.names.push(text.clone());
        } else if !is_name && count_chinese(text) >= TELLING {
            fresh.texts.push((text.clone(), replaced(text, &gone).to_owned()));
        } else {
            fresh.more += 1;
        }
    }
    fresh.more += fresh.texts.len().saturating_sub(SENTENCES);
    fresh.texts.truncate(SENTENCES);
    fresh.names.sort_by_cached_key(|name| Reverse(came.iter().filter(|text| text.contains(name)).count()));
    fresh
}

/// The text that this one replaces, which begins and ends like it. Empty if there is none.
fn replaced<'t>(text: &str, gone: &'t [String]) -> &'t str {
    let same = |one: &mut dyn Iterator<Item = char>, other: &mut dyn Iterator<Item = char>| one.zip(other).take_while(|(a, b)| a == b).count();
    let alike = |other: &str| {
        let lengths = [text, other].map(|text| text.chars().count());
        let start = same(&mut text.chars(), &mut other.chars());
        let end = same(&mut text.chars().rev(), &mut other.chars().rev()).min(lengths[0].min(lengths[1]) - start);
        (start + end) as f64 / lengths[0].max(lengths[1]) as f64
    };
    let best = gone.iter().map(|other| (alike(other), other)).max_by(|a, b| a.0.total_cmp(&b.0));
    best.filter(|(alike, _)| *alike >= ALIKE).map_or("", |(_, other)| other)
}

/// The rules without what is different every day.
pub fn lasting(catalog: &Value) -> Value {
    let mut rules = catalog.clone();
    let clean = |item: &mut Value| {
        if let Some(item) = item.as_object_mut() {
            DAILY.iter().for_each(|key| drop(item.remove(*key)));
        }
    };
    match rules.get_mut("items") {
        Some(Value::Array(items)) => items.iter_mut().for_each(clean),
        Some(Value::Object(items)) => items.values_mut().for_each(clean),
        _ => {}
    }
    rules
}

fn word(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(id, _)| *id == key).map(|(_, word)| *word)
}

/// What is different in the rules, one line for each thing.
pub fn rules(old: &Value, new: &Value) -> Vec<String> {
    let nothing = Default::default();
    let [old_parts, new_parts] = [old, new].map(|rules| rules.as_object().unwrap_or(&nothing));
    let mut keys: Vec<&String> = old_parts.keys().chain(new_parts.keys().filter(|key| !old_parts.contains_key(*key))).collect();
    // Most new things are items too, and the other parts tell more about them.
    keys.sort_by_key(|key| *key == "items");
    let (mut lines, mut told) = (Vec::new(), HashSet::new());
    for key in keys {
        let mut found = Found { rules: new, ..Default::default() };
        found.compare(key, "", &old[key], &new[key]);
        found.came.retain(|(name, _)| key != "items" || !told.contains(name));
        told.extend(found.came.iter().map(|(name, _)| name.clone()));
        let part = word(&PARTS, key).unwrap_or(OTHER);
        match (old[key].as_f64(), new[key].as_f64()) {
            (Some(old), Some(new)) if old != new && part != OTHER => lines.push(format!("{part}：{old} → {new}")),
            _ => lines.extend(found.lines(part)),
        }
    }
    lines
}

/// What is different in one part of the rules.
#[derive(Default)]
struct Found<'v> {
    rules: &'v Value,
    /// New things, each with its description.
    came: Vec<(String, String)>,
    gone: Vec<String>,
    /// Things with all that changed about them.
    changed: Vec<(String, Vec<String>)>,
}

/// What an object or a list of things consists of. Each thing in a list is known by its id or name.
fn members(value: &Value) -> Option<Vec<(String, &Value)>> {
    let id = |thing: &Value| ["id", "name"].iter().find_map(|key| Some(thing.get(key)?.to_string()));
    match value {
        Value::Object(members) => Some(members.iter().map(|(key, value)| (key.clone(), value)).collect()),
        Value::Array(things) => things.iter().map(|thing| Some((id(thing)?, thing))).collect(),
        _ => None,
    }
}

/// The outermost things with a name in there.
fn things<'v>(value: &'v Value, found: &mut Vec<&'v Value>) {
    match value {
        _ if value["name"].is_string() => found.push(value),
        Value::Array(list) => list.iter().for_each(|value| things(value, found)),
        Value::Object(list) => list.values().for_each(|value| things(value, found)),
        _ => {}
    }
}

fn name_of(value: &Value) -> &str {
    value["name"].as_str().unwrap_or_default()
}

fn chinese(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| count_chinese(text) > 0)
}

impl Found<'_> {
    /// `key` is what the rules call this value, and `subject` the thing that it belongs to.
    fn compare(&mut self, key: &str, subject: &str, old: &Value, new: &Value) {
        if old == new {
            return;
        }
        let [before, after] = [old, new].map(name_of);
        if !before.is_empty() && !after.is_empty() && before != after {
            self.changed.push((format!("{before}改名为{after}"), vec![]));
        }
        let subject = if after.is_empty() { subject } else { after };
        let (is_value, ids) = (word(&VALUES, key).is_some(), [old, new].map(|list| self.names(list)));
        if let [Some(old), Some(new)] = ids {
            self.came.extend(new.iter().filter(|name| !old.contains(name)).map(|name| (name.clone(), String::new())));
            self.gone.extend(old.into_iter().filter(|name| !new.contains(name)));
        } else if let Some((old, new)) = members(old).zip(members(new)).filter(|_| !is_value) {
            let find = |list: &[(String, &Value)], id: &String| list.iter().find(|(key, _)| key == id).map(|(_, value)| (*value).clone());
            for (id, value) in &old {
                match find(&new, id) {
                    Some(_) if id == "name" => {}
                    Some(now) => self.compare(id, subject, value, &now),
                    None => self.compare(id, subject, value, &Value::Null),
                }
            }
            new.iter().filter(|(id, _)| find(&old, id).is_none()).for_each(|(id, value)| self.compare(id, subject, &Value::Null, value));
        } else {
            let (mut came, mut gone) = (vec![], vec![]);
            things(new, &mut came);
            things(old, &mut gone);
            if came.is_empty() && gone.is_empty() {
                let what = self.what(key, old, new);
                return self.change(subject, what);
            }
            self.came.extend(came.into_iter().map(|thing| (name_of(thing).to_owned(), about(thing))));
            self.gone.extend(gone.into_iter().map(|thing| name_of(thing).to_owned()));
        }
    }

    /// The names of the items or heroes in a list.
    fn names(&self, list: &Value) -> Option<Vec<String>> {
        let list = list.as_array().filter(|list| !list.is_empty())?;
        list.iter().map(|id| self.name(id.as_str()?)).collect()
    }

    fn name(&self, id: &str) -> Option<String> {
        let told = ["items", "champs"].iter().find_map(|part| {
            let part = members(&self.rules[part])?;
            let is_it = |(key, value): &&(String, &Value)| key == id || value["id"] == id;
            Some(name_of(part.iter().find(is_it)?.1).to_owned())
        });
        told.or_else(|| champion(id).map(str::to_owned))
    }

    fn change(&mut self, subject: &str, what: String) {
        match self.changed.iter_mut().find(|(known, _)| known == subject) {
            Some((_, all)) if all.contains(&what) => {}
            Some((_, all)) => all.push(what),
            None => self.changed.push((subject.to_owned(), vec![what])),
        }
    }

    /// What happened to a value.
    fn what(&self, key: &str, old: &Value, new: &Value) -> String {
        match (chinese(old), chinese(new)) {
            (Some(old), Some(new)) => return format!("「{old}」改成「{new}」"),
            (None, Some(new)) if old.is_null() => return format!("多了说明「{new}」"),
            (Some(old), None) if new.is_null() => return format!("去掉了「{old}」"),
            _ => {}
        }
        let Some(label) = word(&VALUES, key) else { return UNNAMED.into() };
        match (self.shown(old), self.shown(new)) {
            (Some(old), Some(new)) => format!("{label} {old} → {new}"),
            (None, Some(new)) if old.is_null() => format!("新增{label}（{new}）"),
            (Some(_), None) if new.is_null() => format!("没有了{label}"),
            _ => format!("{label}有调整"),
        }
    }

    /// A value in words, if there is room for it in a line.
    fn shown(&self, value: &Value) -> Option<String> {
        const MOST: usize = 6;
        match value {
            Value::Number(number) => number.as_f64().map(|number| number.to_string()),
            Value::Array(list) if list.len() <= MOST => Some(list.iter().map(|value| self.shown(value)).collect::<Option<Vec<_>>>()?.join("/")),
            Value::Object(needs) if needs.len() <= MOST => {
                let need = |(id, count): (&String, &Value)| Some(format!("{} ×{}", self.name(id)?, count.as_f64()?));
                Some(needs.iter().map(need).collect::<Option<Vec<_>>>()?.join("、"))
            }
            _ => None,
        }
    }

    fn lines(self, part: &str) -> Vec<String> {
        let few = self.came.iter().filter(|(_, about)| !about.is_empty()).count() <= DESCRIBED;
        let (told, plain): (Vec<_>, Vec<_>) = self.came.into_iter().partition(|(_, about)| few && !about.is_empty());
        let mut lines: Vec<String> = told.into_iter().map(|(name, about)| format!("新增{name}（{about}）")).collect();
        let plain: Vec<String> = plain.into_iter().map(|(name, _)| name).collect();
        lines.extend((!plain.is_empty()).then(|| format!("新增{}", some(&plain, LISTED))));
        lines.extend((!self.gone.is_empty()).then(|| format!("没有了{}", some(&self.gone, LISTED))));
        let changed = self.changed.into_iter().map(|(subject, what)| [vec![subject], what].concat());
        lines.extend(changed.map(|words| words.into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join("，")));
        if lines.len() > LINES {
            let more = lines.split_off(LINES).len();
            lines.push(format!("还有 {more} 处改动"));
        }
        lines.into_iter().map(|line| format!("{part}：{line}")).collect()
    }
}

/// The first names of a list, and how many there are in all if these are not all.
pub fn some(names: &[String], most: usize) -> String {
    let first = names[..names.len().min(most)].join("、");
    if names.len() > most { format!("{first} 等 {} 个", names.len()) } else { first }
}

/// What a new thing is good for, or else from which level on it can be had.
fn about(thing: &Value) -> String {
    let text = TEXTS.iter().find_map(|key| chinese(&thing[*key]));
    let level = || thing["level"].as_i64().filter(|level| *level > 1).map(|level| format!("{level} 级"));
    text.map(str::to_owned).or_else(level).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_the_texts_of_a_script() {
        let script = r#"import{a}from"./walk-1.js";/* "注释里的字" */var b="开始种地",c='it\'s 骆驼',d=/["'`]/g.test(e)?"选项 一":1; // "另一句注释"
            f("\u5c0f\u9ea6 熟了\n可以收"),g=`<b>${b}</b>`,h=i++/2,j="开始种地",k=(l)/2+"除号后面"+m/3;"#;
        assert_eq!(texts(script), ["开始种地", "it's 骆驼", "选项 一", "小麦 熟了 可以收", "除号后面"]);
    }

    #[test]
    fn leaves_a_gap_where_the_game_fills_something_in() {
        let script = r#"a(`还剩 ${b>1?`${b} 块地`:{c:"最后一块"}.c}，明天再来`),d=`${e} 只骆驼`,f=`共 ${g}`;"#;
        assert_eq!(texts(script), ["… 块地", "最后一块", "还剩 …，明天再来", "… 只骆驼"], "a single character says nothing");
    }

    #[test]
    fn leaves_out_what_is_only_a_part_of_a_text_or_a_program() {
        let script = r#"a="，共三只",b=" 金币不够",c="）的骆驼",d="icon:骆驼",e="<p>画面坏了</p>",f="if(a){b=>'骆驼'}",g="骆驼来了";"#;
        assert_eq!(texts(script), ["骆驼来了"]);
    }

    fn list(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn names_what_most_new_texts_speak_of() {
        let old = list(&["去城镇", "选择一块地", "金币不够"]);
        // Several scripts can have the same text.
        let new = list(&["去城镇", "金币不够", "骆驼", "沙漠绿洲", "骆驼", "去沙漠绿洲", "骆驼", "选择", "沙漠绿洲还没有开放，先去城镇", "骑上骆驼"]);
        let fresh = fresh(&old, &new);
        assert_eq!(fresh.names, ["沙漠绿洲", "骆驼", "去沙漠绿洲", "骑上骆驼"], "a word that was used before is nothing new");
        assert_eq!(fresh.texts, [("沙漠绿洲还没有开放，先去城镇".into(), String::new())]);
        assert_eq!(fresh.more, 1);
    }

    #[test]
    fn shows_what_a_text_said_before() {
        let old = list(&["放出烟雾，在烟雾里隐身，速度 +25%", "骆驼每天要喝三次水", "点击鱼塘开始钓鱼"]);
        let new = list(&["放出烟雾，在烟雾里隐身，不怕撞，速度 +25%", "骆驼每天要喝四次水", "沙漠里白天很热，晚上很冷", "第 … 次", "骆驼 …"]);
        let fresh = fresh(&old, &new);
        assert_eq!(fresh.texts, [
            ("放出烟雾，在烟雾里隐身，不怕撞，速度 +25%".into(), old[0].clone()),
            ("骆驼每天要喝四次水".into(), old[1].clone()),
            ("沙漠里白天很热，晚上很冷".into(), String::new()),
        ]);
        assert_eq!((fresh.names, fresh.more), (vec![], 2), "these say too little to be listed");
        assert_eq!(super::fresh(&new, &new), Fresh::default());
    }

    fn rulebook() -> Value {
        let item = |id: &str, name: &str, base: i64| json!({"id": id, "name": name, "base": base, "today": base + 1, "past": [base, 3], "factor": 1.1});
        json!({
            "items": [item("wheat", "小麦", 1), item("bread", "面包", 10)],
            "crops": [{"id": "wheat", "name": "小麦", "seed": 1, "minutes": 20, "level": 1, "season": [10, 0]}],
            "recipes": [{"id": "bread", "name": "面包", "needs": {"wheat": 6}, "minutes": 20.0, "price": 10}],
            "perks": [{"id": "soil", "name": "沃土", "desc": "菜长得快", "cap": 0.4, "odd": 7}],
            "town": {"works": [{"id": "well", "name": "水井", "perk": "每天许愿一次"}, {"id": "post", "name": "驿站", "perk": "送信"}, {"id": "stage", "name": "戏台"}], "line": 40},
            "contest": {"show": {}, "gold": [9, 8, 7, 6, 5, 4, 3]},
            "feed_price": 1,
        })
    }

    /// What is told after one change in the rules.
    fn told(change: fn(&mut Value)) -> Vec<String> {
        let mut new = rulebook();
        change(&mut new);
        rules(&rulebook(), &new)
    }

    #[test]
    fn prices_of_the_day_are_no_change_of_the_rules() {
        let mut tomorrow = rulebook();
        (tomorrow["items"][0]["today"], tomorrow["items"][0]["past"], tomorrow["items"][1]["factor"]) = (json!(9), json!([8]), json!(0.7));
        assert_eq!(lasting(&tomorrow), lasting(&rulebook()));
        assert_eq!(lasting(&rulebook())["items"][0], json!({"id": "wheat", "name": "小麦", "base": 1}));
        let by_id = json!({"items": {"wheat": {"name": "小麦", "today": 3, "base": 1}}});
        assert_eq!(lasting(&by_id), json!({"items": {"wheat": {"name": "小麦", "base": 1}}}));
    }

    #[test]
    fn tells_which_numbers_changed() {
        assert!(told(|_| {}).is_empty());
        assert_eq!(told(|r| (r["crops"][0]["seed"], r["crops"][0]["minutes"]) = (json!(2), json!(17.5))), ["作物：小麦，分钟 20 → 17.5，种子价 1 → 2"]);
        assert_eq!(told(|r| r["recipes"][0]["needs"] = json!({"wheat": 5, "bread": 1})), ["配方：面包，材料 小麦 ×6 → 面包 ×1、小麦 ×5"]);
        assert_eq!(told(|r| r["crops"][0]["season"] = json!([10, 5])), ["作物：小麦，季节加成 10/0 → 10/5"]);
        assert_eq!(told(|r| r["feed_price"] = json!(2)), ["饲料价：1 → 2"]);
        assert_eq!(told(|r| r["contest"]["gold"][6] = json!(4)), ["钓鱼大赛：金币有调整"], "too many numbers for a line");
        assert_eq!(told(|r| (r["perks"][0]["odd"], r["town"]["line"]) = (json!(8), json!(41))), ["升级：沃土，数值有调整", "城镇：数值有调整"], "nobody knows what they mean");
    }

    #[test]
    fn tells_what_came_and_what_is_gone() {
        assert_eq!(
            told(|r| r["contest"]["show"]["beasts"] = json!({"crab": {"name": "巨蟹", "text": "夹住时松手"}, "seal": {"name": "海豹"}, "ray": {"name": "鳐鱼"}})),
            ["钓鱼大赛：新增巨蟹（夹住时松手）", "钓鱼大赛：新增鳐鱼、海豹"]
        );
        assert_eq!(told(|r| r["town"]["works"] = json!([r["town"]["works"][0]])), ["城镇：没有了驿站、戏台"]);
        let crop = |r: &mut Value| {
            r["crops"].as_array_mut().unwrap().push(json!({"id": "date", "name": "椰枣", "seed": 9, "level": 12}));
            r["items"].as_array_mut().unwrap().extend([json!({"id": "date", "name": "椰枣", "base": 3}), json!({"id": "cactus", "name": "仙人掌", "base": 2})]);
        };
        assert_eq!(told(crop), ["作物：新增椰枣（12 级）", "物品：新增仙人掌"], "a new crop is a new thing too, but that is told once");
        assert_eq!(told(|r| r["town"]["jobs_day"] = json!(3)), ["城镇：新增每天的委托（3）"]);
        assert_eq!(rules(&json!({"stall": {"fee": 5}}), &json!({"stall": {}})), ["摆摊：没有了手续费"]);
        assert_eq!(told(|r| r["oasis"] = json!({"name": "沙漠绿洲", "huts": [{"id": "tent", "name": "帐篷"}]})), ["其他：新增沙漠绿洲"]);
        assert_eq!(told(|r| r["oasis"] = json!({"huts": [{"id": "tent", "name": "帐篷"}, {"id": "well", "name": "泉眼"}]})), ["其他：新增帐篷、泉眼"]);
        assert_eq!(told(|r| r["oasis"] = json!(true)), ["其他：数值有调整"]);
    }

    #[test]
    fn tells_who_came_to_a_list_of_names() {
        let with = |heroes: Value| json!({"champs": {"mia": {"name": "米娅"}, "ben": {"name": "阿本"}, "joe": {"name": "老乔"}}, "wild": {"heroes": heroes}});
        let lines = |old: Value, new: Value| rules(&with(old), &with(new));
        assert_eq!(lines(json!(["mia"]), json!(["mia", "ben", "joe"])), ["峡谷狂潮：新增阿本、老乔"]);
        assert_eq!(lines(json!(["mia", "ben"]), json!(["joe", "mia"])), ["峡谷狂潮：新增老乔", "峡谷狂潮：没有了阿本"]);
        assert_eq!(lines(json!(["mia"]), json!(["mia", "jax", "ben"])), ["峡谷狂潮：新增贾克斯、阿本"], "the rules do not name every champion");
        assert_eq!(lines(json!(["mia"]), json!(["mia", "nobody"])), ["峡谷狂潮：数值有调整"]);
    }

    #[test]
    fn tells_which_descriptions_changed() {
        assert_eq!(told(|r| r["perks"][0]["desc"] = json!("菜长得更快")), ["升级：沃土，「菜长得快」改成「菜长得更快」"]);
        assert_eq!(told(|r| r["perks"][0]["name"] = json!("肥土")), ["升级：沃土改名为肥土"]);
        assert_eq!(told(|r| r["perks"][0]["tip"] = json!("先升它")), ["升级：沃土，多了说明「先升它」"]);
        assert_eq!(told(|r| drop(r["town"]["works"][0].as_object_mut().unwrap().remove("perk"))), ["城镇：水井，去掉了「每天许愿一次」"]);
    }

    #[test]
    fn long_lists_are_cut_short() {
        let crops = |level: i64| json!({"crops": (0..30).map(|i| json!({"id": i.to_string(), "name": format!("菜{i}"), "level": level})).collect::<Vec<_>>()});
        let lines = rules(&crops(1), &crops(2));
        assert_eq!((lines.len(), lines[0].as_str(), lines[8].as_str()), (9, "作物：菜0，等级 1 → 2", "作物：还有 22 处改动"));
        let lines = rules(&json!({"crops": []}), &json!({"crops": (0..30).map(|i| json!({"id": i, "name": format!("菜{i}")})).collect::<Vec<_>>()}));
        assert_eq!(lines, ["作物：新增菜0、菜1、菜2、菜3、菜4、菜5、菜6、菜7、菜8、菜9、菜10、菜11 等 30 个"]);
    }

    #[test]
    fn a_row_of_new_things_does_not_bury_the_rest() {
        let gifts = |count: usize| (0..count).map(|i| json!({"id": i, "name": format!("铜像{i}"), "desc": format!("第{i}位送的")})).collect::<Vec<_>>();
        let lines = |count: usize| rules(&json!({"decos": []}), &json!({"decos": gifts(count), "zaun": {"name": "祖安", "level": 5}}));
        let few = ["装饰：新增铜像0（第0位送的）", "装饰：新增铜像1（第1位送的）", "装饰：新增铜像2（第2位送的）", "祖安：新增祖安（5 级）"];
        assert_eq!(lines(3), few);
        assert_eq!(lines(4), ["装饰：新增铜像0、铜像1、铜像2、铜像3", few[3]]);
        assert_eq!(lines(16)[0], "装饰：新增铜像0、铜像1、铜像2、铜像3、铜像4、铜像5、铜像6、铜像7、铜像8、铜像9、铜像10、铜像11 等 16 个");
    }

    #[test]
    fn a_flood_of_sentences_is_cut_short() {
        let new: Vec<String> = (0..500).map(|i| format!("骆驼每天要喝{i}次水")).collect();
        let fresh = fresh(&[], &new);
        assert_eq!((fresh.texts.len(), fresh.texts[0].0.as_str(), fresh.more), (60, "骆驼每天要喝0次水", 440));
    }

    /// Shows what the app would say about real versions of the game. Each version is a list of files: scripts of the page and one
    /// answer of the game with its rules. The versions are separated by "|".
    #[test]
    #[ignore]
    fn tells_about_real_versions() {
        let versions = std::env::var("FARM_TEST_VERSIONS").unwrap();
        let read = |version: &str| {
            let (mut all, mut catalog) = (vec![], Value::Null);
            for file in version.split(',') {
                let text = std::fs::read_to_string(file).unwrap();
                match serde_json::from_str::<Value>(&text) {
                    Ok(game) => catalog = lasting(&game["catalog"]),
                    Err(_) => all.extend(texts(&text)),
                }
            }
            (all, catalog)
        };
        let versions: Vec<_> = versions.split('|').map(read).collect();
        for pair in versions.windows(2) {
            let Fresh { names, texts, more } = fresh(&pair[0].0, &pair[1].0);
            println!("===== {} texts, now {}", pair[0].0.len(), pair[1].0.len());
            rules(&pair[0].1, &pair[1].1).iter().for_each(|line| println!("{line}"));
            println!("{} names: {}", names.len(), names.join("、"));
            texts.iter().for_each(|(text, before)| println!("· {text}{}", if before.is_empty() { String::new() } else { format!("\n    原来：{before}") }));
            println!("and {more} more");
        }
    }
}

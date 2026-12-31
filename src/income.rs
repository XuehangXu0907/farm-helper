//! What the farm took in, read from the entries in its log.

use crate::costs::{self, Cost, Group, Line};
use crate::menu::{grouped, is_true, list, number, text as word, RIFT};
use crate::thefts::{local, Day};
use crate::wild;
use crate::zaun::{LAB, PUMP};
use serde_json::Value;

const REWARDS: &str = "奖励";
const FISHING: &str = "钓鱼";
const TOWNS: &str = "城镇";

/// The lines of the table with the actions that belong to them. Early versions wrote their logs in English.
const GOODS: [Group; 6] = [
    ("交订单", &["交订单"]),
    ("卖给商店", &["卖出"]),
    ("卖给别的玩家", &["卖给", STALL]),
    ("货船", &["装船", "开船"]),
    ("公会订单", &["交公会订单"]),
    ("卖动物", &["卖动物", "送走幼崽"]),
];
const EXTRAS: [Group; 6] = [
    (REWARDS, &["领奖励"]),
    (TOWNS, &["镇民委托", LAB, PUMP]),
    (FISHING, &["钓鱼", "Fish", "大鱼"]),
    ("挖矿、潜水", &["挖矿", "潜水"]),
    ("藏宝图", &["藏宝图"]),
    (RIFT, &[RIFT]),
];
/// The entry for goods that others took from the stall while the app looked elsewhere.
pub const STALL: &str = "摊位";

const LEVEL_GOLD: i64 = 7; // What a new level brings, times the level

#[derive(Clone, Debug, PartialEq)]
pub struct Income {
    pub at: i64,
    pub day: Day,
    /// Hours and minutes.
    pub time: String,
    /// The line of the table that it belongs to.
    pub group: &'static str,
    pub what: String,
    pub gold: i64,
    /// Something small that is sold again and again. One entry stands for all of a day.
    pub small: bool,
    pub count: i64,
}

/// What the game itself counted for a farm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Count {
    /// All gold that the farm ever took in and spent.
    pub earned: i64,
    pub spent: i64,
    pub level: i64,
    /// Gold for the bounties that are finished today.
    pub bounties: i64,
    /// All gold from other players.
    pub players: i64,
    /// Gold from the battles of today.
    pub battles: i64,
}

impl Count {
    pub fn read(me: &Value) -> Option<Self> {
        let stats = me["stats"].as_object()?;
        let of = |name: &str| stats.get(name).map_or(0, number);
        let bounties = list(&me["fishing"]["bounty"]).filter(|b| is_true(&b["done"])).map(|b| number(&b["gold"])).sum();
        Some(Self { earned: of("earned"), spent: of("spent"), level: number(&me["level"]), bounties, players: of("stall_gold"), battles: number(&me["wild"]["gold"]) })
    }

    /// What the farm took in by itself since then. Others can buy from it at any time, and battles go on beside everything else.
    pub fn gain(&self, before: Self) -> i64 {
        (self.earned - self.players) - (before.earned - before.players) - wild::added(before.battles, self.battles)
    }
}

/// The line of the table for an action. The name of a player may follow the action.
fn group(action: &str) -> Option<&'static str> {
    let is = |name: &&str| action.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
    GOODS.iter().chain(&EXTRAS).find(|(_, actions)| actions.iter().any(|name| is(name))).map(|(name, _)| *name)
}

/// The first gold in a text that was not paid, and where it starts. The page of the game writes 金 instead of 金币.
fn amount(text: &str) -> Option<(usize, i64)> {
    text.match_indices(" 金").find_map(|(end, _)| {
        let start = text[..end].trim_end_matches(|c: char| c.is_ascii_digit() || c == ',').len();
        let gold = text[start..end].replace(',', "").parse().ok()?;
        (!text[..start].ends_with("花了 ")).then_some((start, gold))
    })
}

/// Takes over what an entry of the log says about gold that came in.
pub fn add(incomes: &mut Vec<Income>, at: i64, text: &str) {
    let Some((action, with, answer)) = costs::parts(text) else { return };
    let (day, time) = local(at);
    for (i, part) in answer.split('；').enumerate() {
        // A new level or a bounty can follow whatever was done.
        let group = match part {
            _ if i == 0 => group(action),
            _ if part.starts_with("升到 ") => Some(REWARDS),
            _ if part.starts_with("完成悬赏") => Some(FISHING),
            _ => None,
        };
        let Some((group, (start, gold))) = group.zip(amount(part)) else { continue };
        let words = part[..start].split(['，', '：', '（']).next().unwrap_or_default().trim_end_matches('、').trim();
        let (what, small, count) = match action {
            _ if i > 0 => (words.to_owned(), false, 1),
            "卖出" => {
                let goods = if with.is_empty() { "的东西" } else { with.trim_end_matches('）') };
                let count = part.strip_prefix("卖了 ").and_then(|rest| rest.split(' ').next()?.replace(',', "").parse().ok());
                (format!("卖出{goods}"), true, count.unwrap_or(1))
            }
            "挖矿" => ("矿洞里的金币".to_owned(), false, 1),
            "潜水" => ("潜水任务".to_owned(), false, 1),
            // A king comes with the name of its water, like 深海鱼王 海怪巨鱿王.
            _ if group == FISHING && words.split(' ').next().is_some_and(|water| water.ends_with("鱼王")) => {
                (words.split(" 拉上来了").next().unwrap_or_default().to_owned(), false, 1)
            }
            _ if group == FISHING => ("钓到的鱼".to_owned(), true, 1),
            LAB | PUMP => (action.to_owned(), true, 1),
            _ if group == TOWNS => (format!("{}的委托", with.trim_end_matches('）')), false, 1),
            // The game does not say again what it was for.
            _ if words == "任务完成" || words == "领到了" => (with.trim_end_matches('）').to_owned(), false, 1),
            _ => (words.to_owned(), false, 1),
        };
        let of_today = incomes.iter_mut().rev().take_while(|i| i.day == day).find(|i| small && i.what == what);
        match of_today {
            Some(sum) => (sum.gold, sum.count) = (sum.gold + gold, sum.count + count),
            None => incomes.push(Income { at, day, time: time.clone(), group, what, gold, small, count }),
        }
    }
}

/// Adds up the incomes. `earned` is what the game counted itself.
pub fn table(incomes: &[Income], earned: i64, now: i64) -> Vec<Line> {
    let today = local(now).0;
    let amounts: Vec<(Day, &str, i64)> = incomes.iter().map(|i| (i.day, i.group, i.gold)).collect();
    let mut lines = Line::of_groups("卖东西", &GOODS, &amounts, today);
    lines.extend(Line::of_groups("别的收入", &EXTRAS, &amounts, today));
    costs::completed(lines, amounts.iter().map(|a| a.2).sum(), earned, ["应用没记到的", "游戏统计的总收入"])
}

/// What came in, what was spent, and what is left of it.
pub fn balance(incomes: &[Income], costs: &[Cost], count: Count, now: i64) -> [Line; 3] {
    let today = local(now).0;
    let mut came = Line::of("赚了", false, incomes.iter().map(|i| (i.day, i.gold)), today);
    let mut paid = Line::of("花了", false, costs.iter().map(|c| (c.day, c.gold)), today);
    if count.earned > 0 {
        came.total = count.earned;
    }
    if count.spent > 0 {
        // The game counts deposits as spent, but they come back or become goods.
        paid.total = count.spent - costs.iter().map(|c| c.deposit).sum::<i64>();
    }
    let of_today = came.today.zip(paid.today).map(|(came, paid)| came - paid);
    let left = Line { name: "净赚", today: of_today, total: came.total - paid.total, sum: true };
    [came, paid, left]
}

/// The gold that an entry of the log tells about.
pub fn told(text: &str) -> i64 {
    let mut incomes = Vec::new();
    add(&mut incomes, 0, text);
    incomes.iter().map(|i| i.gold).sum()
}

/// The page of the game shows neither a new level nor a finished bounty after a fight or a dive. Returns the words about
/// them for the log, and the gold that came from elsewhere. `told` is the gold that the page did show.
pub fn untold(before: Count, after: Count, told: i64) -> (i64, String) {
    let mut rest = after.gain(before) - told;
    let mut words = String::new();
    if before.earned == 0 || rest <= 0 {
        return (0, words);
    }
    let levels = (before.level + 1..=after.level).sum::<i64>() * LEVEL_GOLD;
    let bounties = after.bounties - before.bounties; // Below zero on a new day
    for (gold, what) in [(levels, format!("升到 {} 级，奖励 ", after.level)), (bounties, "完成悬赏：".to_owned())] {
        let gold = gold.min(rest);
        if gold > 0 {
            words += &format!("；{what}{} 金币", grouped(gold));
            rest -= gold;
        }
    }
    (rest, words)
}

/// Adds what the farm earned to the entry about its mail, because the game does not say what was in there.
pub fn with_gain(text: String, gain: i64) -> String {
    let end = text.find('；').unwrap_or(text.len());
    let rest = gain - told(&text);
    if rest <= 0 || !text[..end].ends_with("：领到了") {
        return text;
    }
    format!("{}（得 {} 金币）{}", &text[..end], grouped(rest), &text[end..])
}

/// What others bought from the stall between two looks at it.
pub fn bought(before: &Value, after: &Value, name: impl Fn(&str) -> String) -> String {
    let count = |stall: &Value, item: &str| list(stall).filter(|o| o["item"] == item).map(|o| number(&o["n"])).sum::<i64>();
    let mut gone: Vec<String> = Vec::new();
    for item in list(before).map(|o| word(&o["item"])).filter(|item| !item.is_empty()) {
        let sold = format!("{} 个{}", count(before, item) - count(after, item), name(item));
        if count(before, item) > count(after, item) && !gone.contains(&sold) {
            gone.push(sold);
        }
    }
    if gone.is_empty() { "有人买了摊上的东西".into() } else { format!("有人买走了 {}", gone.join("、")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::costs;
    use serde_json::json;

    const NOW: i64 = 1_797_981_000; // In the evening
    const DAY: i64 = 24 * 60 * 60;

    fn incomes(entries: &[(i64, &str)]) -> Vec<Income> {
        let mut incomes = Vec::new();
        entries.iter().for_each(|(at, text)| add(&mut incomes, *at, text));
        incomes
    }

    #[test]
    fn reads_what_came_in() {
        for (text, group, what, gold, count) in [
            ("卖出：卖了 12 样东西，得 1,012 金币", "卖给商店", "卖出的东西", 1012, 12),
            ("卖出（小麦）：卖了 12 样东西，得 12 金币", "卖给商店", "卖出小麦", 12, 12),
            ("交订单：交了提莫的单子，拿到 121 金币", "交订单", "交了提莫的单子", 121, 1),
            ("交订单：交了波比的加工单，拿到 98 金币", "交订单", "交了波比的加工单", 98, 1),
            ("卖给 ˗ˋ小 Q（羊毛 ×1，到手 55 金币）：卖给 ˗ˋ小 Q 1 个羊毛，到手 55 金币", "卖给别的玩家", "卖给 ˗ˋ小 Q 1 个羊毛", 55, 1),
            ("摊位：有人买走了 2 个金龟子，得 95 金币", "卖给别的玩家", "有人买走了 2 个金龟子", 95, 1),
            ("装船：装好一箱土豆，船长付了 60 金币", "货船", "装好一箱土豆", 60, 1),
            ("交公会订单：交了 1 个洋葱，当场拿 1 金币", "公会订单", "交了 1 个洋葱", 1, 1),
            ("卖动物：卖掉了鸽子，拿回 50 金币", "卖动物", "卖掉了鸽子", 50, 1),
            ("送走幼崽：1星母鸽子幼崽送走了，拿回 20 金币", "卖动物", "1星母鸽子幼崽送走了", 20, 1),
            ("领奖励（钓 6 条鱼）：任务完成：50 金币", "奖励", "钓 6 条鱼", 50, 1),
            ("领奖励（收菜达人）：收菜达人第 5 档：675 金币，万能碎片 +1", "奖励", "收菜达人第 5 档", 675, 1),
            ("领奖励（每日宝箱）：每日宝箱：165 金币、肥料 ×3、金鱼饵 ×3", "奖励", "每日宝箱", 165, 1),
            ("领奖励（英雄）：集齐 5 个英雄：200 金币，万能碎片 +3", "奖励", "集齐 5 个英雄", 200, 1),
            ("领奖励（签到）：签到第 5 天，拿到 121 金币，万能碎片 +1", "奖励", "签到第 5 天", 121, 1),
            ("领奖励（宠物礼物）：柯基叼回来 16 金币", "奖励", "柯基叼回来", 16, 1),
            ("领奖励（宠物礼物）：柯基叼回来 金鱼饵 ×2、26 金币", "奖励", "柯基叼回来 金鱼饵 ×2", 26, 1),
            ("领奖励（春天的虫）：春天的虫集齐了，博物馆送你 60 金币", "奖励", "春天的虫集齐了", 60, 1),
            ("领奖励（信箱）：领到了（得 120 金币）", "奖励", "信箱", 120, 1),
            ("钓鱼：钓到普通的鲫鱼（0.41 kg），卖了 3 金币", "钓鱼", "钓到的鱼", 3, 1),
            ("钓鱼：钓到普通的鲫鱼（0.41 kg），卖了 5 金币（鱼饵花了 3 金币）", "钓鱼", "钓到的鱼", 5, 1),
            ("Fish: 钓到普通的草鱼（4.66 kg），卖了 6 金币", "钓鱼", "钓到的鱼", 6, 1),
            ("大鱼：少见 鲤鱼 2.33 kg · 卖了 4 金", "钓鱼", "钓到的鱼", 4, 1),
            ("大鱼：稀有 锦鲤 5.85 kg · 卖了 18 金破纪录+10 分", "钓鱼", "钓到的鱼", 18, 1),
            ("大鱼：深海鱼王 海怪巨鱿王 拉上来了 · 1,600 金 · 300 经验", "钓鱼", "深海鱼王 海怪巨鱿王", 1600, 1), // Until 2026-12-24
            ("大鱼：峡谷河道鱼王 熔岩鲟王 2,200 金币 已到账 350 经验", "钓鱼", "峡谷河道鱼王 熔岩鲟王", 2200, 1),
            ("挖矿：吃了 4 个面包，从第 21 层挖到第 26 层，得 紫水晶 ×4、煤 ×1、211 金币、金矿 ×9", "挖矿、潜水", "矿洞里的金币", 211, 1),
            ("挖矿：从第 1 层挖到第 2 层，得 195 金币、铁矿 ×5", "挖矿、潜水", "矿洞里的金币", 195, 1),
            ("挖矿：吃了 7 个面包，挖了第 6、26、81 层，得 紫水晶 ×3、728 金币", "挖矿、潜水", "矿洞里的金币", 728, 1),
            ("潜水：捞到 海马 ×1、古金币 ×2，任务奖金 58 金币，今天还能下水 1 次", "挖矿、潜水", "潜水任务", 58, 1),
            ("潜水：捞到 海马 ×1，宝箱里有 58 金币，今天还能下水 1 次", "挖矿、潜水", "潜水任务", 58, 1), // Versions before 1.11.0
            ("藏宝图：挖出一箱东西：738 金币、红宝石 ×1、黑珍珠 ×1、肥料 ×5", "藏宝图", "挖出一箱东西", 738, 1),
            ("峡谷狂潮：用阿卡丽打赢青铜，得 1,320 金币、15 枚徽记，用时 15 分 21 秒", "峡谷狂潮", "用阿卡丽打赢青铜", 1320, 1),
            ("峡谷狂潮：用阿卡丽在青铜坚持了 59 秒，得 35 金币", "峡谷狂潮", "用阿卡丽在青铜坚持了 59 秒", 35, 1),
            ("峡谷狂潮：结算了没打完的一局，得 240 金币", "峡谷狂潮", "结算了没打完的一局", 240, 1),
        ] {
            let all = incomes(&[(NOW, text)]);
            let [income] = &all[..] else { panic!("{all:?} for {text}") };
            assert_eq!((income.group, income.what.as_str(), income.gold, income.count), (group, what, gold, count), "{text}");
        }
    }

    #[test]
    fn one_entry_can_bring_several_amounts() {
        let short = |text: &str| incomes(&[(NOW, text)]).into_iter().map(|i| (i.group, i.what, i.gold)).collect::<Vec<_>>();
        let part = |group, what: &str, gold| (group, what.to_owned(), gold);
        assert_eq!(
            short("钓鱼：钓到普通的鲫鱼（0.43 kg），卖了 3 金币，图鉴新收录；升到 6 级，奖励 42 金币；完成悬赏：75 金币、金鱼饵 ×1"),
            [part("钓鱼", "钓到的鱼", 3), part("奖励", "升到 6 级", 42), part("钓鱼", "完成悬赏", 75)]
        );
        assert_eq!(short("钓鱼：钓到普通的小龙虾，只记分；完成悬赏：75 金币、金鱼饵 ×1"), [part("钓鱼", "完成悬赏", 75)]);
        assert_eq!(short("收获：收了 小麦 ×3；升到 8 级，奖励 56 金币"), [part("奖励", "升到 8 级", 56)]);
        assert_eq!(short("开地：开了第 8 块地（1,335 金币）；升到 9 级，奖励 63 金币"), [part("奖励", "升到 9 级", 63)]);
    }

    #[test]
    fn costs_and_prices_are_no_income() {
        for text in [
            "播种：种下 2 块小麦（种子 2 金币）",
            "升级：沃土升到 5 级（360 金币）",
            "升鱼竿：升到 3 级（360 金币）",
            "买缺的货（羊毛 ×2，112 金币）：买了 ˗ˋ小禾 的 2 个羊毛，花了 112 金币",
            "求购（羊毛 ×2，每个 58 金币）：挂出去了：收 2 个羊毛，一个 58 金币（先押 116 金币）",
            "撤掉求购（羊毛）：不收羊毛了，退回 58 金币",
            "摆摊（紫水晶 ×6，每个 45 金币）：摆出去 6 个紫水晶，一个 45 金币",
            "换掉亏本的订单（少赚约 60 金币）：已放弃这一单，下一单 30 分钟后来",
            "领奖励（宠物礼物）：柯基叼回来 金鱼饵 ×2",
            "钓鱼：钓到普通的鲫鱼（0.41 kg），放进仓库了（鱼饵花了 3 金币）",
            "钓鱼：大鱼上钩了（鱼饵花了 23 金币）",
            "领奖励（信箱）：领到了",
            "大鱼：少见 桃花鱼 0.32 kg · 只记分破纪录",
            "大鱼：稀有 大青鱼 17.63 kg · 放进仓库了图鉴新收录",
            "钓鱼：大鱼上钩了",
            "挖矿：从第 21 层挖到第 24 层，得 紫水晶 ×4、金矿 ×11",
            "挖矿：挖了第 6、26、81 层，得 紫水晶 ×4、金矿 ×11",
            "潜水：捞到 古金币 ×2，今天还能下水 1 次",
            "卖出（小麦）：仓库里没有这么多",
            "同意加好友 ˗ˋ小满：和 ˗ˋ小满 成了好友",
            "已启动",
            "已更新到 1.0.1",
            "1.0.1 没能启动，已经换回 1.0.0",
        ] {
            assert_eq!(incomes(&[(NOW, text)]), [], "{text}");
        }
    }

    #[test]
    fn the_same_goods_of_one_day_are_one_entry() {
        let all = incomes(&[
            (NOW - DAY, "卖出（小麦）：卖了 2 样东西，得 2 金币"),
            (NOW - 60, "卖出（小麦）：卖了 3 样东西，得 3 金币"),
            (NOW - 50, "钓鱼：钓到普通的鲫鱼（0.41 kg），卖了 3 金币"),
            (NOW - 40, "交订单：交了提莫的单子，拿到 121 金币"),
            (NOW - 30, "交订单：交了提莫的单子，拿到 130 金币"),
            (NOW - 20, "大鱼：少见 鲤鱼 2.33 kg · 卖了 4 金"),
            (NOW - 10, "卖出（豆浆）：卖了 1 样东西，得 45 金币"),
            (NOW, "卖出（小麦）：卖了 10 样东西，得 10 金币"),
        ]);
        let short: Vec<_> = all.iter().map(|i| (i.what.as_str(), i.count, i.gold, i.small)).collect();
        assert_eq!(short, [
            ("卖出小麦", 2, 2, true), ("卖出小麦", 13, 13, true), ("钓到的鱼", 2, 7, true),
            ("交了提莫的单子", 1, 121, false), ("交了提莫的单子", 1, 130, false), ("卖出豆浆", 1, 45, true),
        ]);
    }

    #[test]
    fn adds_up_each_kind_and_what_the_log_does_not_know() {
        let all = incomes(&[
            (NOW - DAY, "交订单：交了提莫的单子，拿到 121 金币"),
            (NOW - DAY, "领奖励（钓 6 条鱼）：任务完成：50 金币"),
            (NOW - 60, "卖出：卖了 12 样东西，得 12 金币"),
            (NOW, "大鱼：深海鱼王 海怪巨鱿王 拉上来了 · 1,600 金 · 300 经验"),
        ]);
        let line = |name, today, total, sum| Line { name, today, total, sum };
        let known = [
            line("卖东西", Some(12), 133, true),
            line("交订单", Some(0), 121, false),
            line("卖给商店", Some(12), 12, false),
            line("别的收入", Some(1600), 1650, true),
            line("奖励", Some(0), 50, false),
            line("钓鱼", Some(1600), 1600, false),
        ];
        let rest = |gold| line("应用没记到的", None, gold, true);
        let counted = |gold| line("游戏统计的总收入", None, gold, true);
        let lines = table(&all, 2000, NOW);
        assert_eq!(lines[..known.len()], known);
        assert_eq!(lines[known.len()..], [rest(217), counted(2000)]);
        assert_eq!(table(&all, 0, NOW), known, "the farm was not read yet");
        assert_eq!(table(&all, 1700, NOW)[known.len()..], [counted(1700)], "no amount below zero");
        assert_eq!(table(&[], 0, NOW), []);
    }

    #[test]
    fn tells_what_is_left_after_the_costs() {
        let came = incomes(&[(NOW - DAY, "交订单：交了提莫的单子，拿到 121 金币"), (NOW, "卖出：卖了 12 样东西，得 12 金币")]);
        let mut paid = Vec::new();
        for (at, text) in [
            (NOW - DAY, "开地：开了第 7 块地（235 金币）"),
            (NOW, "播种：种下 7 块小麦（种子 7 金币）"),
            (NOW, "求购（羊毛 ×1，每个 58 金币）：挂出去了：收 1 个羊毛，一个 58 金币（先押 58 金币）"),
        ] {
            costs::add(&mut paid, at, text);
        }
        let short = |count| balance(&came, &paid, count, NOW).map(|line| (line.name, line.today, line.total));
        // The game counts a deposit as spent, but it comes back or becomes goods.
        let counted = Count { earned: 5000, spent: 9000, ..Default::default() };
        assert_eq!(short(counted), [("赚了", Some(12), 5000), ("花了", Some(7), 8942), ("净赚", Some(5), -3942)]);
        let unread = Count::default();
        assert_eq!(short(unread), [("赚了", Some(12), 133), ("花了", Some(7), 242), ("净赚", Some(5), -109)], "the farm was not read yet");
    }

    #[test]
    fn reads_what_the_game_counted() {
        let bounty = |gold: i64, done: bool| json!({"gold": gold, "done": done});
        let me = json!({"level": 9, "stats": {"earned": 100, "spent": 40, "stall_gold": 61}, "wild": {"gold": 17}, "fishing": {"bounty": [bounty(75, true), bounty(390, false), bounty(120, true)]}});
        assert_eq!(Count::read(&me), Some(Count { earned: 100, spent: 40, level: 9, bounties: 195, players: 61, battles: 17 }));
        assert_eq!(Count::read(&json!({"level": 9})), None, "the farm of a neighbor does not tell");
    }

    #[test]
    fn finds_what_the_page_of_the_game_does_not_tell() {
        let before = Count { earned: 1000, level: 8, bounties: 120, ..Default::default() };
        let after = |earned, level, bounties| Count { earned, level, bounties, ..Default::default() };
        let words = |text: &str| text.to_owned();
        assert_eq!(untold(before, after(1004, 8, 120), 4), (0, words("")));
        assert_eq!(untold(before, after(1179, 8, 295), 4), (0, words("；完成悬赏：175 金币")));
        assert_eq!(untold(before, after(2663, 9, 120), 1600), (0, words("；升到 9 级，奖励 63 金币")));
        assert_eq!(untold(before, after(1242, 9, 295), 4), (0, words("；升到 9 级，奖励 63 金币；完成悬赏：175 金币")));
        assert_eq!(untold(before, after(1121, 9, 120), 0), (58, words("；升到 9 级，奖励 63 金币")), "the rest lay in a chest");
        assert_eq!(untold(before, after(1004, 8, 0), 4), (0, words("")), "the bounties of a new day");
        assert_eq!(untold(Count::default(), after(1004, 8, 120), 4), (0, words("")), "nothing is known about the time before");
        // Battles go on beside everything else, and each has an entry of its own.
        for (battles, now) in [(0, 900), (300, 1200), (1435, 900)] {
            let after = Count { battles: now, ..after(1958, 8, 120) };
            assert_eq!(untold(Count { battles, ..before }, after, 0), (58, words("")), "{battles} gold from battles before, {now} after");
        }
        for gold in [0, 175, 1175] {
            let (_, words) = untold(before, after(1000 + gold, 8, 120 + gold), 0);
            assert_eq!(told(&format!("大鱼：少见 鲤鱼 2.33 kg · 放进仓库了{words}")), gold, "its own words can be read again");
        }
    }

    #[test]
    fn adds_the_gold_that_was_in_the_mail() {
        let mail = "领奖励（信箱）：领到了";
        assert_eq!(with_gain(mail.into(), 1120), format!("{mail}（得 1,120 金币）"));
        assert_eq!(with_gain(format!("{mail}；升到 9 级，奖励 63 金币"), 183), format!("{mail}（得 120 金币）；升到 9 级，奖励 63 金币"));
        assert_eq!(with_gain(mail.into(), 0), mail);
        for text in ["领奖励（宠物礼物）：柯基叼回来 饲料 ×6", "领奖励（钓 6 条鱼）：任务完成：50 金币", "收获：收了 小麦 ×3", "已启动"] {
            assert_eq!(with_gain(text.into(), 360), text, "the player earned the rest on the page of the game");
        }
    }

    #[test]
    fn names_what_others_bought_from_the_stall() {
        let offer = |slot: i64, item: &str, n: i64| json!({"slot": slot, "item": item, "n": n, "price": 50});
        let name = |id: &str| format!("<{id}>");
        let before = json!([offer(0, "amethyst", 6), offer(1, "scarab", 3), null, offer(3, "emerald", 2)]);
        let after = json!([offer(0, "amethyst", 2), null, offer(2, "scarab", 1), offer(3, "emerald", 2)]);
        assert_eq!(bought(&before, &after, name), "有人买走了 4 个<amethyst>、2 个<scarab>");
        assert_eq!(bought(&before, &before, name), "有人买了摊上的东西");
        let twice = json!([offer(0, "scarab", 3), offer(1, "amethyst", 6), offer(2, "scarab", 3)]);
        assert_eq!(bought(&twice, &after, name), "有人买走了 5 个<scarab>、4 个<amethyst>", "two offers of the same");
    }
}

//! What the farm paid for, read from the entries in its log.

use crate::thefts::{local, Day};

const GOODS: &str = "买别人的货";
const BAIT: &str = "鱼饵";
const OTHER: &str = "其他";

/// The line of the table for what is paid once and then helps to earn more.
pub const INVESTED: &str = "一次性升级";

/// A line of the table with the actions that belong to it.
pub type Group = (&'static str, &'static [&'static str]);

/// The lines of the table. Early versions wrote their logs in English.
const LASTING: [Group; 8] = [
    ("农场天赋", &["升级", "Upgrade"]),
    ("鱼竿、机器、镐子", &["升鱼竿", "升渔具", "加机器", "盖加工坊", "升级镐子", "升级氧气瓶", "升级潜水服", "升级脚蹼", "升级头灯"]),
    ("宠物", &["领养宠物", "训练宠物"]),
    ("开地、栏位", &["开地", "New plot", "扩栏位"]),
    ("稻草人、装饰、看门狗", &["稻草人", "买装饰", "看门狗", "洒水器"]),
    ("买动物", &["买动物"]),
    ("健身、英雄", &["健身", "升级英雄", "解锁英雄"]),
    ("峡谷强化", &["峡谷强化"]),
];
const DAILY: [Group; 5] = [
    ("种子、肥料", &["播种", "Plant", "买肥料", "Buy"]),
    (GOODS, &["买缺的货", WANT]),
    ("饲料、零食、配种", &["买饲料", "买零食", "配种"]),
    (BAIT, &["钓鱼"]),
    (OTHER, &["买东西"]),
];
const WANT: &str = "求购";
/// Small things that are bought again and again.
const SUPPLIES: [(&str, &str); 7] =
    [("播种", "种子"), ("Plant", "种子"), ("买肥料", "肥料"), ("Buy", "肥料"), ("买饲料", "饲料"), ("买零食", "零食"), ("钓鱼", BAIT)];

#[derive(Clone, Debug, PartialEq)]
pub struct Cost {
    pub at: i64,
    pub day: Day,
    /// Hours and minutes.
    pub time: String,
    /// The line of the table that it belongs to.
    pub group: &'static str,
    pub what: String,
    pub gold: i64,
    /// Gold left with the game for goods that nobody has sold to the farm yet, also after it came back.
    pub deposit: i64,
    /// Something small like seeds that is bought again and again. One entry stands for all of a day.
    pub supply: bool,
    pub times: usize,
    /// The goods that the farm asks for, as long as others may still sell them.
    wanted: Option<String>,
}

/// One line of the table.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub name: &'static str,
    /// Nothing where only the total is known.
    pub today: Option<i64>,
    pub total: i64,
    /// Whether it stands for itself or adds up the lines below it.
    pub sum: bool,
}

impl Line {
    /// Adds up amounts of gold with their days.
    pub fn of(name: &'static str, sum: bool, amounts: impl Iterator<Item = (Day, i64)>, today: Day) -> Self {
        let (mut of_today, mut total) = (0, 0);
        for (day, gold) in amounts {
            total += gold;
            of_today += if day == today { gold } else { 0 };
        }
        Self { name, today: Some(of_today), total, sum }
    }

    /// A line for all of these groups, and one for each of them. The amounts come with their day and group.
    pub fn of_groups(name: &'static str, groups: &[Group], amounts: &[(Day, &str, i64)], today: Day) -> Vec<Self> {
        let within = |wanted: &'static str| amounts.iter().filter(move |(_, group, _)| *group == wanted).map(|a| (a.0, a.2));
        let all = Self::of(name, true, groups.iter().flat_map(|(group, _)| within(group)), today);
        std::iter::once(all).chain(groups.iter().map(|(group, _)| Self::of(group, false, within(group), today))).collect()
    }
}

/// Adds what the game counted itself, and what of that the other lines do not know. Lines without gold are left out.
pub fn completed(mut lines: Vec<Line>, known: i64, counted: i64, [rest, all]: [&'static str; 2]) -> Vec<Line> {
    if counted > 0 {
        let line = |name, total| Line { name, today: None, total, sum: true };
        lines.extend([line(rest, counted - known), line(all, counted)]);
    }
    lines.retain(|line| line.total > 0);
    lines
}

/// The line of the table for an action.
fn group(action: &str) -> Option<&'static str> {
    LASTING.iter().chain(&DAILY).find(|(_, actions)| actions.contains(&action)).map(|(name, _)| *name)
}

/// The name of the action, what it was done with, and the answer of the game.
pub fn parts(text: &str) -> Option<(&str, &str, &str)> {
    let (at, mark) = ["：", ": "].into_iter().filter_map(|mark| Some((text.find(mark)?, mark))).min()?;
    let (title, answer) = (&text[..at], &text[at + mark.len()..]);
    let (action, with) = title.split_once('（').unwrap_or((title, ""));
    Some((action, with, answer))
}

/// The amount of gold that follows one of these marks.
fn gold_after(answer: &str, marks: &[&str]) -> Option<i64> {
    let amount = |rest: &str| rest.split_once(" 金币")?.0.replace(',', "").parse().ok();
    marks.iter().find_map(|mark| answer.split(mark).skip(1).find_map(amount))
}

/// What the game took. Any other amount is income or the price of one piece.
fn paid(action: &str, answer: &str) -> Option<i64> {
    let known: &[&str] = if group(action).is_some() { &["种子 ", "先押 ", "（"] } else { &[] };
    gold_after(answer, &["花了 "]).or_else(|| gold_after(answer, known))
}

/// The offer to other players that still stands for these goods.
fn asked<'a>(costs: &'a mut [Cost], item: &str) -> Option<&'a mut Cost> {
    costs.iter_mut().rev().find(|c| c.wanted.as_deref() == Some(item))
}

/// Takes over what an entry of the log says about gold that was paid or came back.
pub fn add(costs: &mut Vec<Cost>, at: i64, text: &str) {
    let Some((action, with, answer)) = parts(text) else { return };
    if action == "撤掉求购" {
        let back = gold_after(answer, &["退回 "]);
        if let Some((cost, back)) = asked(costs, with.trim_end_matches('）')).zip(back) {
            cost.settle(back);
            cost.wanted = None;
        }
        return;
    }
    let Some(gold) = paid(action, answer) else { return };
    let (day, time) = local(at);
    let group = group(action).unwrap_or(OTHER);
    let cost = |what: &str| Cost { at, day, time: time.clone(), group, what: what.into(), gold, deposit: 0, supply: false, times: 1, wanted: None };
    if action == WANT {
        let goods = with.split('，').next().unwrap_or(with);
        let item = goods.split(" ×").next().unwrap_or(goods);
        let what = format!("求购{item}");
        // Nobody asks twice for the same at once, so the game has all of the goods before.
        if let Some(before) = asked(costs, item) {
            before.settle(0);
            before.wanted = None;
        }
        costs.push(Cost { gold: 0, deposit: gold, wanted: Some(item.into()), ..cost(&what) });
    } else if let Some((_, name)) = SUPPLIES.iter().find(|(bought, _)| *bought == action) {
        match costs.iter_mut().rev().take_while(|c| c.day == day).find(|c| c.what == *name) {
            Some(sum) => (sum.gold, sum.times) = (sum.gold + gold, sum.times + 1),
            None => costs.push(Cost { supply: true, ..cost(name) }),
        }
    } else {
        let what = answer.split(['（', '，', '；', '：']).next().unwrap_or(answer);
        costs.push(cost(what));
    }
}

/// Finds out how much of the deposits has become goods. `left` tells what the game still holds for an item.
pub fn settle(costs: &mut [Cost], left: impl Fn(&str) -> Option<i64>) {
    for cost in costs {
        if let Some(item) = &cost.wanted {
            let left = left(item);
            cost.settle(left.unwrap_or(0));
            cost.wanted = cost.wanted.take().filter(|_| left.is_some());
        }
    }
}

/// Adds what the game took to an entry of the log, when the answer of the game does not say it.
pub fn with_price(text: String, taken: i64) -> String {
    let silent = parts(&text).is_some_and(|(action, _, answer)| group(action).is_some() && paid(action, answer).is_none());
    if !silent || taken <= 0 {
        return text;
    }
    let end = text.find("；升到").unwrap_or(text.len());
    format!("{}（花了 {taken} 金币）{}", &text[..end], &text[end..])
}

/// Adds what the bait cost to an entry about a catch, which may go on with a bounty or a new level.
pub fn with_bait(text: &str, gold: i64) -> String {
    if gold <= 0 {
        return text.into();
    }
    let (catch, rest) = text.split_at(text.find('；').unwrap_or(text.len()));
    format!("{catch}（鱼饵花了 {gold} 金币）{rest}")
}

/// Adds up the costs. `spent` is what the game counted itself.
pub fn table(costs: &[Cost], spent: i64, now: i64) -> Vec<Line> {
    let today = local(now).0;
    let amounts: Vec<(Day, &str, i64)> = costs.iter().map(|c| (c.day, c.group, c.gold)).collect();
    let mut lines = Line::of_groups(INVESTED, &LASTING, &amounts, today);
    lines.extend(Line::of_groups("日常开销", &DAILY, &amounts, today));
    lines.push(Line::of("求购押金", true, costs.iter().map(|c| (c.day, c.deposit)), today));
    let known = costs.iter().map(|c| c.gold + c.deposit).sum();
    completed(lines, known, spent, ["应用没记到的花费", "游戏统计的总花费"])
}

impl Cost {
    /// `left` of the gold paid in advance is still a deposit or came back.
    fn settle(&mut self, left: i64) {
        let all = self.gold + self.deposit;
        self.deposit = left.clamp(0, all);
        self.gold = all - self.deposit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_981_000; // In the evening
    const DAY: i64 = 24 * 60 * 60;

    fn costs(entries: &[(i64, &str)]) -> Vec<Cost> {
        let mut costs = Vec::new();
        entries.iter().for_each(|(at, text)| add(&mut costs, *at, text));
        costs
    }

    #[test]
    fn reads_what_was_paid() {
        for (text, group, what, gold) in [
            ("播种：种下 2 块小麦（种子 2 金币）", "种子、肥料", "种子", 2),
            ("Plant: 种下 1 块小麦（种子 1 金币）", "种子、肥料", "种子", 1),
            ("Buy: 买了 5 个肥料（25 金币）", "种子、肥料", "肥料", 25),
            ("买饲料：买了 10 份饲料（10 金币）", "饲料、零食、配种", "饲料", 10),
            ("配种：两只绵羊配上了，12 小时后生（花了 20 金币）", "饲料、零食、配种", "两只绵羊配上了", 20),
            ("升级：沃土升到 5 级（360 金币）", "农场天赋", "沃土升到 5 级", 360),
            ("升级潜水服：潜水服升到 1 级（花了 335 金币）", "鱼竿、机器、镐子", "潜水服升到 1 级", 335),
            ("峡谷强化（拾取）：拾取升到 1 级（花了 200 金币）", "峡谷强化", "拾取升到 1 级", 200),
            ("升级脚蹼：脚蹼升到 1 级（花了 165 金币）", "鱼竿、机器、镐子", "脚蹼升到 1 级", 165),
            ("升级头灯：头灯升到 1 级（花了 265 金币）", "鱼竿、机器、镐子", "头灯升到 1 级", 265),
            ("开地：开了第 8 块地（1,335 金币）；升到 9 级，奖励 60 金币", "开地、栏位", "开了第 8 块地", 1335),
            ("买动物：买了一只母蚯蚓（27 金币），记得喂饲料", "买动物", "买了一只母蚯蚓", 27),
            ("训练宠物：屎壳郎升到 2 级：扫一坨屎多得 1 袋肥料（花了 134 金币）", "宠物", "屎壳郎升到 2 级", 134),
            ("买缺的货（羊毛 ×2，112 金币）：买了 ˗ˋ小禾 的 2 个羊毛，花了 112 金币", GOODS, "买了 ˗ˋ小禾 的 2 个羊毛", 112),
            ("解锁英雄（亚托克斯）：用 万能碎片 3 解锁了亚托克斯（花了 9 金币）", "健身、英雄", "用 万能碎片 3 解锁了亚托克斯", 9),
            ("钓鱼：钓到普通的小龙虾（0.04 kg），卖了 1 金币（鱼饵花了 3 金币）", "鱼饵", "鱼饵", 3),
            ("钓鱼：钓到普通的鲫鱼（0.43 kg），放进仓库了（鱼饵花了 3 金币）；完成悬赏：75 金币、金鱼饵 ×1", "鱼饵", "鱼饵", 3),
            ("钓鱼：大鱼上钩了（鱼饵花了 23 金币）", "鱼饵", "鱼饵", 23),
            ("买东西：买了 2 个金饵（100 金币）", "其他", "买了 2 个金饵", 100),
            ("一个新的按钮：弄好了，花了 5 金币", "其他", "弄好了", 5),
        ] {
            let all = costs(&[(NOW, text)]);
            let [cost] = &all[..] else { panic!("{all:?} for {text}") };
            assert_eq!((cost.group, cost.what.as_str(), cost.gold, cost.deposit, cost.times), (group, what, gold, 0, 1), "{text}");
        }
    }

    #[test]
    fn income_and_prices_are_no_costs() {
        for text in [
            "卖出：卖了 12 样东西，得 12 金币",
            "钓鱼：钓到普通的小龙虾（0.04 kg），卖了 1 金币",
            "摆摊（紫水晶 ×6，每个 45 金币）：摆出去 6 个紫水晶，一个 45 金币",
            "换掉亏本的订单（少赚约 60 金币）：已放弃这一单，下一单 30 分钟后来",
            "卖给 ˗ˋ小满（锋喙鸟蛋 ×1，到手 61 金币）：卖给 ˗ˋ小满 1 个锋喙鸟蛋，到手 61 金币",
            "卖动物：卖掉了鸽子，拿回 50 金币",
            "领奖励（钓 6 条鱼）：任务完成：50 金币",
            "一个新的按钮：弄好了（得 5 金币），另外（5 金币）",
            "挖矿：从第 16 层挖到第 18 层，得 紫水晶 ×1、195 金币",
            "买动物：金币不够，要 300 金币",
            "撤掉求购（羊毛）：不收羊毛了，退回 58 金币",
            "加好友 ˗ˋ小满：给 ˗ˋ小满 发了好友申请",
            "已启动",
            "已更新到 1.0.1",
            "1.0.1 没能启动，已经换回 1.0.0",
        ] {
            assert_eq!(costs(&[(NOW, text)]), [], "{text}");
        }
    }

    #[test]
    fn seeds_of_one_day_are_one_entry() {
        let all = costs(&[
            (NOW - DAY, "播种：种下 2 块小麦（种子 2 金币）"),
            (NOW - 60, "播种：种下 3 块小麦（种子 3 金币）"),
            (NOW - 30, "升级：沃土升到 5 级（360 金币）"),
            (NOW - 20, "升级：沃土升到 6 级（400 金币）"),
            (NOW, "播种：种下 4 块小麦（种子 4 金币）"),
        ]);
        let short: Vec<_> = all.iter().map(|c| (c.what.as_str(), c.times, c.gold, c.supply)).collect();
        assert_eq!(short, [("种子", 1, 2, true), ("种子", 2, 7, true), ("沃土升到 5 级", 1, 360, false), ("沃土升到 6 级", 1, 400, false)]);
    }

    #[test]
    fn a_deposit_is_a_cost_only_when_somebody_sold_the_goods() {
        let wool = (NOW, "求购（羊毛 ×2，每个 58 金币）：挂出去了：收 2 个羊毛，一个 58 金币（先押 116 金币）");
        let berries = (NOW, "求购（蓝莓 ×29，每个 3 金币）：挂出去了：收 29 个蓝莓，一个 3 金币（先押 87 金币）");
        let short = |all: &[Cost]| all.iter().map(|c| (c.group, c.what.clone(), c.gold, c.deposit)).collect::<Vec<_>>();
        let entry = |item: &str, gold, deposit| (GOODS, format!("求购{item}"), gold, deposit);

        let mut all = costs(&[wool, berries]);
        assert_eq!(short(&all), [entry("羊毛", 0, 116), entry("蓝莓", 0, 87)]);
        settle(&mut all, |item| Some(if item == "羊毛" { 58 } else { 87 }));
        assert_eq!(short(&all), [entry("羊毛", 58, 58), entry("蓝莓", 0, 87)], "one of them was sold to the farm");
        // Taken back, with 28 of the berries already there.
        add(&mut all, NOW, "撤掉求购（蓝莓）：不收蓝莓了，退回 3 金币");
        settle(&mut all, |_| None);
        assert_eq!(short(&all), [entry("羊毛", 116, 0), entry("蓝莓", 84, 3)], "the game no longer asks for wool, so all of it came");

        // The next one for the same goods stands for itself.
        add(&mut all, NOW, wool.1);
        settle(&mut all, |_| Some(116));
        add(&mut all, NOW, "撤掉求购（羊毛）：不收羊毛了，退回 116 金币");
        assert_eq!(short(&all), [entry("羊毛", 116, 0), entry("蓝莓", 84, 3), entry("羊毛", 0, 116)]);
        assert_eq!(short(&costs(&[wool, wool])), [entry("羊毛", 116, 0), entry("羊毛", 0, 116)], "nobody asks twice at once");
    }

    #[test]
    fn adds_up_each_group_and_what_the_app_did_not_spend() {
        let all = costs(&[
            (NOW - DAY, "播种：种下 2 块小麦（种子 2 金币）"),
            (NOW - DAY, "开地：开了第 7 块地（235 金币）"),
            (NOW - DAY, "求购（羊毛 ×1，每个 58 金币）：挂出去了：收 1 个羊毛，一个 58 金币（先押 58 金币）"),
            (NOW - 60, "升级：沃土升到 5 级（360 金币）"),
            (NOW, "播种：种下 7 块小麦（种子 7 金币）"),
        ]);
        let line = |name, today, total, sum| Line { name, today, total, sum };
        let known = [
            line("一次性升级", Some(360), 595, true),
            line("农场天赋", Some(360), 360, false),
            line("开地、栏位", Some(0), 235, false),
            line("日常开销", Some(7), 9, true),
            line("种子、肥料", Some(7), 9, false),
            line("求购押金", Some(0), 58, true),
        ];
        let rest = |gold| line("应用没记到的花费", None, gold, true);
        let counted = |gold| line("游戏统计的总花费", None, gold, true);
        let lines = table(&all, 1000, NOW);
        assert_eq!(lines[..known.len()], known);
        assert_eq!(lines[known.len()..], [rest(338), counted(1000)]);
        assert_eq!(table(&all, 0, NOW), known, "the farm was not read yet");
        assert_eq!(table(&all, 500, NOW)[known.len()..], [counted(500)], "no amount below zero");
        assert_eq!(table(&[], 40, NOW), [rest(40), counted(40)]);
        assert_eq!(table(&[], 0, NOW), []);
    }

    #[test]
    fn tells_what_the_bait_for_a_fish_cost() {
        assert_eq!(with_bait("钓鱼：大鱼上钩了", 23), "钓鱼：大鱼上钩了（鱼饵花了 23 金币）");
        let bounty = |bait: &str| format!("钓鱼：钓到普通的鲫鱼（0.43 kg），卖了 3 金币{bait}；完成悬赏：75 金币、金鱼饵 ×1");
        assert_eq!(with_bait(&bounty(""), 3), bounty("（鱼饵花了 3 金币）"), "in front of what else the fish brought");
        assert_eq!(with_bait("钓鱼：大鱼上钩了", 0), "钓鱼：大鱼上钩了", "late casts of a contest cost nothing");
    }

    #[test]
    fn adds_the_price_that_the_game_does_not_tell() {
        let machine = "加机器：加工坊多了一个台子，现在能同时做 3 样";
        assert_eq!(with_price(machine.into(), 500), format!("{machine}（花了 500 金币）"));
        assert_eq!(with_price(format!("{machine}；升到 9 级，奖励 60 金币"), 500), format!("{machine}（花了 500 金币）；升到 9 级，奖励 60 金币"));
        assert_eq!(costs(&[(NOW, &with_price(machine.into(), 500))])[0].gold, 500);
        for text in ["升级：沃土升到 5 级（360 金币）", "收获：收了 3 块地", "已启动"] {
            assert_eq!(with_price(text.into(), 360), text, "it is told already, or the player spent the gold on the page of the game");
        }
        assert_eq!(with_price(machine.into(), 0), machine);
    }
}

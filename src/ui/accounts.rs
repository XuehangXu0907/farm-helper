//! The page about gold: what came in and was spent in all, by kind, and every single amount.

use super::parts::{lines, note};
use crate::bot::{now, Shared};
use crate::costs::{self, Cost, Line};
use crate::income::{self, Income};
use crate::lang::say;
use crate::menu::grouped;
use crate::thefts::{self, Day};
use crate::theme::{bold, *};
use eframe::egui::{Align, Button, RichText, Ui};

const AMOUNT: f32 = 90.0; // A column with gold
const CLOCK: f32 = 60.0;
const DAY: f32 = 100.0;

/// Which amounts the list shows.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Shown {
    #[default]
    All,
    Earned,
    Spent,
}

/// What came in, what was spent, and what is left of it.
pub fn balance(ui: &mut Ui, shared: &Shared) {
    let balance = income::balance(&shared.incomes, &shared.costs, shared.count, now() as i64);
    table(ui, &balance);
    let left = &balance[2];
    let kinds = costs::table(&shared.costs, 0, now() as i64);
    let invested = kinds.iter().find(|line| line.name == costs::INVESTED).and_then(|line| line.today).unwrap_or(0);
    if invested > 0 {
        let usual = grouped(left.today.unwrap_or(0) + invested);
        note(ui, &format!("今天有 {} 花在升级、开地这些一次性的上面。不算它们，今天净赚 {usual}。", grouped(invested)));
    }
    if left.total < 0 {
        note(ui, "一共花的比赚的多，是因为金币也能从农场外面来。");
    }
    note(ui, "单位是金币，今天从 0 点算起。一共赚了、花了多少是游戏自己统计的，今天的和下面的分类按应用的记录。");
}

/// Where the gold came from, added up by kind.
pub fn earnings(ui: &mut Ui, shared: &Shared) {
    let earned = income::table(&shared.incomes, shared.count.earned, now() as i64);
    if earned.is_empty() {
        note(ui, "还没有收入。卖了东西、交了订单、领了奖励以后，赚在哪里、赚了多少都会记在这里。");
        return;
    }
    table(ui, &earned);
    if has(&earned, "应用没记到的") {
        note(ui, "应用没记到的：你在网页上自己赚的，装应用以前赚的，还有旧版没写进日志的悬赏、升级奖励和潜水任务。");
    }
}

/// What the gold went into, added up by kind.
pub fn spending(ui: &mut Ui, shared: &Shared) {
    let spent = costs::table(&shared.costs, shared.count.spent, now() as i64);
    if spent.is_empty() {
        note(ui, "还没有花费。买了东西以后，花在哪里、花了多少都会记在这里。");
        return;
    }
    table(ui, &spent);
    if has(&spent, "应用没记到的花费") {
        note(ui, "应用没记到的花费：总花费减去应用记到的，比如你在网页上买的，装应用以前花的，还有旧版没写进日志的鱼饵钱。");
    }
    if has(&spent, "求购押金") {
        note(ui, "求购押金：挂求购时先押下、还没换成货的钱，撤掉就退回来，所以总账里不算。换到货的部分算在“买别人的货”里。");
    }
}

fn has(table: &[Line], name: &str) -> bool {
    table.iter().any(|line| line.name == name)
}

/// A line for each kind, with its gold of today and in all.
fn table(ui: &mut Ui, table: &[Line]) {
    let head = |text: &str| RichText::new(say(text)).size(SMALL).color(MUTED);
    lines(ui, &[()], |(), width| {
        (SURFACE, vec![(head(""), width - 2.0 * AMOUNT, Align::Min), (head("今天"), AMOUNT, Align::Max), (head("一共"), AMOUNT, Align::Max)])
    });
    lines(ui, table, |line, width| {
        let words = |text: String| if line.sum { RichText::new(text).font(bold(BODY)) } else { RichText::new(text) };
        let today = match line.today {
            Some(0) => RichText::new("0").color(MUTED),
            Some(gold) => words(grouped(gold)),
            None => RichText::new(""),
        };
        let indent = if line.sum { 0.0 } else { 16.0 };
        let cells = vec![
            (RichText::new(""), indent, Align::Min),
            (words(say(line.name)), width - 2.0 * AMOUNT - indent, Align::Min),
            (today, AMOUNT, Align::Max),
            (words(grouped(line.total)), AMOUNT, Align::Max),
        ];
        (if line.sum { SHADE } else { SURFACE }, cells)
    });
    ui.add_space(6.0);
}

/// Something that came in or was spent, or all of the same kind on one day.
struct Amount<'a> {
    at: i64,
    day: Day,
    time: &'a str,
    what: &'a str,
    /// Below zero when it was spent.
    gold: i64,
    /// How many pieces or how often, when it is added up over the day.
    added: Option<i64>,
}

impl<'a> From<&'a Income> for Amount<'a> {
    fn from(income: &'a Income) -> Self {
        let added = income.small.then_some(income.count);
        Self { at: income.at, day: income.day, time: &income.time, what: &income.what, gold: income.gold, added }
    }
}

impl<'a> From<&'a Cost> for Amount<'a> {
    fn from(cost: &'a Cost) -> Self {
        let added = cost.supply.then_some(cost.times as i64);
        Self { at: cost.at, day: cost.day, time: &cost.time, what: &cost.what, gold: -cost.gold, added }
    }
}

/// Everything that came in or was spent, the latest first, with a line for each day. What happens again and again is
/// added up at the top of its day.
pub fn amounts(ui: &mut Ui, shared: &Shared, shown: &mut Shown) {
    enum Row<'a> {
        Day(String, String, i64),
        Amount(&'a Amount<'a>, bool),
    }
    // Of the same moment, what came in is the result of what was paid, so it is the later one.
    let mut all: Vec<Amount> = shared.costs.iter().map(Amount::from).chain(shared.incomes.iter().map(Amount::from)).collect();
    all.retain(|a| a.gold != 0);
    if all.is_empty() {
        note(ui, "赚了多少、花了多少、什么时候，会一笔一笔列在这里。");
        return;
    }
    ui.horizontal(|ui| {
        for (choice, name) in [(Shown::All, "全部"), (Shown::Earned, "只看赚的"), (Shown::Spent, "只看花的")] {
            if ui.add(Button::new(say(name)).selected(*shown == choice)).clicked() {
                *shown = choice;
            }
        }
    });
    ui.add_space(4.0);
    all.retain(|a| *shown == Shown::All || (a.gold > 0) == (*shown == Shown::Earned));
    if all.is_empty() {
        note(ui, if *shown == Shown::Earned { "还没有赚到金币。" } else { "还没有花过金币。" });
        return;
    }
    all.sort_by_key(|a| a.at);
    let mut rows = Vec::with_capacity(all.len());
    for day in all.chunk_by(|a, b| a.day == b.day).rev() {
        let sum = |sign: i64| day.iter().map(|a| (a.gold * sign).max(0)).sum::<i64>();
        let (came, spent) = (sum(1), sum(-1));
        let words = if *shown == Shown::All { format!("赚 {}，花 {}", grouped(came), grouped(spent)) } else { String::new() };
        rows.push(Row::Day(thefts::day_name(day[0].day, now() as i64), words, came - spent));
        let (single, mut added): (Vec<&Amount>, Vec<&Amount>) = day.iter().rev().partition(|a| a.added.is_none());
        added.sort_by_key(|a| (a.gold < 0, -a.gold.abs()));
        rows.extend(added.into_iter().chain(single).enumerate().map(|(i, amount)| Row::Amount(amount, i % 2 == 0)));
    }
    let signed = |gold: i64| if gold > 0 { format!("+{}", grouped(gold)) } else { grouped(gold) };
    lines(ui, &rows, |row, width| match row {
        Row::Day(day, words, gold) => {
            let cells = vec![
                (RichText::new(say(day)).font(bold(BODY)), DAY, Align::Min),
                (RichText::new(say(words)).size(SMALL).color(MUTED), width - DAY - AMOUNT, Align::Min),
                (RichText::new(signed(*gold)).font(bold(BODY)), AMOUNT, Align::Max),
            ];
            (SURFACE, cells)
        }
        Row::Amount(amount, shaded) => {
            let what = match amount.added {
                Some(count) if amount.gold > 0 => format!("{} ×{}", amount.what, grouped(count)),
                Some(times) if times > 1 => format!("{}（{} 次）", amount.what, grouped(times)),
                _ => amount.what.to_owned(),
            };
            let time = if amount.added.is_some() { "合计" } else { amount.time };
            let cells = vec![
                (RichText::new(say(time)).color(MUTED), CLOCK, Align::Min),
                (RichText::new(say(&what)), width - CLOCK - AMOUNT, Align::Min),
                (RichText::new(signed(amount.gold)).color(if amount.gold > 0 { LEAF } else { INK }), AMOUNT, Align::Max),
            ];
            (if *shaded { SHADE } else { SURFACE }, cells)
        }
    });
}

//! The switches: everything the app can do on its own, with the setting and the words of each one.

use crate::bot::Config;
use std::collections::BTreeSet;

macro_rules! switches {
    ($($auto:ident $setting:ident $name:literal $note:literal;)*) => {
        /// Something the app can do on its own.
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub enum Auto {
            $($auto,)*
        }

        impl Auto {
            pub const ALL: &[Auto] = &[$(Auto::$auto,)*];

            pub fn is_on(self, config: &Config) -> bool {
                match self {
                    $(Auto::$auto => config.$setting,)*
                }
            }

            pub fn setting(self, config: &mut Config) -> &mut bool {
                match self {
                    $(Auto::$auto => &mut config.$setting,)*
                }
            }

            fn key(self) -> &'static str {
                match self {
                    $(Auto::$auto => stringify!($setting),)*
                }
            }

            /// Its name, and what is good to know about it.
            pub fn words(self) -> (&'static str, &'static str) {
                match self {
                    $(Auto::$auto => ($name, $note),)*
                }
            }
        }
    };
}

switches! {
    Harvest harvest "收获" "熟了就收";
    Plant plant "播种" "地空了就种";
    Water water "浇水" "浇过的快两成";
    Fertilize fertilize "施肥" "省下的时间比肥料值钱才施";
    BuyFertilizer buy_fertilizer "买肥料" "不够用时买";
    PlantForOrders plant_for_orders "先种订单缺的菜" "亏本的不种";
    BuyPlots buy_plots "开新地" "等级和金币够了就开";
    Gather gather "采集和打扫" "地里冒出来的都采，屎都扫掉";
    Bugs bugs "抓虫" "在后台打开网页真的去抓";
    Animals tend_animals "照看动物" "收、喂、摸，饲料不够就买";
    Treats treats "喂零食" "每天买来喂，好感高了更容易多产一个";
    BuyAnimals buy_animals "买动物、扩栏位" "空栏位挑最赚的买";
    SwapAnimals swap_animals "换更好的动物" "好得多，四天内能回本才换";
    Breed breed "配种" "有稀有产物就放进去升一星，没用的幼崽送走";
    Pets pets "换宠物和训练" "钓鱼、收菜、打扫、挖矿时换上有用的";
    Goods make_goods "机器空着就做" "先做订单要的和面包，再做最赚的";
    Crafts collect_crafts "做好了就收" "";
    Orders deliver_orders "交订单、装货船" "东西够了就交，占额度最多的最后交。货船停得短，划算的货先备好一箱";
    SkipOrders skip_orders "换掉差的订单" "做不了、亏本或赚头小就换，今天交不了的只留好单";
    Club club "交公会订单" "凑够领奖的份数才一次交齐，没凑够前留着不卖";
    Market market "买订单缺的货" "先买摊上的，再挂求购，金币留 2 万。镐子和潜水装备缺的料也买";
    SellWanted sell_wanted "卖给求购的人" "扣掉手续费，比自己用和卖商店都不亏才卖，给订单和货船囤的、今天下矿要的先留着。出价高的，机器专门为它做";
    Stall stall "摆摊" "没别的用处的先加价摆，一天没人买再卖掉";
    Sell sell_spare "卖掉多余的" "每样留够一单，也留够货船的一箱，贵的加工品留够两单；亏本不卖，种不了的菜全卖";
    Fish fish "自动钓鱼" "先去有悬赏的钓点，平时带上金鱼饵";
    LandBigFish land_big_fish "溜大鱼" "在后台打开网页真的去溜";
    Contest contest "钓鱼大赛" "湖边的那种，在岸边每竿付 3 金币饵钱。只钓能卖钱的前 30 竿，期间不收菜不偷菜";
    SeaContest sea_contest "海钓大赛" "坐船出海的那种，每竿付 23 金币饵钱。只钓能卖钱的前 30 竿，期间不收菜不偷菜";
    Mine mine "挖矿" "体力够 30 点就去。先看遍电梯能到的每一层，哪里每点体力最赚就挖哪里，不是越深越好。也炼锭、升级镐子";
    MineFood mine_food "下矿前吃面包" "吃多出来的，吃到当天的上限";
    Dive dive "自动潜水" "在后台打开网页真的去潜";
    Towns towns "城镇日常" "每天 3 件委托，划算的都做，有的要在镇上走过去捡东西。跟镇上每个人说话，送一样他们喜欢的便宜东西，好感高了回送肥料、零食和英雄碎片。祖安的炼金实验室和泵站盖好以后，每天的配方和管道也解";
    Treasure treasure "挖宝大赛" "每天一场，挖到第一个宝箱就有参与奖，马上回来，不争名次。最后一分钟再去挖大宝箱，挖满 3 铲拿 1 枚海盗金币。在岛上时不收菜不偷菜";
    Maps maps "买藏宝图去挖" "每周用徽记换 1 张，海盗金币够了也换。换来就打开，去农场里的红叉挖出金币和宝石。挖矿和换宠物都开着时，先攒海盗金币换寻宝鼹鼠，带它挖矿赚得更多";
    Wild wild "自动打峡谷" "在后台打开网页真的去打，不显示画面，几乎不占 CPU，内存约 450 MB。用阿卡丽打青铜，把当天的金币和徽记领满，一局约 15 分钟。农场照常干活，比赛前和全屏时不开新局。你自己在网页上打的时候它不打，等你打完 10 分钟再开";
    WildHeroes wild_heroes "每个英雄都通关" "还没赢过的英雄轮流去打青铜，赢一局就算通关。输了先换下一个，一个英雄一天最多 6 局。都通关以后照常打";
    Steal steal "偷菜" "菜熟后 15 分钟内只有主人能收，能偷后随机等 1 到 5 秒去偷";
    Help help "帮邻居浇水" "看邻居时顺手浇，用完每天的次数";
    Friends friends "自动加好友" "有人申请就同意。每 10 分钟逛一家外面的农场，8 级以上还在玩的就发申请，3 天没回应就撤回。好友的菜也能偷";
    Poop poop "给好友拉屎" "看好友时顺手拉，每家每天一坨，用完每天的次数。对方扫掉能得肥料，你自己的其他农场优先";
    Rewards claim_rewards "领奖励" "签到、任务、成就、信箱，能领就领";
    Tasks tasks "凑每日任务的货" "任务要装船时，先凑出一箱";
    Donate donate "捐给博物馆" "缺的先捐一个，捐了拿不回来";
    Upgrade upgrade "买升级" "加工坊、机器和鱼竿够条件就买。加成和潜水装备先升回本快的，要 10 天以上的等 9 级、6 个栏位以后，90 天还回不了本的不升。渔获算不出能赚多少，也不升";
    Heroes heroes "解锁英雄" "碎片够了就解锁，按加成挑，选了不能退";
    Gym gym "去健身房" "有闲钱才练，先练回本快的";
}

impl Auto {
    /// This switch only matters while one of these is on. None of them means that it always does.
    fn needs(self) -> &'static [Auto] {
        match self {
            Auto::BuyFertilizer => &[Auto::Fertilize],
            Auto::PlantForOrders => &[Auto::Plant],
            Auto::MineFood => &[Auto::Mine],
            Auto::LandBigFish => &[Auto::Fish, Auto::Contest, Auto::SeaContest],
            Auto::WildHeroes => &[Auto::Wild],
            _ => &[],
        }
    }

    pub fn matters(self, config: &Config) -> bool {
        self.needs().is_empty() || self.needs().iter().any(|auto| auto.is_on(config))
    }

    /// Whether the app does this now. Machines are also emptied to use them again.
    pub fn works(self, config: &Config) -> bool {
        self.is_on(config) || self == Auto::Crafts && config.make_goods
    }
}

fn on(config: &Config) -> BTreeSet<String> {
    Auto::ALL.iter().filter(|auto| auto.is_on(config)).map(|auto| auto.key().to_owned()).collect()
}

/// Turns every switch on or off, and keeps what the player had chosen.
pub fn turn_all(config: &mut Config, all_on: bool) {
    let before = on(config);
    // Nobody chooses all or none of them one by one. That is what this did the last time.
    if !before.is_empty() && before.len() < Auto::ALL.len() {
        config.chosen = Some(before);
    }
    Auto::ALL.iter().for_each(|auto| *auto.setting(config) = all_on);
}

/// Whether the switches can go back to what the player chose.
pub fn has_choice(config: &Config) -> bool {
    let differs = |chosen: &BTreeSet<String>| Auto::ALL.iter().any(|auto| auto.is_on(config) != chosen.contains(auto.key()));
    config.chosen.as_ref().is_some_and(differs)
}

pub fn choose_again(config: &mut Config) {
    let Some(chosen) = config.chosen.take() else { return };
    Auto::ALL.iter().for_each(|auto| *auto.setting(config) = chosen.contains(auto.key()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_comes_back_after_every_switch_was_turned_at_once() {
        let mut config = Config::default();
        for auto in Auto::ALL {
            *auto.setting(&mut config) = [Auto::Harvest, Auto::Club].contains(auto);
        }
        assert!(!has_choice(&config));
        turn_all(&mut config, true);
        assert_eq!((on(&config).len(), has_choice(&config)), (Auto::ALL.len(), true));
        turn_all(&mut config, false);
        assert_eq!((on(&config).len(), has_choice(&config)), (0, true));
        // The computer may be switched off in between.
        let mut config: Config = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        choose_again(&mut config);
        assert_eq!((on(&config), has_choice(&config)), (["club", "harvest"].map(str::to_owned).into(), false));
        // There are no switches any more that an older version had.
        config.chosen = Some(["club", "harvest", "treasure_join"].map(str::to_owned).into());
        assert!(!has_choice(&config), "nothing would change");

        // What the player chose since then counts, not the choice from weeks ago.
        turn_all(&mut config, true);
        config.steal = false;
        let latest = on(&config);
        turn_all(&mut config, false);
        choose_again(&mut config);
        assert_eq!((on(&config).len(), on(&config)), (Auto::ALL.len() - 1, latest));
    }
}

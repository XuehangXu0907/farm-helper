//! What was stolen, when and from whom, read from the entries in the log of a farm.

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

const PREFIXES: [&str; 2] = ["偷菜：", "Steal: "]; // Early versions wrote their logs in English

/// Year, month and day on this computer.
pub type Day = (u16, u16, u16);

#[derive(Clone, Debug, PartialEq)]
pub struct Theft {
    pub day: Day,
    /// Hours and minutes.
    pub time: String,
    pub from: String,
    pub crop: String,
    pub count: i64,
}

impl Theft {
    /// Reads a log entry like "偷菜：从 小明 家偷了 2 个南瓜". Everything else is not a successful theft.
    pub fn read(at: i64, text: &str) -> Option<Self> {
        let text = PREFIXES.iter().find_map(|prefix| text.strip_prefix(prefix))?;
        let (from, loot) = text.strip_prefix("从 ")?.split_once(" 家偷了 ")?;
        let (count, crop) = loot.split_once(" 个")?;
        let crop = crop.split('，').next().unwrap_or(crop).trim();
        let (day, time) = local(at);
        Some(Self { day, time, from: from.into(), crop: crop.into(), count: count.parse().ok()? })
    }
}

/// How often something was stolen, and how much.
pub fn total(thefts: &[Theft]) -> String {
    format!("{} 次，共 {} 个", thefts.len(), thefts.iter().map(|t| t.count).sum::<i64>())
}

/// The thefts since midnight. `thefts` starts with the oldest one.
pub fn of_today(thefts: &[Theft], now: i64) -> &[Theft] {
    let today = local(now).0;
    &thefts[thefts.partition_point(|t| t.day < today)..]
}

/// "今天", "昨天", "明天" or the date.
pub fn day_name(day: Day, now: i64) -> String {
    const DAY: i64 = 24 * 60 * 60;
    if day == local(now).0 {
        "今天".into()
    } else if day == local(now - DAY).0 {
        "昨天".into()
    } else if day == local(now + DAY).0 {
        "明天".into()
    } else {
        format!("{} 月 {} 日", day.1, day.2)
    }
}

/// The date and time on this computer's clock for Unix seconds.
pub fn local(at: i64) -> (Day, String) {
    const UNIX_START: i64 = 11_644_473_600; // Seconds from 1601, where Windows starts to count, to 1970
    let ticks = ((at + UNIX_START) * 10_000_000) as u64;
    let file_time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut local = utc;
    unsafe {
        FileTimeToSystemTime(&file_time, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local);
    }
    ((local.wYear, local.wMonth, local.wDay), format!("{:02}:{:02}", local.wHour, local.wMinute))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_successful_thefts() {
        let theft = Theft::read(1_797_896_181, "偷菜：从 ˗ˋ小 Q 家偷了 12 个小麦").unwrap();
        assert_eq!((theft.from.as_str(), theft.crop.as_str(), theft.count), ("˗ˋ小 Q", "小麦", 12));
        assert_eq!(Theft::read(0, "Steal: 从 Rosa 家偷了 1 个啤酒花").unwrap().crop, "啤酒花");
        for other in ["偷菜：被 小明 家的看门狗咬住，这次什么都没偷到", "偷菜：这块地偷不了：空地", "收获：收了 小麦 ×2"] {
            assert_eq!(Theft::read(0, other), None);
        }
    }

    #[test]
    fn names_days_on_the_local_clock() {
        let now = 1_797_896_181;
        assert_eq!(day_name(local(now).0, now), "今天");
        assert_eq!(day_name(local(now - 24 * 3600).0, now), "昨天");
        assert_eq!(day_name(local(now + 24 * 3600).0, now), "明天");
        let (_, month, day) = local(now - 5 * 24 * 3600).0;
        assert_eq!(day_name(local(now - 5 * 24 * 3600).0, now), format!("{month} 月 {day} 日"));
    }

    #[test]
    fn counts_only_the_thefts_of_today() {
        let now = 1_797_896_181;
        let thefts: Vec<Theft> = [now - 24 * 3600, now - 60, now].iter().map(|at| Theft::read(*at, "偷菜：从 甲 家偷了 2 个小麦").unwrap()).collect();
        assert_eq!(total(of_today(&thefts, now)), "2 次，共 4 个");
        assert!(of_today(&thefts, now + 24 * 3600).is_empty() && of_today(&[], now).is_empty());
    }
}

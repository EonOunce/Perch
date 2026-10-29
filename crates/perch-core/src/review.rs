//! 回顾（DESIGN §2.11）：把翻过去的碎碎念再送到眼前，像 flomo 的每日回顾。
//!
//! 选条只由「今天 + 第几页 + 记录 id」决定：同一天里刷新、重启、两台设备数据相同时，
//! 送到的都是同一批；「换一批」就是往后翻一页，池子够大时页与页之间不重复。
//! 太近的记录不参与——上周写的东西在时间线第一屏还看得见，那不叫回顾。

use serde::Serialize;

use crate::date_boundary::{civil_from_days, parse_date};
use crate::habits::is_tombstoned;
use crate::model::{Data, EntityType, Note};
use crate::records::{fnv1a, MEMORY_MIN_DAYS};

/// 每天送几条。个人工具里这是个看得见的默认值，不是「应该回顾几条」的建议（§2.11）。
pub const DAILY_COUNT: usize = 3;

/// 回顾里的一条碎碎念。只读展示，不带搜索命中区间这类状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNote {
    pub id: String,
    pub local_date: String,
    pub text: String,
    pub tags: Vec<String>,
    pub conflict: bool,
}

/// 每日回顾：从至少七天前的存活记录里按哈希排一轮，第 `page` 页取 `count` 条。
///
/// 排序键只有「今天 + id」，所以结果与记录插入顺序、本机时区、同步合并顺序都无关。
/// `page` 超出池子会绕回来，不会空手。
pub fn daily_batch(data: &Data, today: &str, page: u32, count: usize) -> Vec<ReviewNote> {
    let mut keyed: Vec<(u64, &Note)> = pool(data, today)
        .into_iter()
        .map(|note| (fnv1a(&format!("{today}:{}", note.id)), note))
        .collect();
    if keyed.is_empty() || count == 0 {
        return Vec::new();
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    let len = keyed.len();
    let start = (page as usize).saturating_mul(count) % len;
    (0..count.min(len))
        .map(|k| view(keyed[(start + k) % len].1))
        .collect()
}

/// 池子里有多少条可回顾的记录。界面靠它决定「换一批」还翻不翻得动。
pub fn reviewable_count(data: &Data, today: &str) -> usize {
    pool(data, today).len()
}

fn pool<'a>(data: &'a Data, today: &str) -> Vec<&'a Note> {
    let Some(today_days) = parse_date(today) else {
        return Vec::new();
    };
    data.notes
        .iter()
        .filter(|note| !is_tombstoned(data, EntityType::Note, &note.id))
        .filter(|note| {
            parse_date(&note.local_date).is_some_and(|day| today_days - day >= MEMORY_MIN_DAYS)
        })
        .collect()
}

/// 往年今日：同一个月日、更早年份的记录，越近的年份排前面。
///
/// 第一年用下来这里一直是空的，界面不显示这一块，不拿别的日期顶替。
pub fn on_this_day(data: &Data, today: &str) -> Vec<ReviewNote> {
    let Some(today_days) = parse_date(today) else {
        return Vec::new();
    };
    let (year, month, day) = civil_from_days(today_days);
    let mut hits: Vec<(i64, &Note)> = data
        .notes
        .iter()
        .filter(|note| !is_tombstoned(data, EntityType::Note, &note.id))
        .filter_map(|note| {
            let days = parse_date(&note.local_date)?;
            let (y, m, d) = civil_from_days(days);
            (m == month && d == day && y < year).then_some((days, note))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    hits.into_iter().map(|(_, note)| view(note)).collect()
}

fn view(note: &Note) -> ReviewNote {
    ReviewNote {
        id: note.id.clone(),
        local_date: note.local_date.clone(),
        text: note.text.clone(),
        tags: note.tags.clone(),
        conflict: note.conflict_of.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, day: &str, text: &str) -> Note {
        Note {
            id: id.to_string(),
            created_at: format!("{day}T09:00:00.000+08:00"),
            local_date: day.to_string(),
            text: text.to_string(),
            tags: Vec::new(),
            updated_at: format!("{day}T09:00:00.000+08:00"),
            conflict_of: None,
        }
    }

    fn data_with(notes: Vec<Note>) -> Data {
        let mut data = Data::empty("dev-a");
        data.notes = notes;
        data
    }

    fn ids(rows: &[ReviewNote]) -> Vec<String> {
        rows.iter().map(|n| n.id.clone()).collect()
    }

    /// 池子：2026-10-01 起的 8 条，全部够老（今天 2026-11-01）。
    fn old_pool() -> Vec<Note> {
        (0..8)
            .map(|i| {
                note(
                    &format!("n{i}"),
                    &format!("2026-10-{:02}", i + 1),
                    &format!("第 {i} 条"),
                )
            })
            .collect()
    }

    #[test]
    fn the_same_day_sends_the_same_batch_whatever_the_insert_order() {
        let today = "2026-11-01";
        let forward = daily_batch(&data_with(old_pool()), today, 0, 3);
        let mut reversed = old_pool();
        reversed.reverse();
        let backward = daily_batch(&data_with(reversed), today, 0, 3);
        assert_eq!(ids(&forward), ids(&backward));
        assert_eq!(forward.len(), 3);
    }

    #[test]
    fn turning_the_page_shows_other_notes_first() {
        let today = "2026-11-01";
        let first = ids(&daily_batch(&data_with(old_pool()), today, 0, 3));
        let second = ids(&daily_batch(&data_with(old_pool()), today, 1, 3));
        assert!(
            first.iter().all(|id| !second.contains(id)),
            "换一批不该又端回同一批：{first:?} / {second:?}"
        );
    }

    #[test]
    fn a_page_beyond_the_pool_wraps_instead_of_coming_back_empty() {
        let today = "2026-11-01";
        let rows = daily_batch(&data_with(old_pool()), today, 40, 3);
        assert_eq!(rows.len(), 3, "页码再大也得有东西看");
    }

    #[test]
    fn recent_notes_are_not_called_a_review() {
        let today = "2026-11-01";
        let data = data_with(vec![
            note("fresh", "2026-10-30", "两天前"),
            note("edge", "2026-10-25", "刚好七天前"),
            note("old", "2026-10-20", "十二天前"),
        ]);
        let ids: Vec<String> = ids(&daily_batch(&data, today, 0, 10));
        assert!(ids.contains(&"old".to_string()));
        assert!(ids.contains(&"edge".to_string()), "正好七天算命中的回顾");
        assert!(!ids.contains(&"fresh".to_string()));
    }

    #[test]
    fn tombstoned_notes_never_come_back() {
        use crate::model::Tombstone;
        let today = "2026-11-01";
        let mut data = data_with(old_pool());
        data.tombstones.push(Tombstone {
            entity_type: EntityType::Note,
            entity_id: "n0".to_string(),
            deleted_at: "2026-10-31T10:00:00.000+08:00".to_string(),
            deleted_by: "dev-b".to_string(),
        });
        for page in 0..4 {
            let rows = ids(&daily_batch(&data, today, page, 3));
            assert!(
                !rows.contains(&"n0".to_string()),
                "第 {page} 页把删掉的捞回来了"
            );
        }
    }

    #[test]
    fn a_short_pool_returns_what_is_there() {
        let today = "2026-11-01";
        let data = data_with(vec![note("only", "2026-09-01", "独苗")]);
        assert_eq!(ids(&daily_batch(&data, today, 0, 3)), vec!["only"]);
    }

    #[test]
    fn an_empty_archive_sends_nothing() {
        let today = "2026-11-01";
        assert!(daily_batch(&data_with(Vec::new()), today, 0, 3).is_empty());
        assert!(daily_batch(&data_with(old_pool()), "读不出来的日期", 0, 3).is_empty());
    }

    #[test]
    fn the_reviewable_count_matches_the_pool() {
        let today = "2026-11-01";
        let data = data_with(vec![
            note("fresh", "2026-10-30", "两天前"),
            note("old1", "2026-10-20", "老了"),
            note("old2", "2026-10-19", "也老了"),
        ]);
        assert_eq!(reviewable_count(&data, today), 2);
        assert_eq!(daily_batch(&data, today, 0, 99).len(), 2);
    }

    #[test]
    fn on_this_day_keeps_only_the_same_month_day_of_earlier_years() {
        let today = "2026-11-01";
        let data = data_with(vec![
            note("y2024", "2024-11-01", "前年今天"),
            note("y2025", "2025-11-01", "去年今天"),
            note("tomorrow", "2025-11-02", "差一天"),
            note("thisyear", "2026-11-01", "今年今天"),
            note("wrongmonth", "2025-10-01", "差一个月"),
        ]);
        assert_eq!(
            ids(&on_this_day(&data, today)),
            vec!["y2025", "y2024"],
            "越近的年份排前面，今年与别的日子都不算"
        );
    }

    #[test]
    fn on_this_day_is_empty_on_a_first_year() {
        let data = data_with(vec![note("a", "2026-10-01", "今年才写的")]);
        assert!(on_this_day(&data, "2026-11-01").is_empty());
    }
}

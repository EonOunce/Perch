//! 计划册口径（DESIGN §16）：一天的 04:00–04:00、15 分钟吸附、并行块排布，
//! 以及「这个计划块里实际学了多久」的并集计算。
//!
//! 计划块只属于一天，和 session 一样不跨 04:00；跨夜就拆成两块。
//! 这里不碰系统能力，也不决定界面怎么画，只保证两端（以后安卓只读）算出同一个数。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::date_boundary::{
    format_date, parse_date, parse_instant, weekday_mon_first, DAY_START_HOUR,
};
use crate::study::{union_ms, Category, SessionStatus, StudyData};

pub const PLAN_SCHEMA_VERSION: u32 = 1;
/// 拖拽、点选、手动改时间都以 15 分钟为一格（DESIGN §16.3）。
pub const PLAN_SNAP_MINUTES: i32 = 15;
/// 一个计划块至少 15 分钟：太短的块在 56px/小时的轴上也放不下字。
pub const PLAN_MIN_MINUTES: i32 = 15;
/// 一天从 04:00 到次日 04:00，共 1440 分钟。
pub const PLAN_DAY_MINUTES: i32 = 24 * 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanData {
    pub schema_version: u32,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub blocks: Vec<PlanBlock>,
}

impl PlanData {
    pub fn empty() -> PlanData {
        PlanData {
            schema_version: PLAN_SCHEMA_VERSION,
            generated_at: None,
            blocks: Vec::new(),
        }
    }

    pub fn live_blocks_on(&self, date: &str) -> Vec<&PlanBlock> {
        let mut blocks: Vec<&PlanBlock> = self
            .blocks
            .iter()
            .filter(|block| block.local_date == date && block.is_live())
            .collect();
        blocks.sort_by(|a, b| {
            a.start_minute
                .cmp(&b.start_minute)
                .then_with(|| a.end_minute.cmp(&b.end_minute))
                .then_with(|| a.id.cmp(&b.id))
        });
        blocks
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBlock {
    pub id: String,
    pub local_date: String,
    /// 从当日 04:00 起算的分钟数，0…1439。
    pub start_minute: i32,
    /// 从当日 04:00 起算的分钟数，15…1440。
    pub end_minute: i32,
    /// 空表示「没指定类别」，实际进度按全部计入的会话算。
    #[serde(default)]
    pub category: Option<Category>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub note: String,
    /// 提前多少分钟提醒；`None` = 不提醒。只在工作台打开时生效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_minutes: Option<i32>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub deleted_at: Option<String>,
}

impl PlanBlock {
    /// 新建一块。时间先吸附到 15 分钟，再夹进 04:00–04:00；短于 15 分钟就补到 15。
    pub fn create(
        id: impl Into<String>,
        date: &str,
        start_minute: i32,
        end_minute: i32,
        category: Option<Category>,
        title: impl Into<String>,
        now: impl Into<String>,
    ) -> Result<PlanBlock, String> {
        if parse_date(date).is_none() {
            return Err("日期格式不对。".to_string());
        }
        let (start_minute, end_minute) = normalize_span(start_minute, end_minute)?;
        let category = plan_category(category)?;
        let stamp = now.into();
        Ok(PlanBlock {
            id: id.into(),
            local_date: date.to_string(),
            start_minute,
            end_minute,
            category,
            title: title.into(),
            note: String::new(),
            reminder_minutes: None,
            created_at: stamp.clone(),
            updated_at: stamp,
            deleted_at: None,
        })
    }

    pub fn is_live(&self) -> bool {
        self.deleted_at.is_none()
    }

    pub fn planned_minutes(&self) -> i32 {
        (self.end_minute - self.start_minute).max(0)
    }

    pub fn set_span(&mut self, start_minute: i32, end_minute: i32) -> Result<(), String> {
        let (start, end) = normalize_span(start_minute, end_minute)?;
        self.start_minute = start;
        self.end_minute = end;
        Ok(())
    }

    pub fn set_date(&mut self, date: &str) -> Result<(), String> {
        if parse_date(date).is_none() {
            return Err("日期格式不对。".to_string());
        }
        self.local_date = date.to_string();
        Ok(())
    }

    pub fn set_category(&mut self, category: Option<Category>) -> Result<(), String> {
        self.category = plan_category(category)?;
        Ok(())
    }

    pub fn set_reminder(&mut self, minutes: Option<i32>) -> Result<(), String> {
        match minutes {
            None => self.reminder_minutes = None,
            Some(value) if (0..=1440).contains(&value) => self.reminder_minutes = Some(value),
            Some(_) => return Err("提醒要提前 0 到 1440 分钟。".to_string()),
        }
        Ok(())
    }
}

/// 新建安排时可选的三档重复。重复只在创建时铺成独立的块，之后每块单独编辑。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatRule {
    Daily,
    Weekdays,
    Weekly,
}

impl RepeatRule {
    pub fn parse(text: &str) -> Option<RepeatRule> {
        match text {
            "daily" => Some(RepeatRule::Daily),
            "weekdays" => Some(RepeatRule::Weekdays),
            "weekly" => Some(RepeatRule::Weekly),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RepeatRule::Daily => "daily",
            RepeatRule::Weekdays => "weekdays",
            RepeatRule::Weekly => "weekly",
        }
    }

    /// 第一项永远是起始日（工作日重复遇到周末则从下一个工作日开始）。
    /// 每天 30 次、工作日 20 次、每周 12 次；不生成到更远的未来。
    pub fn dates(self, start: &str) -> Result<Vec<String>, String> {
        let base = parse_date(start).ok_or_else(|| "日期格式不对。".to_string())?;
        let count = match self {
            RepeatRule::Daily => 30,
            RepeatRule::Weekdays => 20,
            RepeatRule::Weekly => 12,
        };
        let mut out = Vec::with_capacity(count);
        let mut cursor = base;
        while out.len() < count {
            let weekday = weekday_mon_first(&format_date(cursor)).unwrap_or(7);
            let include = match self {
                RepeatRule::Daily | RepeatRule::Weekly => true,
                RepeatRule::Weekdays => weekday < 5,
            };
            if include {
                out.push(format_date(cursor));
            }
            cursor += match self {
                RepeatRule::Weekly => 7,
                _ => 1,
            };
        }
        Ok(out)
    }
}

/// `ignore` 是规则专用的，不属于计划；传进来当作「没指定类别」，不报错。
fn plan_category(category: Option<Category>) -> Result<Option<Category>, String> {
    Ok(match category {
        Some(Category::Ignore) | None => None,
        Some(category) => Some(category),
    })
}

/// 吸附并夹紧一段分钟区间。返回值保证 `0 <= start < end <= 1440` 且差 ≥15。
pub fn normalize_span(start_minute: i32, end_minute: i32) -> Result<(i32, i32), String> {
    let mut start = start_minute.clamp(0, PLAN_DAY_MINUTES - 1);
    let mut end = end_minute.clamp(1, PLAN_DAY_MINUTES);
    start = (start / PLAN_SNAP_MINUTES) * PLAN_SNAP_MINUTES;
    end = div_ceil(end, PLAN_SNAP_MINUTES) * PLAN_SNAP_MINUTES;
    end = end.clamp(PLAN_MIN_MINUTES, PLAN_DAY_MINUTES);
    if end - start < PLAN_MIN_MINUTES {
        if start + PLAN_MIN_MINUTES > PLAN_DAY_MINUTES {
            start = PLAN_DAY_MINUTES - PLAN_MIN_MINUTES;
            end = PLAN_DAY_MINUTES;
        } else {
            end = start + PLAN_MIN_MINUTES;
        }
    }
    Ok((start, end))
}

fn div_ceil(value: i32, step: i32) -> i32 {
    (value + step - 1) / step
}

/// 同一天里每个计划块占第几列、这一簇一共几列。
/// 按开始时刻排序后贪心复用最早空出来的列；只给真正重叠（首尾相接不算）的块分列。
pub fn lanes(blocks: &[PlanBlock]) -> BTreeMap<String, (usize, usize)> {
    let mut order: Vec<&PlanBlock> = blocks.iter().filter(|block| block.is_live()).collect();
    order.sort_by(|a, b| {
        a.start_minute
            .cmp(&b.start_minute)
            .then_with(|| a.end_minute.cmp(&b.end_minute))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut out = BTreeMap::new();
    let mut index = 0;
    while index < order.len() {
        // 先把这一簇连在一起：后一块的开始早于当前簇的最远结束，就仍算同一簇。
        let mut cluster_end = order[index].end_minute;
        let mut next = index + 1;
        while next < order.len() && order[next].start_minute < cluster_end {
            cluster_end = cluster_end.max(order[next].end_minute);
            next += 1;
        }

        let mut column_end: Vec<i32> = Vec::new();
        let mut assigned: Vec<(String, usize)> = Vec::new();
        for block in &order[index..next] {
            let column = column_end
                .iter()
                .position(|end| *end <= block.start_minute)
                .unwrap_or_else(|| {
                    column_end.push(0);
                    column_end.len() - 1
                });
            column_end[column] = block.end_minute;
            assigned.push((block.id.clone(), column));
        }

        let columns = column_end.len().max(1);
        for (id, column) in assigned {
            out.insert(id, (column, columns));
        }
        index = next;
    }
    out
}

/// 计划块在墙钟上的区间。`offset_secs` 是当时的本地 UTC 偏移。
pub fn block_interval(block: &PlanBlock, offset_secs: i32) -> Option<(i64, i64)> {
    let day = parse_date(&block.local_date)?;
    let base = day * crate::date_boundary::MS_PER_DAY + DAY_START_HOUR as i64 * 3_600_000
        - offset_secs as i64 * 1000;
    Some((
        base + i64::from(block.start_minute) * 60_000,
        base + i64::from(block.end_minute) * 60_000,
    ))
}

/// 这个计划块里实际计入了多少分钟：只数 `counted` 会话；指定了类别就只数那一类。
/// 重叠会话按并集算，和当天总量的口径一致（§15.5）。
pub fn actual_minutes(block: &PlanBlock, data: &StudyData, offset_secs: i32) -> i64 {
    let Some((lo, hi)) = block_interval(block, offset_secs) else {
        return 0;
    };
    let mut intervals = Vec::new();
    for session in data.sessions.iter().filter(|session| {
        session.status == SessionStatus::Counted
            && block
                .category
                .is_none_or(|category| session.category == category)
    }) {
        let (Some(start), Some(end)) = (
            parse_instant(&session.started_at),
            parse_instant(&session.ended_at),
        ) else {
            continue;
        };
        let start = start.max(lo);
        let end = end.min(hi);
        if end > start {
            intervals.push((start, end));
        }
    }
    let ms = union_ms(&intervals);
    (ms + 30_000) / 60_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::study::{Session, SessionSource};

    fn now() -> &'static str {
        "2026-12-05T09:00:00+08:00"
    }

    fn block(id: &str, start: i32, end: i32) -> PlanBlock {
        PlanBlock::create(id, "2026-12-05", start, end, None, id, now()).unwrap()
    }

    fn session(id: &str, category: Category, start: &str, end: &str) -> Session {
        Session {
            id: id.into(),
            device_id: "pc".into(),
            app_key: "momo".into(),
            rule_id: None,
            category,
            local_date: "2026-12-05".into(),
            started_at: start.into(),
            ended_at: end.into(),
            source: SessionSource::Auto,
            status: SessionStatus::Counted,
            counted_minutes: None,
            flags: Vec::new(),
            end_reason: None,
            created_at: now().into(),
            updated_at: now().into(),
        }
    }

    #[test]
    fn spans_snap_to_quarter_hours_and_never_go_below_fifteen() {
        assert_eq!(normalize_span(63, 78).unwrap(), (60, 90));
        assert_eq!(normalize_span(61, 62).unwrap(), (60, 75));
        assert_eq!(normalize_span(1439, 1440).unwrap(), (1425, 1440));
        assert_eq!(normalize_span(-30, 10).unwrap(), (0, 15));
        assert_eq!(normalize_span(1440, 1500).unwrap(), (1425, 1440));
    }

    #[test]
    fn blocks_are_kept_per_day_and_tombstones_are_hidden() {
        let mut data = PlanData::empty();
        data.blocks.push(block("a", 600, 660));
        data.blocks.push(block("b", 540, 600));
        let mut gone = block("c", 700, 760);
        gone.deleted_at = Some(now().into());
        data.blocks.push(gone);
        let list = data.live_blocks_on("2026-12-05");
        let ids: Vec<&str> = list.iter().map(|block| block.id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
        assert!(data.live_blocks_on("2026-12-06").is_empty());
    }

    #[test]
    fn overlapping_blocks_share_the_day_in_columns() {
        let blocks = vec![
            block("a", 540, 620),
            block("b", 560, 600),
            block("c", 610, 700),
            block("d", 800, 860),
        ];
        let lanes = lanes(&blocks);
        assert_eq!(lanes["a"], (0, 2));
        assert_eq!(lanes["b"], (1, 2));
        // c 和 a 重叠、和 b 不重叠，可以复用第二列；这一簇仍是两列。
        assert_eq!(lanes["c"], (1, 2));
        assert_eq!(lanes["d"], (0, 1));
    }

    #[test]
    fn adjacent_blocks_do_not_steal_a_column() {
        let blocks = vec![block("a", 540, 600), block("b", 600, 660)];
        let lanes = lanes(&blocks);
        assert_eq!(lanes["a"], (0, 1));
        assert_eq!(lanes["b"], (0, 1));
    }

    #[test]
    fn actual_minutes_follow_category_and_union() {
        let mut data = StudyData::empty("pc");
        data.sessions.push(session(
            "s1",
            Category::Vocab,
            "2026-12-05T20:00:00+08:00",
            "2026-12-05T20:30:00+08:00",
        ));
        // 同一类重叠 10 分钟：并集只算一次。
        data.sessions.push(session(
            "s2",
            Category::Vocab,
            "2026-12-05T20:20:00+08:00",
            "2026-12-05T20:40:00+08:00",
        ));
        data.sessions.push(session(
            "s3",
            Category::Reading,
            "2026-12-05T20:00:00+08:00",
            "2026-12-05T21:00:00+08:00",
        ));
        let vocab = PlanBlock::create(
            "p1",
            "2026-12-05",
            16 * 60,
            17 * 60,
            Some(Category::Vocab),
            "背词",
            now(),
        )
        .unwrap();
        assert_eq!(actual_minutes(&vocab, &data, 8 * 3600), 40);

        let any =
            PlanBlock::create("p2", "2026-12-05", 16 * 60, 17 * 60, None, "学习", now()).unwrap();
        assert_eq!(actual_minutes(&any, &data, 8 * 3600), 60);
    }

    #[test]
    fn repeat_rules_expand_from_the_start_date() {
        let daily = RepeatRule::Daily.dates("2026-12-05").unwrap();
        assert_eq!(daily.len(), 30);
        assert_eq!(daily[0], "2026-12-05");
        assert_eq!(daily[1], "2026-12-06");
        assert_eq!(daily[29], "2027-01-03");

        let weekly = RepeatRule::Weekly.dates("2026-12-05").unwrap();
        assert_eq!(weekly.len(), 12);
        assert_eq!(weekly[1], "2026-12-12");
        assert_eq!(weekly[11], "2027-02-20");

        // 2026-12-05 是周六：工作日从下一个周一开始，共 20 个工作日。
        let weekdays = RepeatRule::Weekdays.dates("2026-12-05").unwrap();
        assert_eq!(weekdays[0], "2026-12-07");
        assert_eq!(weekdays[4], "2026-12-11");
        assert_eq!(weekdays[5], "2026-12-14");
        assert!(weekdays
            .iter()
            .all(|date| weekday_mon_first(date).unwrap() < 5));
    }

    #[test]
    fn reminders_stay_inside_a_day() {
        let mut block = block("a", 600, 660);
        block.set_reminder(Some(10)).unwrap();
        assert_eq!(block.reminder_minutes, Some(10));
        block.set_reminder(None).unwrap();
        assert_eq!(block.reminder_minutes, None);
        assert!(block.set_reminder(Some(1441)).is_err());
    }

    #[test]
    fn actual_minutes_stop_at_the_block_edges() {
        let mut data = StudyData::empty("pc");
        data.sessions.push(session(
            "s1",
            Category::Vocab,
            "2026-12-05T19:50:00+08:00",
            "2026-12-05T20:20:00+08:00",
        ));
        let block = PlanBlock::create(
            "p1",
            "2026-12-05",
            16 * 60,
            16 * 60 + 15,
            Some(Category::Vocab),
            "背词",
            now(),
        )
        .unwrap();
        assert_eq!(actual_minutes(&block, &data, 8 * 3600), 15);
    }
}

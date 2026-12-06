//! 学习计时（DESIGN §15）：分类规则、按天拆分、区间并集、重叠复核与双端合并。
//!
//! 这里不碰系统能力：前台采样、UsageStats、长按键、WebDAV 都由宿主实现，
//! 只把「两端必须算出同一个数」的部分放在这里。规则 id 用 FNV-1a 64 位内容哈希，
//! 与 `tests/vectors/study/` 一起构成 Kotlin 端的跨语言契约。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::date_boundary::{date_range, local_date, parse_date, parse_instant, DAY_START_HOUR};
use crate::records::fnv1a;

pub const STUDY_SCHEMA_VERSION: u32 = 1;
/// 目标默认 180 分钟；`0` 表示不设目标（DESIGN §15.2）。
pub const DEFAULT_GOAL_MINUTES: i32 = 180;
/// 同一应用相邻区间不超过 90 秒就并成一段（DESIGN §15.4）。
pub const SESSION_GAP_MS: i64 = 90_000;
/// 连续 ≥90 分钟标出来，交给次日复核（DESIGN §15.2）。
pub const LONG_SESSION_MS: i64 = 90 * 60_000;
/// 两个不同应用重叠 ≥1 分钟才值得问一次（DESIGN §15.5）。
pub const OVERLAP_MS: i64 = 60_000;
const MINUTE_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Vocab,
    Reading,
    Sentences,
    Cards,
    OtherEnglish,
    Coding,
    Drawing,
    Other,
    /// 只出现在规则里：命中就完全不记。
    Ignore,
}

impl Category {
    pub fn counts_toward_goal(self) -> bool {
        matches!(
            self,
            Category::Vocab
                | Category::Reading
                | Category::Sentences
                | Category::Cards
                | Category::OtherEnglish
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Category::Vocab => "vocab",
            Category::Reading => "reading",
            Category::Sentences => "sentences",
            Category::Cards => "cards",
            Category::OtherEnglish => "otherEnglish",
            Category::Coding => "coding",
            Category::Drawing => "drawing",
            Category::Other => "other",
            Category::Ignore => "ignore",
        }
    }

    pub fn parse(s: &str) -> Option<Category> {
        Some(match s {
            "vocab" => Category::Vocab,
            "reading" => Category::Reading,
            "sentences" => Category::Sentences,
            "cards" => Category::Cards,
            "otherEnglish" => Category::OtherEnglish,
            "coding" => Category::Coding,
            "drawing" => Category::Drawing,
            "other" => Category::Other,
            "ignore" => Category::Ignore,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MatchKind {
    Process,
    Package,
    Title,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionSource {
    Auto,
    Manual,
    Tile,
    Longpress,
    Import,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionStatus {
    Counted,
    Excluded,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionFlag {
    LongSession,
    Concurrent,
    UnknownApp,
    Unclosed,
}

/// 这一段为什么结束（DESIGN §15.13.1 第 2 条）。只解释，不参与时长口径。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndReason {
    /// 连续 5 分钟没有任何输入，也没有声音在放。
    Idle,
    /// 前台换了应用、或前台变成没有应用。
    AppSwitch,
    /// 两次采样之间隔了太久（休眠 / 合盖）。
    Sleep,
    /// 锁屏或安全桌面。
    Lock,
    /// 栖迟自己退出。
    Quit,
    /// 单段到达 8 小时上限，自动切成两段。
    Cap,
    /// 手动 / 纸质计时被用户结束。
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewResolution {
    Union,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudyData {
    pub schema_version: u32,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub goal: Goal,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub day_reviews: Vec<DayReview>,
}

impl StudyData {
    pub fn empty(device_id: impl Into<String>) -> Self {
        StudyData {
            schema_version: STUDY_SCHEMA_VERSION,
            generated_at: None,
            device_id: device_id.into(),
            goal: Goal::default(),
            rules: Vec::new(),
            sessions: Vec::new(),
            day_reviews: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    #[serde(default = "default_goal_minutes")]
    pub minutes: i32,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub updated_by: String,
}

fn default_goal_minutes() -> i32 {
    DEFAULT_GOAL_MINUTES
}

impl Default for Goal {
    fn default() -> Self {
        Goal {
            minutes: DEFAULT_GOAL_MINUTES,
            updated_at: String::new(),
            updated_by: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleMatch {
    pub kind: MatchKind,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    #[serde(rename = "match")]
    pub rule_match: RuleMatch,
    pub category: Category,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub deleted_at: Option<String>,
}

impl Rule {
    pub fn new(
        kind: MatchKind,
        pattern: &str,
        category: Category,
        label: impl Into<String>,
        updated_at: impl Into<String>,
        updated_by: impl Into<String>,
    ) -> Rule {
        let pattern = normalize_pattern(kind, pattern);
        Rule {
            id: rule_id(kind, &pattern),
            rule_match: RuleMatch { kind, pattern },
            category,
            label: label.into(),
            updated_at: updated_at.into(),
            updated_by: updated_by.into(),
            deleted_at: None,
        }
    }

    pub fn is_live(&self) -> bool {
        self.deleted_at.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub app_key: String,
    #[serde(default)]
    pub rule_id: Option<String>,
    pub category: Category,
    pub local_date: String,
    pub started_at: String,
    pub ended_at: String,
    pub source: SessionSource,
    pub status: SessionStatus,
    #[serde(default)]
    pub counted_minutes: Option<i32>,
    #[serde(default)]
    pub flags: Vec<SessionFlag>,
    #[serde(default)]
    pub end_reason: Option<EndReason>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayReview {
    pub local_date: String,
    pub resolution: ReviewResolution,
    #[serde(default)]
    pub note: String,
    pub updated_at: String,
    #[serde(default)]
    pub updated_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub local_date: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// 规范化应用标识：Windows 取进程名（去 `.exe`、去路径、小写），安卓是包名（小写）。
pub fn normalize_app_key(app: &str) -> String {
    let base = app
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(app)
        .trim()
        .to_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

/// 规则匹配词也做同样的规范化；标题规则只去首尾空白并小写，保留内部空格。
pub fn normalize_pattern(kind: MatchKind, pattern: &str) -> String {
    match kind {
        MatchKind::Process | MatchKind::Package => normalize_app_key(pattern),
        MatchKind::Title => pattern.trim().to_lowercase(),
    }
}

/// 规则 id = `r_` + FNV-1a 64 的 16 位小写十六进制。同一个目标改类别仍是同一条规则。
pub fn rule_id(kind: MatchKind, pattern: &str) -> String {
    let kind_name = match kind {
        MatchKind::Process => "process",
        MatchKind::Package => "package",
        MatchKind::Title => "title",
    };
    let normalized = normalize_pattern(kind, pattern);
    format!("r_{:016x}", fnv1a(&format!("{kind_name}:{normalized}")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub category: Category,
    pub rule_id: String,
    pub label: String,
}

/// 命中哪条规则。优先级：`ignore` > `process`/`package` > `title`，同类看命中词长度，
/// 再新的 `updatedAt`，最后按 id 字典序；两端必须得到同一个结果（DESIGN §15.3）。
pub fn classify(app_key: &str, title: Option<&str>, rules: &[Rule]) -> Option<Classification> {
    let app = normalize_app_key(app_key);
    let title = title.map(|t| t.trim().to_lowercase());
    let mut best: Option<(&Rule, (u8, usize, i64))> = None;
    for rule in rules.iter().filter(|r| r.is_live()) {
        let (hit, rank) = match rule.rule_match.kind {
            MatchKind::Process | MatchKind::Package => (
                rule.rule_match.pattern == app,
                if matches!(rule.category, Category::Ignore) {
                    3
                } else {
                    2
                },
            ),
            MatchKind::Title => (
                title
                    .as_deref()
                    .is_some_and(|t| t.contains(&rule.rule_match.pattern)),
                if matches!(rule.category, Category::Ignore) {
                    3
                } else {
                    1
                },
            ),
        };
        if !hit {
            continue;
        }
        let key = (
            rank,
            rule.rule_match.pattern.chars().count(),
            parse_instant(&rule.updated_at).unwrap_or(0),
        );
        match best {
            None => best = Some((rule, key)),
            Some((current, current_key)) => {
                let order = key.cmp(&current_key).then_with(|| current.id.cmp(&rule.id));
                if order.is_gt() {
                    best = Some((rule, key));
                }
            }
        }
    }
    best.map(|(rule, _)| Classification {
        category: rule.category,
        rule_id: rule.id.clone(),
        label: rule.label.clone(),
    })
}

/// 按 04:00 日界把一段时刻拆成不跨日的几段（DESIGN §15.2）。
/// 跨多天也照拆；起止相同或反了返回空。
pub fn split_at_boundary(start_ms: i64, end_ms: i64, offset_secs: i32) -> Vec<Segment> {
    let mut out = Vec::new();
    let shift = DAY_START_HOUR as i64 * 3_600_000;
    let mut cursor = start_ms;
    while cursor < end_ms {
        let date = local_date(cursor, offset_secs, DAY_START_HOUR);
        let Some(day) = parse_date(&date) else {
            break;
        };
        let next_boundary =
            (day + 1) * crate::date_boundary::MS_PER_DAY + shift - offset_secs as i64 * 1000;
        let seg_end = end_ms.min(next_boundary);
        out.push(Segment {
            local_date: date,
            start_ms: cursor,
            end_ms: seg_end,
        });
        cursor = seg_end;
    }
    out
}

/// 一条会话计入的分钟数：`excluded`/`pending` 为 0；`countedMinutes` 优先；否则按起止四舍五入。
pub fn session_minutes(session: &Session) -> i32 {
    if session.status != SessionStatus::Counted {
        return 0;
    }
    if let Some(minutes) = session.counted_minutes {
        return minutes.max(0);
    }
    raw_minutes(&session.started_at, &session.ended_at) as i32
}

fn raw_minutes(started_at: &str, ended_at: &str) -> i64 {
    let (Some(start), Some(end)) = (parse_instant(started_at), parse_instant(ended_at)) else {
        return 0;
    };
    round_minutes(end - start)
}

fn round_minutes(ms: i64) -> i64 {
    if ms <= 0 {
        0
    } else {
        (ms + MINUTE_MS / 2) / MINUTE_MS
    }
}

fn interval_of(session: &Session) -> Option<(i64, i64)> {
    if session.status != SessionStatus::Counted {
        return None;
    }
    let start = parse_instant(&session.started_at)?;
    let end = parse_instant(&session.ended_at)?;
    if end <= start {
        return None;
    }
    if let Some(minutes) = session.counted_minutes {
        if minutes <= 0 {
            return None;
        }
        // 改过时长时从起点往后取，保持「落在这天的哪一段」可解释。
        return Some((start, start + minutes as i64 * MINUTE_MS));
    }
    Some((start, end))
}

/// 多段区间的并集长度。端点相接算连续，不重复计。
pub fn union_ms(intervals: &[(i64, i64)]) -> i64 {
    let mut sorted: Vec<(i64, i64)> = intervals.iter().copied().filter(|(a, b)| b > a).collect();
    sorted.sort_by_key(|(a, _)| *a);
    let mut total = 0i64;
    let mut current: Option<(i64, i64)> = None;
    for (start, end) in sorted {
        match current {
            None => current = Some((start, end)),
            Some((cs, ce)) if start <= ce => current = Some((cs, ce.max(end))),
            Some((cs, ce)) => {
                total += ce - cs;
                current = Some((start, end));
            }
        }
    }
    if let Some((cs, ce)) = current {
        total += ce - cs;
    }
    total
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryMinutes {
    pub category: Category,
    pub minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySummary {
    pub local_date: String,
    /// 计入目标的英语类别区间并集；不是分类小计相加。
    pub total_minutes: i64,
    /// 只列当天有计时的类别；顺序固定为 [`Category`] 的声明顺序。
    pub categories: Vec<CategoryMinutes>,
    pub pending_review: bool,
}

/// 某一天的进度。`totalMinutes` 用并集，分类小计各算各的并集（DESIGN §15.5）。
pub fn day_summary(data: &StudyData, date: &str) -> DaySummary {
    day_summary_for(data, date, None, None)
}

/// 只看指定设备、并可排除隐藏应用的版本；两个筛选为 `None` 时不过滤。
fn day_summary_for(
    data: &StudyData,
    date: &str,
    devices: Option<&BTreeSet<String>>,
    hidden: Option<&BTreeSet<String>>,
) -> DaySummary {
    let sessions: Vec<&Session> = data
        .sessions
        .iter()
        .filter(|s| s.local_date == date)
        .filter(|s| devices.is_none_or(|set| set.contains(&s.device_id)))
        .filter(|s| hidden.is_none_or(|set| !set.contains(&s.app_key)))
        .collect();

    let mut intervals_by_category: BTreeMap<Category, Vec<(i64, i64)>> = BTreeMap::new();
    let mut goal_intervals = Vec::new();
    for session in &sessions {
        let Some(interval) = interval_of(session) else {
            continue;
        };
        if session.category == Category::Ignore {
            continue;
        }
        intervals_by_category
            .entry(session.category)
            .or_default()
            .push(interval);
        if session.category.counts_toward_goal() {
            goal_intervals.push(interval);
        }
    }

    let categories = intervals_by_category
        .into_iter()
        .map(|(category, intervals)| CategoryMinutes {
            category,
            minutes: round_minutes(union_ms(&intervals)),
        })
        .filter(|c| c.minutes > 0)
        .collect();

    DaySummary {
        local_date: date.to_string(),
        total_minutes: round_minutes(union_ms(&goal_intervals)),
        categories,
        pending_review: review_need(data, date).is_some(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppMinutes {
    pub app_key: String,
    pub minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayMinutes {
    pub local_date: String,
    /// 当天计入目标的并集（只算英语类别）。
    pub total_minutes: i64,
    /// 当天全部非 `ignore` 计时的并集，应用与小时分布用这个口径。
    pub activity_minutes: i64,
}

/// 日/周/月/年概览用的一段汇总。目标与分类按天并集后再相加；
/// 活动总时长、应用与小时分布按非 `ignore` 的实际区间并集，不会因为同时开着
/// 两个应用、或两段计时重叠而翻倍。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeSummary {
    /// 计入目标（英语类别）的并集。
    pub total_minutes: i64,
    /// 全部计时的并集，概览里的「应用使用时长」用这个。
    pub activity_minutes: i64,
    pub days: Vec<DayMinutes>,
    pub categories: Vec<CategoryMinutes>,
    pub apps: Vec<AppMinutes>,
    /// 本地 0–23 点，24 项。
    pub hours: Vec<i64>,
}

pub fn range_summary(
    data: &StudyData,
    from: &str,
    to: &str,
    offset_secs: i32,
    devices: Option<&BTreeSet<String>>,
) -> RangeSummary {
    range_summary_with(data, from, to, offset_secs, devices, None)
}

/// 在设备筛选之外再排除隐藏应用（DESIGN §16 设置 · 隐藏应用）：
/// 隐藏的应用不进入概览、应用详情与统计。会话本身仍留在数据里，取消隐藏就回来。
pub fn range_summary_with(
    data: &StudyData,
    from: &str,
    to: &str,
    offset_secs: i32,
    devices: Option<&BTreeSet<String>>,
    hidden: Option<&BTreeSet<String>>,
) -> RangeSummary {
    let dates = date_range(from, to).unwrap_or_default();
    let in_range: BTreeSet<&str> = dates.iter().map(String::as_str).collect();
    let mut app_intervals: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    let mut activity_intervals: BTreeMap<&str, Vec<(i64, i64)>> = BTreeMap::new();
    let mut hour_intervals: Vec<Vec<(i64, i64)>> = vec![Vec::new(); 24];
    for session in &data.sessions {
        if !in_range.contains(session.local_date.as_str()) || session.category == Category::Ignore {
            continue;
        }
        if devices.is_some_and(|set| !set.contains(&session.device_id)) {
            continue;
        }
        if hidden.is_some_and(|set| set.contains(&session.app_key)) {
            continue;
        }
        let Some(interval) = interval_of(session) else {
            continue;
        };
        app_intervals
            .entry(session.app_key.clone())
            .or_default()
            .push(interval);
        activity_intervals
            .entry(session.local_date.as_str())
            .or_default()
            .push(interval);
        split_by_wall_hour(interval, offset_secs, &mut hour_intervals);
    }

    let mut total_minutes = 0;
    let mut activity_minutes = 0;
    let mut days = Vec::with_capacity(dates.len());
    let mut categories: BTreeMap<Category, i64> = BTreeMap::new();
    for date in &dates {
        let day = day_summary_for(data, date, devices, hidden);
        let activity = round_minutes(union_ms(
            activity_intervals
                .get(date.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        ));
        total_minutes += day.total_minutes;
        activity_minutes += activity;
        for item in day.categories {
            *categories.entry(item.category).or_default() += item.minutes;
        }
        days.push(DayMinutes {
            local_date: date.clone(),
            total_minutes: day.total_minutes,
            activity_minutes: activity,
        });
    }

    let mut apps: Vec<AppMinutes> = app_intervals
        .into_iter()
        .map(|(app_key, intervals)| AppMinutes {
            app_key,
            minutes: round_minutes(union_ms(&intervals)),
        })
        .filter(|app| app.minutes > 0)
        .collect();
    apps.sort_by(|a, b| {
        b.minutes
            .cmp(&a.minutes)
            .then_with(|| a.app_key.cmp(&b.app_key))
    });

    let categories = categories
        .into_iter()
        .map(|(category, minutes)| CategoryMinutes { category, minutes })
        .filter(|item| item.minutes > 0)
        .collect();

    RangeSummary {
        total_minutes,
        activity_minutes,
        days,
        categories,
        apps,
        hours: hour_intervals
            .iter()
            .map(|intervals| round_minutes(union_ms(intervals)))
            .collect(),
    }
}

fn split_by_wall_hour(interval: (i64, i64), offset_secs: i32, out: &mut [Vec<(i64, i64)>]) {
    const HOUR_MS: i64 = 3_600_000;
    const DAY_MS: i64 = 86_400_000;
    let (mut at, end) = interval;
    while at < end {
        let wall = (at + offset_secs as i64 * 1000).rem_euclid(DAY_MS);
        let hour = (wall / HOUR_MS) as usize;
        let stop = end.min(at + HOUR_MS - wall % HOUR_MS);
        out[hour].push((at, stop));
        at = stop;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNeed {
    pub local_date: String,
    /// 两个不同应用同时在前台的覆盖时长（并集）。
    pub overlap_minutes: i64,
    pub long_sessions: usize,
    pub unclosed_sessions: usize,
}

/// 只把真正有歧义的日子挑出来：不同应用重叠 ≥1 分钟、≥90 分钟的连续会话、没关掉的手动计时。
/// 已经复核过的日子不再出现（DESIGN §15.6）。
pub fn review_need(data: &StudyData, date: &str) -> Option<ReviewNeed> {
    if data.day_reviews.iter().any(|r| r.local_date == date) {
        return None;
    }
    let sessions: Vec<&Session> = data
        .sessions
        .iter()
        .filter(|s| s.local_date == date && s.status == SessionStatus::Counted)
        .collect();
    let overlap_minutes = round_minutes(concurrent_overlap_ms(&sessions));
    let long_sessions = sessions
        .iter()
        .filter(|s| {
            s.flags.contains(&SessionFlag::LongSession)
                || interval_of(s).is_some_and(|(a, b)| b - a >= LONG_SESSION_MS)
        })
        .count();
    let unclosed_sessions = sessions
        .iter()
        .filter(|s| s.flags.contains(&SessionFlag::Unclosed))
        .count();
    if overlap_minutes <= 0 && long_sessions == 0 && unclosed_sessions == 0 {
        None
    } else {
        Some(ReviewNeed {
            local_date: date.to_string(),
            overlap_minutes,
            long_sessions,
            unclosed_sessions,
        })
    }
}

/// 所有早于 `before` 且还没复核的日子，按日期倒序。
pub fn review_dates(data: &StudyData, before: &str) -> Vec<String> {
    let mut dates: Vec<String> = data
        .sessions
        .iter()
        .map(|s| s.local_date.clone())
        .filter(|d| d.as_str() < before)
        .collect();
    dates.sort();
    dates.dedup();
    dates
        .into_iter()
        .rev()
        .filter(|d| review_need(data, d).is_some())
        .collect()
}

/// 不同 `appKey` 的会话两两重叠 ≥1 分钟的部分，取并集。
fn concurrent_overlap_ms(sessions: &[&Session]) -> i64 {
    let mut overlaps = Vec::new();
    for (i, a) in sessions.iter().enumerate() {
        let Some((a_start, a_end)) = interval_of(a) else {
            continue;
        };
        for b in sessions.iter().skip(i + 1) {
            if a.app_key == b.app_key {
                continue;
            }
            let Some((b_start, b_end)) = interval_of(b) else {
                continue;
            };
            let start = a_start.max(b_start);
            let end = a_end.min(b_end);
            if end - start >= OVERLAP_MS {
                overlaps.push((start, end));
            }
        }
    }
    union_ms(&overlaps)
}

/// 同一天、不同应用、重叠 ≥1 分钟的会话对，双向列出。
/// 复核界面「只算这一段」要把与它重叠的另一段排除掉，靠这份对称关系（DESIGN §15.6）。
pub fn overlapping_ids(sessions: &[&Session]) -> BTreeMap<String, Vec<String>> {
    let mut pairs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (i, a) in sessions.iter().enumerate() {
        let Some((a_start, a_end)) = interval_of(a) else {
            continue;
        };
        for b in sessions.iter().skip(i + 1) {
            if a.app_key == b.app_key {
                continue;
            }
            let Some((b_start, b_end)) = interval_of(b) else {
                continue;
            };
            if a_end.min(b_end) - a_start.max(b_start) >= OVERLAP_MS {
                pairs.entry(a.id.clone()).or_default().push(b.id.clone());
                pairs.entry(b.id.clone()).or_default().push(a.id.clone());
            }
        }
    }
    for ids in pairs.values_mut() {
        ids.sort();
        ids.dedup();
    }
    pairs
}

/// 双端合并：会话按 id 取并集，同 id 取较新的 `updatedAt`；规则/目标/复核同样 LWW。
/// 平局按设备 id 与内容兜底，保证 `merge(a, b)` 与 `merge(b, a)` 结果相同（DESIGN §15.8）。
pub fn merge(local: &StudyData, remote: &StudyData) -> StudyData {
    let mut sessions: BTreeMap<String, Session> = BTreeMap::new();
    for session in local.sessions.iter().chain(remote.sessions.iter()) {
        match sessions.get(&session.id) {
            None => {
                sessions.insert(session.id.clone(), session.clone());
            }
            Some(current) => {
                if session_key(session) > session_key(current) {
                    sessions.insert(session.id.clone(), session.clone());
                }
            }
        }
    }
    let mut merged_sessions: Vec<Session> = sessions.into_values().collect();
    merged_sessions.sort_by(|a, b| {
        a.local_date
            .cmp(&b.local_date)
            .then_with(|| a.started_at.cmp(&b.started_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut rules: BTreeMap<String, Rule> = BTreeMap::new();
    for rule in local.rules.iter().chain(remote.rules.iter()) {
        match rules.get(&rule.id) {
            None => {
                rules.insert(rule.id.clone(), rule.clone());
            }
            Some(current) => {
                if rule_key(rule) > rule_key(current) {
                    rules.insert(rule.id.clone(), rule.clone());
                }
            }
        }
    }

    let mut reviews: BTreeMap<String, DayReview> = BTreeMap::new();
    for review in local.day_reviews.iter().chain(remote.day_reviews.iter()) {
        match reviews.get(&review.local_date) {
            None => {
                reviews.insert(review.local_date.clone(), review.clone());
            }
            Some(current) => {
                if review_key(review) > review_key(current) {
                    reviews.insert(review.local_date.clone(), review.clone());
                }
            }
        }
    }

    StudyData {
        schema_version: STUDY_SCHEMA_VERSION,
        generated_at: None,
        device_id: local.device_id.clone(),
        goal: if goal_key(&remote.goal) > goal_key(&local.goal) {
            remote.goal.clone()
        } else {
            local.goal.clone()
        },
        rules: rules.into_values().collect(),
        sessions: merged_sessions,
        day_reviews: reviews.into_values().collect(),
    }
}

/// 远端文件比本机认识的版本更高：不读、不改，交给调用方提示升级（DESIGN §4.7）。
pub fn unknown_schema(data: &StudyData) -> bool {
    data.schema_version > STUDY_SCHEMA_VERSION
}

/// 只含业务内容的摘要，用来判断「合并后与远端是否一致」和「本地有没有新东西」。
/// 排序后再序列化，存储顺序、`generatedAt` 与 `deviceId` 都不影响结果。
pub fn fingerprint(data: &StudyData) -> String {
    let mut sorted = data.clone();
    sorted.generated_at = None;
    sorted.device_id.clear();
    sorted.rules.sort_by(|a, b| a.id.cmp(&b.id));
    sorted.sessions.sort_by(|a, b| a.id.cmp(&b.id));
    sorted
        .day_reviews
        .sort_by(|a, b| a.local_date.cmp(&b.local_date));
    serde_json::to_string(&sorted).unwrap_or_default()
}

fn session_key(s: &Session) -> (i64, &str, i32, &str) {
    (
        parse_instant(&s.updated_at).unwrap_or(0),
        s.device_id.as_str(),
        s.counted_minutes.unwrap_or(-1),
        s.id.as_str(),
    )
}

fn rule_key(r: &Rule) -> (i64, &str, u8, &str) {
    (
        parse_instant(&r.updated_at).unwrap_or(0),
        r.updated_by.as_str(),
        r.deleted_at.is_some() as u8 * 2 + r.category as u8,
        r.id.as_str(),
    )
}

fn review_key(r: &DayReview) -> (i64, &str, u8) {
    (
        parse_instant(&r.updated_at).unwrap_or(0),
        r.updated_by.as_str(),
        r.resolution as u8,
    )
}

fn goal_key(g: &Goal) -> (i64, &str, i32) {
    (
        parse_instant(&g.updated_at).unwrap_or(0),
        g.updated_by.as_str(),
        g.minutes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> i64 {
        parse_instant(s).unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn session(
        id: &str,
        device: &str,
        app: &str,
        category: Category,
        date: &str,
        start: &str,
        end: &str,
        status: SessionStatus,
    ) -> Session {
        Session {
            id: id.into(),
            device_id: device.into(),
            app_key: app.into(),
            rule_id: None,
            category,
            local_date: date.into(),
            started_at: start.into(),
            ended_at: end.into(),
            source: SessionSource::Auto,
            status,
            counted_minutes: None,
            flags: Vec::new(),
            end_reason: None,
            created_at: end.into(),
            updated_at: end.into(),
        }
    }

    #[test]
    fn normalizes_process_names_and_rule_ids_are_stable() {
        assert_eq!(normalize_app_key(r"C:\Apps\MOMO.EXE"), "momo");
        assert_eq!(normalize_app_key("  Momo.EXE "), "momo");
        assert_eq!(
            normalize_app_key("com.ss.android.ugc.aweme"),
            "com.ss.android.ugc.aweme"
        );
        let a = rule_id(MatchKind::Process, "MOMO.exe");
        let b = rule_id(MatchKind::Process, "momo");
        assert_eq!(a, b);
        assert!(a.starts_with("r_"));
        assert_eq!(a.len(), 18);
        assert_ne!(a, rule_id(MatchKind::Title, "momo"));
    }

    #[test]
    fn classification_prefers_ignore_then_app_then_longer_title() {
        let rules = vec![
            Rule::new(
                MatchKind::Process,
                "momo",
                Category::Cards,
                "墨墨",
                "2026-12-04T08:00:00+08:00",
                "pc",
            ),
            Rule::new(
                MatchKind::Title,
                "课堂",
                Category::Other,
                "课堂",
                "2026-12-04T08:00:00+08:00",
                "pc",
            ),
            Rule::new(
                MatchKind::Title,
                "课堂 背词",
                Category::Vocab,
                "课堂背词",
                "2026-12-04T08:00:00+08:00",
                "pc",
            ),
            Rule::new(
                MatchKind::Process,
                "momo",
                Category::Ignore,
                "不算",
                "2026-12-04T09:00:00+08:00",
                "pc",
            ),
        ];
        let hit = classify("MOMO.EXE", Some("墨墨 - 制卡"), &rules).unwrap();
        assert_eq!(hit.category, Category::Ignore);

        let rules: Vec<Rule> = rules
            .into_iter()
            .filter(|r| r.category != Category::Ignore)
            .collect();
        let hit = classify("other", Some("课堂 背词 第 3 课"), &rules).unwrap();
        assert_eq!(hit.category, Category::Vocab);
        assert_eq!(hit.rule_id, rule_id(MatchKind::Title, "课堂 背词"));
    }

    #[test]
    fn deleted_rules_do_not_match() {
        let mut rule = Rule::new(
            MatchKind::Process,
            "momo",
            Category::Cards,
            "墨墨",
            "2026-12-04T08:00:00+08:00",
            "pc",
        );
        rule.deleted_at = Some("2026-12-04T09:00:00+08:00".into());
        assert!(classify("momo", None, &[rule]).is_none());
    }

    #[test]
    fn minutes_round_half_up_and_respect_overrides() {
        let s = session(
            "s1",
            "pc",
            "momo",
            Category::Cards,
            "2026-12-04",
            "2026-12-04T19:00:00+08:00",
            "2026-12-04T19:00:29+08:00",
            SessionStatus::Counted,
        );
        assert_eq!(session_minutes(&s), 0);
        let s = session(
            "s1",
            "pc",
            "momo",
            Category::Cards,
            "2026-12-04",
            "2026-12-04T19:00:00+08:00",
            "2026-12-04T19:00:30+08:00",
            SessionStatus::Counted,
        );
        assert_eq!(session_minutes(&s), 1);

        let mut s = s;
        s.counted_minutes = Some(12);
        assert_eq!(session_minutes(&s), 12);
        s.status = SessionStatus::Excluded;
        assert_eq!(session_minutes(&s), 0);
    }

    #[test]
    fn splits_a_session_at_four_am() {
        let segments = split_at_boundary(
            at("2026-12-04T03:50:00+08:00"),
            at("2026-12-04T04:10:00+08:00"),
            8 * 3600,
        );
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].local_date, "2026-12-03");
        assert_eq!(segments[0].end_ms, at("2026-12-04T04:00:00+08:00"));
        assert_eq!(segments[1].local_date, "2026-12-04");
        assert_eq!(segments[1].start_ms, at("2026-12-04T04:00:00+08:00"));
    }

    #[test]
    fn union_does_not_double_count_two_devices_or_two_categories() {
        let mut data = StudyData::empty("pc");
        data.sessions = vec![
            session(
                "pc-1",
                "pc",
                "momo",
                Category::Cards,
                "2026-12-04",
                "2026-12-04T19:00:00+08:00",
                "2026-12-04T19:40:00+08:00",
                SessionStatus::Counted,
            ),
            session(
                "phone-1",
                "phone",
                "shanbay",
                Category::Vocab,
                "2026-12-04",
                "2026-12-04T19:20:00+08:00",
                "2026-12-04T19:50:00+08:00",
                SessionStatus::Counted,
            ),
            session(
                "pc-2",
                "pc",
                "momo",
                Category::Cards,
                "2026-12-04",
                "2026-12-04T20:00:00+08:00",
                "2026-12-04T20:10:00+08:00",
                SessionStatus::Counted,
            ),
        ];
        let summary = day_summary(&data, "2026-12-04");
        // 19:00–19:50 并集 50 分钟 + 20:00–20:10 10 分钟 = 60。
        assert_eq!(summary.total_minutes, 60);
        let cards = summary
            .categories
            .iter()
            .find(|c| c.category == Category::Cards)
            .unwrap();
        assert_eq!(cards.minutes, 50);
        let vocab = summary
            .categories
            .iter()
            .find(|c| c.category == Category::Vocab)
            .unwrap();
        assert_eq!(vocab.minutes, 30);
        assert!(summary.pending_review);
    }

    #[test]
    fn range_summary_keeps_per_day_unions_and_hourly_activity() {
        let mut data = StudyData::empty("pc");
        data.sessions = vec![
            session(
                "a",
                "pc",
                "momo",
                Category::Vocab,
                "2026-12-05",
                "2026-12-05T09:00:00+08:00",
                "2026-12-05T10:00:00+08:00",
                SessionStatus::Counted,
            ),
            session(
                "b",
                "phone",
                "edge",
                Category::Reading,
                "2026-12-05",
                "2026-12-05T09:30:00+08:00",
                "2026-12-05T10:30:00+08:00",
                SessionStatus::Counted,
            ),
            session(
                "c",
                "pc",
                "momo",
                Category::Vocab,
                "2026-12-05",
                "2026-12-05T11:00:00+08:00",
                "2026-12-05T11:30:00+08:00",
                SessionStatus::Counted,
            ),
            session(
                "d",
                "pc",
                "vscode",
                Category::Coding,
                "2026-12-06",
                "2026-12-06T08:00:00+08:00",
                "2026-12-06T09:00:00+08:00",
                SessionStatus::Counted,
            ),
            session(
                "e",
                "pc",
                "momo",
                Category::Vocab,
                "2026-12-07",
                "2026-12-07T09:00:00+08:00",
                "2026-12-07T10:00:00+08:00",
                SessionStatus::Counted,
            ),
        ];
        let summary = range_summary(&data, "2026-12-05", "2026-12-06", 8 * 3600, None);
        // 12-05 的目标类别并集 09:00–10:30 与 11:00–11:30 = 120 分钟；
        // 12-06 只有编程，不计目标。
        assert_eq!(summary.total_minutes, 120);
        // 全部计时的并集把 12-06 的编程也算进来。
        assert_eq!(summary.activity_minutes, 180);
        assert_eq!(summary.days.len(), 2);
        assert_eq!(summary.days[0].total_minutes, 120);
        assert_eq!(summary.days[0].activity_minutes, 120);
        assert_eq!(summary.days[1].total_minutes, 0);
        assert_eq!(summary.days[1].activity_minutes, 60);

        let minutes_of = |key: Category| {
            summary
                .categories
                .iter()
                .find(|item| item.category == key)
                .map(|item| item.minutes)
                .unwrap_or(0)
        };
        assert_eq!(minutes_of(Category::Vocab), 90);
        assert_eq!(minutes_of(Category::Reading), 60);
        assert_eq!(minutes_of(Category::Coding), 60);

        assert_eq!(summary.apps[0].app_key, "momo");
        assert_eq!(summary.apps[0].minutes, 90);
        assert_eq!(summary.apps.len(), 3);
        assert_eq!(summary.hours[8], 60);
        assert_eq!(summary.hours[9], 60);
        assert_eq!(summary.hours[10], 30);
        assert_eq!(summary.hours[11], 30);
        assert_eq!(summary.hours.iter().sum::<i64>(), 180);

        // 只看手机：并集只剩 09:30–10:30，应用与小时分布也跟着收窄。
        let only_phone = BTreeSet::from(["phone".to_string()]);
        let phone = range_summary(
            &data,
            "2026-12-05",
            "2026-12-06",
            8 * 3600,
            Some(&only_phone),
        );
        assert_eq!(phone.total_minutes, 60);
        assert_eq!(phone.activity_minutes, 60);
        assert_eq!(phone.apps.len(), 1);
        assert_eq!(phone.apps[0].app_key, "edge");
        assert_eq!(phone.days[0].activity_minutes, 60);
        assert_eq!(phone.days[1].activity_minutes, 0);
        assert_eq!(phone.hours[9], 30);
        assert_eq!(phone.hours[10], 30);
        assert_eq!(phone.hours.iter().sum::<i64>(), 60);

        // 隐藏 momo：它的计时从目标、应用与小时分布里一起消失，数据本身不动。
        let hidden = BTreeSet::from(["momo".to_string()]);
        let without_momo = range_summary_with(
            &data,
            "2026-12-05",
            "2026-12-06",
            8 * 3600,
            None,
            Some(&hidden),
        );
        assert_eq!(without_momo.total_minutes, 60);
        assert_eq!(without_momo.activity_minutes, 120);
        assert!(without_momo.apps.iter().all(|app| app.app_key != "momo"));
        assert_eq!(without_momo.hours[9], 30);
        assert_eq!(without_momo.hours[11], 0);
    }

    #[test]
    fn overlap_needs_review_but_reviewed_day_drops_out() {
        let mut data = StudyData::empty("pc");
        data.sessions = vec![
            session(
                "a",
                "pc",
                "class",
                Category::Other,
                "2026-12-03",
                "2026-12-03T09:00:00+08:00",
                "2026-12-03T09:30:00+08:00",
                SessionStatus::Counted,
            ),
            session(
                "b",
                "phone",
                "shanbay",
                Category::Vocab,
                "2026-12-03",
                "2026-12-03T09:10:00+08:00",
                "2026-12-03T09:20:00+08:00",
                SessionStatus::Counted,
            ),
        ];
        let need = review_need(&data, "2026-12-03").unwrap();
        assert_eq!(need.overlap_minutes, 10);
        assert_eq!(review_dates(&data, "2026-12-04"), vec!["2026-12-03"]);

        data.day_reviews.push(DayReview {
            local_date: "2026-12-03".into(),
            resolution: ReviewResolution::Union,
            note: String::new(),
            updated_at: "2026-12-04T12:00:00+08:00".into(),
            updated_by: "pc".into(),
        });
        assert!(review_need(&data, "2026-12-03").is_none());
        assert!(review_dates(&data, "2026-12-04").is_empty());
    }

    #[test]
    fn overlapping_ids_are_symmetric_and_skip_the_same_app() {
        let a = session(
            "a",
            "pc",
            "class",
            Category::Other,
            "2026-12-03",
            "2026-12-03T09:00:00+08:00",
            "2026-12-03T09:30:00+08:00",
            SessionStatus::Counted,
        );
        let b = session(
            "b",
            "pc",
            "shanbay",
            Category::Vocab,
            "2026-12-03",
            "2026-12-03T09:10:00+08:00",
            "2026-12-03T09:20:00+08:00",
            SessionStatus::Counted,
        );
        let c = session(
            "c",
            "pc",
            "class",
            Category::Other,
            "2026-12-03",
            "2026-12-03T09:10:00+08:00",
            "2026-12-03T09:20:00+08:00",
            SessionStatus::Counted,
        );
        let d = session(
            "d",
            "pc",
            "notes",
            Category::OtherEnglish,
            "2026-12-03",
            "2026-12-03T11:00:00+08:00",
            "2026-12-03T11:30:00+08:00",
            SessionStatus::Counted,
        );
        let refs: Vec<&Session> = vec![&a, &b, &c, &d];
        let pairs = overlapping_ids(&refs);
        assert_eq!(
            pairs.get("a"),
            Some(&vec!["b".to_string()]),
            "a 与 c 是同一个应用，不互相算并发"
        );
        assert_eq!(
            pairs.get("b"),
            Some(&vec!["a".to_string(), "c".to_string()])
        );
        assert_eq!(pairs.get("c"), Some(&vec!["b".to_string()]));
        assert!(!pairs.contains_key("d"), "没有重叠就不列");
    }

    #[test]
    fn merge_is_symmetric_and_unions_ids() {
        let mut a = StudyData::empty("pc");
        a.sessions.push(session(
            "same",
            "pc",
            "momo",
            Category::Cards,
            "2026-12-04",
            "2026-12-04T19:00:00+08:00",
            "2026-12-04T19:30:00+08:00",
            SessionStatus::Counted,
        ));
        a.sessions.push(session(
            "only-a",
            "pc",
            "momo",
            Category::Cards,
            "2026-12-04",
            "2026-12-04T20:00:00+08:00",
            "2026-12-04T20:10:00+08:00",
            SessionStatus::Counted,
        ));
        let mut b = StudyData::empty("phone");
        let mut same = session(
            "same",
            "phone",
            "momo",
            Category::Cards,
            "2026-12-04",
            "2026-12-04T19:00:00+08:00",
            "2026-12-04T19:30:00+08:00",
            SessionStatus::Counted,
        );
        same.updated_at = "2026-12-04T21:00:00+08:00".into();
        b.sessions.push(same);
        b.sessions.push(session(
            "only-b",
            "phone",
            "shanbay",
            Category::Vocab,
            "2026-12-04",
            "2026-12-04T19:20:00+08:00",
            "2026-12-04T19:40:00+08:00",
            SessionStatus::Counted,
        ));
        b.goal = Goal {
            minutes: 240,
            updated_at: "2026-12-04T08:00:00+08:00".into(),
            updated_by: "phone".into(),
        };

        let ab = merge(&a, &b);
        let ba = merge(&b, &a);
        assert_eq!(ab.sessions, ba.sessions);
        assert_eq!(ab.rules, ba.rules);
        assert_eq!(ab.goal, ba.goal);
        assert_eq!(ab.sessions.len(), 3);
        assert_eq!(ab.goal.minutes, 240);
        assert_eq!(
            ab.sessions
                .iter()
                .find(|s| s.id == "same")
                .unwrap()
                .device_id,
            "phone"
        );
    }

    #[test]
    fn merge_keeps_rule_tombstones() {
        let mut a = StudyData::empty("pc");
        let mut rule = Rule::new(
            MatchKind::Process,
            "momo",
            Category::Cards,
            "墨墨",
            "2026-12-04T08:00:00+08:00",
            "pc",
        );
        rule.deleted_at = Some("2026-12-04T09:00:00+08:00".into());
        rule.updated_at = "2026-12-04T09:00:00+08:00".into();
        a.rules.push(rule.clone());
        let b = StudyData::empty("phone");
        let merged = merge(&a, &b);
        assert_eq!(merged.rules.len(), 1);
        assert!(!merged.rules[0].is_live());
    }

    #[test]
    fn rejects_a_newer_schema() {
        let mut data = StudyData::empty("pc");
        data.schema_version = STUDY_SCHEMA_VERSION + 1;
        assert!(unknown_schema(&data));
    }

    #[test]
    fn fingerprint_ignores_order_device_and_generated_at() {
        let mut a = StudyData::empty("pc");
        a.sessions.push(session(
            "s1",
            "pc",
            "momo",
            Category::Cards,
            "2026-12-04",
            "2026-12-04T19:00:00+08:00",
            "2026-12-04T19:40:00+08:00",
            SessionStatus::Counted,
        ));
        a.sessions.push(session(
            "s2",
            "pc",
            "shanbay",
            Category::Vocab,
            "2026-12-04",
            "2026-12-04T20:00:00+08:00",
            "2026-12-04T20:10:00+08:00",
            SessionStatus::Counted,
        ));
        let mut b = a.clone();
        b.generated_at = Some("2026-12-05T08:00:00+08:00".into());
        b.device_id = "phone".into();
        b.sessions.reverse();
        assert_eq!(fingerprint(&a), fingerprint(&b));
        b.sessions[0].counted_minutes = Some(5);
        assert_ne!(fingerprint(&a), fingerprint(&b));
    }

    #[test]
    fn empty_day_is_neutral() {
        let data = StudyData::empty("pc");
        let summary = day_summary(&data, "2026-12-04");
        assert_eq!(summary.total_minutes, 0);
        assert!(summary.categories.is_empty());
        assert!(!summary.pending_review);
        assert!(review_dates(&data, "2026-12-04").is_empty());
    }
}

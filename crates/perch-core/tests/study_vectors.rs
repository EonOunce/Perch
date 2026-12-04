//! `tests/vectors/study/` 的执行端。Kotlin 读同一批文件、断言同一批期望（DESIGN §15.1）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use perch_core::date_boundary::parse_instant;
use perch_core::study::{
    classify, day_summary, merge, normalize_app_key, review_dates, rule_id, split_at_boundary,
    Category, DayReview, MatchKind, Rule, Session, StudyData,
};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vector {
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    note: String,
    #[serde(default)]
    normalize_app: Vec<NormalizeCase>,
    #[serde(default)]
    rule_id: Vec<RuleIdCase>,
    #[serde(default)]
    classify: Vec<ClassifyCase>,
    #[serde(default)]
    split: Vec<SplitCase>,
    #[serde(default)]
    summary: Vec<SummaryCase>,
    #[serde(default)]
    review_dates: Vec<ReviewDatesCase>,
    #[serde(default)]
    merge: Vec<MergeCase>,
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NormalizeCase {
    input: String,
    expect: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleIdCase {
    kind: String,
    pattern: String,
    expect: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClassifyCase {
    #[serde(default)]
    label: String,
    app_key: String,
    #[serde(default)]
    title: Option<String>,
    rules: Vec<Rule>,
    expect: Option<ClassifyExpect>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClassifyExpect {
    category: Category,
    rule_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SplitCase {
    #[serde(default)]
    label: String,
    start: String,
    end: String,
    offset_secs: i32,
    expect: Vec<SegmentExpect>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SegmentExpect {
    local_date: String,
    start: String,
    end: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SummaryCase {
    #[serde(default)]
    label: String,
    date: String,
    #[serde(default)]
    goal_minutes: Option<i32>,
    sessions: Vec<Session>,
    #[serde(default)]
    day_reviews: Vec<DayReview>,
    expect: SummaryExpect,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SummaryExpect {
    total_minutes: i64,
    categories: Vec<CategoryExpect>,
    pending_review: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CategoryExpect {
    category: Category,
    minutes: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewDatesCase {
    #[serde(default)]
    label: String,
    before: String,
    sessions: Vec<Session>,
    #[serde(default)]
    day_reviews: Vec<DayReview>,
    expect: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeCase {
    #[serde(default)]
    label: String,
    local: MergeSide,
    remote: MergeSide,
    expect: MergeExpect,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeSide {
    device_id: String,
    goal_minutes: i32,
    #[serde(default)]
    goal_updated_at: String,
    #[serde(default)]
    sessions: Vec<Session>,
    #[serde(default)]
    rules: Vec<Rule>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeExpect {
    session_ids: Vec<String>,
    same_winner: String,
    goal_minutes: i32,
    rule_ids: Vec<String>,
    live_rule_ids: Vec<String>,
}

fn vectors_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/vectors/study")
        .canonicalize()
        .expect("tests/vectors/study 目录应该存在")
}

fn side(side: &MergeSide) -> StudyData {
    let mut data = StudyData::empty(&side.device_id);
    data.goal.minutes = side.goal_minutes;
    data.goal.updated_at = side.goal_updated_at.clone();
    data.goal.updated_by = side.device_id.clone();
    data.sessions = side.sessions.clone();
    data.rules = side.rules.clone();
    data
}

fn data_of(
    device: &str,
    sessions: Vec<Session>,
    day_reviews: Vec<DayReview>,
    goal_minutes: Option<i32>,
) -> StudyData {
    let mut data = StudyData::empty(device);
    if let Some(minutes) = goal_minutes {
        data.goal.minutes = minutes;
    }
    data.sessions = sessions;
    data.day_reviews = day_reviews;
    data
}

fn kind_of(s: &str) -> MatchKind {
    match s {
        "process" => MatchKind::Process,
        "package" => MatchKind::Package,
        "title" => MatchKind::Title,
        other => panic!("未知 kind：{other}"),
    }
}

#[test]
fn study_vectors_match_the_rust_implementation() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(vectors_dir())
        .expect("读不到学习向量目录")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "tests/vectors/study 里一条向量都没有");

    let mut checked = 0usize;
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let v: Vector = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("{} 读不出来: {e}", path.display()));
        assert!(
            v.unknown.is_empty(),
            "{} 有不认识的字段 {:?}",
            path.display(),
            v.unknown.keys()
        );
        let at = |what: &str, i: usize| format!("{} · {} · {what}[{i}]", path.display(), v.name);

        for (i, c) in v.normalize_app.iter().enumerate() {
            assert_eq!(
                normalize_app_key(&c.input),
                c.expect,
                "{}",
                at("normalize", i)
            );
            checked += 1;
        }
        for (i, c) in v.rule_id.iter().enumerate() {
            assert_eq!(
                rule_id(kind_of(&c.kind), &c.pattern),
                c.expect,
                "{}",
                at("ruleId", i)
            );
            checked += 1;
        }
        for (i, c) in v.classify.iter().enumerate() {
            let got = classify(&c.app_key, c.title.as_deref(), &c.rules);
            match &c.expect {
                None => assert!(
                    got.is_none(),
                    "{} 本该不命中（{}）",
                    at("classify", i),
                    c.label
                ),
                Some(expect) => {
                    let got = got.expect("本该命中");
                    assert_eq!(
                        got.category,
                        expect.category,
                        "{} {}",
                        at("classify", i),
                        c.label
                    );
                    assert_eq!(
                        got.rule_id,
                        expect.rule_id,
                        "{} {}",
                        at("classify", i),
                        c.label
                    );
                }
            }
            checked += 1;
        }
        for (i, c) in v.split.iter().enumerate() {
            let start = parse_instant(&c.start).unwrap();
            let end = parse_instant(&c.end).unwrap();
            let got = split_at_boundary(start, end, c.offset_secs);
            assert_eq!(got.len(), c.expect.len(), "{} {}", at("split", i), c.label);
            for (j, expected) in c.expect.iter().enumerate() {
                assert_eq!(
                    got[j].local_date,
                    expected.local_date,
                    "{} #{j}",
                    at("split", i)
                );
                assert_eq!(
                    got[j].start_ms,
                    parse_instant(&expected.start).unwrap(),
                    "{} #{j}",
                    at("split", i)
                );
                assert_eq!(
                    got[j].end_ms,
                    parse_instant(&expected.end).unwrap(),
                    "{} #{j}",
                    at("split", i)
                );
            }
            checked += 1;
        }
        for (i, c) in v.summary.iter().enumerate() {
            let data = data_of(
                "vector",
                c.sessions.clone(),
                c.day_reviews.clone(),
                c.goal_minutes,
            );
            let got = day_summary(&data, &c.date);
            assert_eq!(
                got.total_minutes,
                c.expect.total_minutes,
                "{} {}",
                at("summary", i),
                c.label
            );
            let categories: Vec<(Category, i64)> = got
                .categories
                .iter()
                .map(|x| (x.category, x.minutes))
                .collect();
            let expected: Vec<(Category, i64)> = c
                .expect
                .categories
                .iter()
                .map(|x| (x.category, x.minutes))
                .collect();
            assert_eq!(categories, expected, "{} {}", at("summary", i), c.label);
            assert_eq!(
                got.pending_review,
                c.expect.pending_review,
                "{} {}",
                at("summary", i),
                c.label
            );
            checked += 1;
        }
        for (i, c) in v.review_dates.iter().enumerate() {
            let data = data_of("vector", c.sessions.clone(), c.day_reviews.clone(), None);
            assert_eq!(
                review_dates(&data, &c.before),
                c.expect,
                "{} {}",
                at("reviewDates", i),
                c.label
            );
            checked += 1;
        }
        for (i, c) in v.merge.iter().enumerate() {
            let local = side(&c.local);
            let remote = side(&c.remote);
            let ab = merge(&local, &remote);
            let ba = merge(&remote, &local);
            // 输出带发起方的 deviceId（由宿主随后盖章），比较内容而不是整份结构。
            assert_eq!(ab.sessions, ba.sessions, "{} 会话必须对称", at("merge", i));
            assert_eq!(ab.rules, ba.rules, "{} 规则必须对称", at("merge", i));
            assert_eq!(ab.goal, ba.goal, "{} 目标必须对称", at("merge", i));
            assert_eq!(
                ab.day_reviews,
                ba.day_reviews,
                "{} 复核必须对称",
                at("merge", i)
            );
            let ids: Vec<String> = ab.sessions.iter().map(|s| s.id.clone()).collect();
            assert_eq!(ids, c.expect.session_ids, "{} {}", at("merge", i), c.label);
            let same = ab.sessions.iter().find(|s| s.id == "same").unwrap();
            assert_eq!(
                same.device_id,
                c.expect.same_winner,
                "{} {}",
                at("merge", i),
                c.label
            );
            assert_eq!(
                ab.goal.minutes,
                c.expect.goal_minutes,
                "{} {}",
                at("merge", i),
                c.label
            );
            let rule_ids: Vec<String> = ab.rules.iter().map(|r| r.id.clone()).collect();
            assert_eq!(
                rule_ids,
                c.expect.rule_ids,
                "{} {}",
                at("merge", i),
                c.label
            );
            let live: Vec<String> = ab
                .rules
                .iter()
                .filter(|r| r.is_live())
                .map(|r| r.id.clone())
                .collect();
            assert_eq!(
                live,
                c.expect.live_rule_ids,
                "{} {}",
                at("merge", i),
                c.label
            );
            checked += 1;
        }
    }
    assert!(checked >= 14, "断言数量异常少（只有 {checked} 条）");
    println!("学习向量 {checked} 条断言全部通过");
}

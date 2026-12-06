//! 活动标签：分组、标签、应用归属与本地推荐（DESIGN §16 设置 · 活动标签）。
//!
//! 标签只描述「这段时间在干什么」，不参与英语目标口径：目标仍按 `Category` 并集，
//! 概览中环与图例按标签着色。推荐是本地关键词规则，不联网、不冒充 AI。

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::study::AppMinutes;

pub const TAGS_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TagBook {
    pub schema_version: u32,
    pub groups: Vec<TagGroup>,
    pub tags: Vec<Tag>,
}

impl Default for TagBook {
    fn default() -> Self {
        TagBook {
            schema_version: TAGS_SCHEMA_VERSION,
            groups: Vec::new(),
            tags: Vec::new(),
        }
    }
}

impl TagBook {
    pub fn empty() -> Self {
        Self::default()
    }

    /// 保存前的清理：去掉空名、重复 id，补组归属，并保证一个应用只属于一个标签。
    /// 第一个标签优先，后面的重复归属被丢掉——界面上看得见的是「已归到某处」。
    pub fn sanitize(&mut self) {
        self.schema_version = TAGS_SCHEMA_VERSION;
        let mut group_ids: BTreeSet<String> = BTreeSet::new();
        self.groups.retain(|group| {
            let id = group.id.trim().to_string();
            let name = group.name.trim().to_string();
            !id.is_empty() && !name.is_empty() && group_ids.insert(id)
        });
        for group in &mut self.groups {
            group.id = group.id.trim().to_string();
            group.name = group.name.trim().to_string();
        }
        let fallback = self.groups.first().map(|group| group.id.clone());
        let mut tag_ids: BTreeSet<String> = BTreeSet::new();
        let mut claimed: BTreeSet<String> = BTreeSet::new();
        self.tags.retain_mut(|tag| {
            tag.id = tag.id.trim().to_string();
            tag.name = tag.name.trim().to_string();
            tag.color = tag.color.trim().to_string();
            if tag.id.is_empty() || tag.name.is_empty() || !tag_ids.insert(tag.id.clone()) {
                return false;
            }
            if !self.groups.iter().any(|group| group.id == tag.group_id) {
                match &fallback {
                    Some(id) => tag.group_id = id.clone(),
                    None => return false,
                }
            }
            if tag.color.is_empty() {
                tag.color = "#8A7A6A".to_string();
            }
            tag.apps.retain(|app| {
                let app = app.trim();
                !app.is_empty() && claimed.insert(app.to_string())
            });
            true
        });
    }

    pub fn tag_for(&self, app_key: &str) -> Option<&Tag> {
        self.tags
            .iter()
            .find(|tag| tag.apps.iter().any(|app| app == app_key))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TagGroup {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tag {
    pub id: String,
    pub group_id: String,
    pub name: String,
    /// `#RRGGBB`；概览中环与图例都用它。
    pub color: String,
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagMinutes {
    pub tag_id: String,
    pub name: String,
    pub color: String,
    pub minutes: i64,
}

/// 按标签汇总一段时间的应用分钟；返回（有标签的部分、未归到任何标签的分钟）。
/// 分母是应用分钟之和，和概览外环同一个口径。
pub fn tag_minutes(book: &TagBook, apps: &[AppMinutes]) -> (Vec<TagMinutes>, i64) {
    let mut totals: Vec<TagMinutes> = book
        .tags
        .iter()
        .map(|tag| TagMinutes {
            tag_id: tag.id.clone(),
            name: tag.name.clone(),
            color: tag.color.clone(),
            minutes: 0,
        })
        .collect();
    let mut untagged = 0;
    for app in apps {
        match book.tag_for(&app.app_key) {
            Some(tag) => {
                if let Some(row) = totals.iter_mut().find(|row| row.tag_id == tag.id) {
                    row.minutes += app.minutes;
                }
            }
            None => untagged += app.minutes,
        }
    }
    totals.retain(|row| row.minutes > 0);
    totals.sort_by(|a, b| b.minutes.cmp(&a.minutes).then_with(|| a.name.cmp(&b.name)));
    (totals, untagged)
}

/// 推荐只看这些信号：进程名（已规范化）、显示名、当前英语分类。
#[derive(Debug, Clone, Copy)]
pub struct AppSignal<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub category: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedTag {
    pub name: String,
    pub color: String,
    pub apps: Vec<String>,
}

const RECOMMEND_ORDER: [&str; 7] = ["英语学习", "编程", "绘画", "办公", "笔记", "影音", "游戏"];

fn color_for(name: &str) -> &'static str {
    match name {
        "英语学习" => "#6F8465",
        "编程" => "#5F7D8C",
        "绘画" => "#B07A4E",
        "办公" => "#A08A5A",
        "笔记" => "#8A7A6A",
        "影音" => "#9A6F6A",
        "游戏" => "#8C7D90",
        _ => "#8A7A6A",
    }
}

const BROWSERS: [&str; 8] = [
    "msedge", "chrome", "firefox", "brave", "opera", "vivaldi", "safari", "360se",
];
const CHATS: [&str; 9] = [
    "wechat", "weixin", "qq", "tim", "telegram", "discord", "feishu", "dingtalk", "whatsapp",
];

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

/// 只给用途明确的应用归类；浏览器、聊天与认不出的应用留空（与 PinTime 的口径一致）。
fn classify(signal: &AppSignal) -> Option<&'static str> {
    let key = signal.key.to_ascii_lowercase();
    let name = signal.name.to_ascii_lowercase();
    if key == "manual" || BROWSERS.contains(&key.as_str()) || CHATS.contains(&key.as_str()) {
        return None;
    }
    let english_category = matches!(
        signal.category,
        Some("vocab" | "reading" | "sentences" | "cards" | "otherEnglish")
    );
    if english_category
        || contains_any(
            &key,
            &[
                "anki",
                "baicizhan",
                "momo",
                "eudic",
                "duolingo",
                "quizlet",
                "shanbay",
                "youzhi",
            ],
        )
        || contains_any(
            &name,
            &["百词斩", "墨墨", "欧路", "不背", "多邻国", "扇贝", "英语"],
        )
    {
        return Some("英语学习");
    }
    if signal.category == Some("coding")
        || contains_any(
            &key,
            &[
                "code",
                "vscode",
                "cursor",
                "idea",
                "pycharm",
                "clion",
                "goland",
                "webstorm",
                "rider",
                "devenv",
                "windowsterminal",
                "powershell",
                "cmd",
                "sublime",
                "notepad++",
            ],
        )
    {
        return Some("编程");
    }
    if signal.category == Some("drawing")
        || contains_any(
            &key,
            &[
                "photoshop",
                "illustrator",
                "krita",
                "sai2",
                "clipstudio",
                "procreate",
                "aseprite",
                "figma",
                "paint",
            ],
        )
    {
        return Some("绘画");
    }
    if contains_any(
        &key,
        &[
            "winword", "excel", "powerpnt", "wps", "et", "wpp", "acrobat", "acrord32",
        ],
    ) {
        return Some("办公");
    }
    if contains_any(
        &key,
        &[
            "notion", "obsidian", "onenote", "typora", "logseq", "joplin",
        ],
    ) {
        return Some("笔记");
    }
    if contains_any(
        &key,
        &[
            "potplayer",
            "vlc",
            "bilibili",
            "iqiyi",
            "youku",
            "netflix",
            "spotify",
            "cloudmusic",
            "qqmusic",
            "foobar",
        ],
    ) {
        return Some("影音");
    }
    if contains_any(
        &key,
        &[
            "steam",
            "epicgameslauncher",
            "battle.net",
            "wegame",
            "genshinimpact",
            "yuanshen",
            "javaw",
        ],
    ) {
        return Some("游戏");
    }
    None
}

/// 从应用清单给出建议；同一名字的应用合进一个标签，重复应用只算一次。
pub fn suggest_tags(signals: &[AppSignal]) -> Vec<SuggestedTag> {
    let mut buckets: Vec<(String, Vec<String>)> = Vec::new();
    for signal in signals {
        let Some(name) = classify(signal) else {
            continue;
        };
        let app = signal.key.to_string();
        match buckets.iter_mut().find(|(tag, _)| tag == name) {
            Some((_, apps)) => {
                if !apps.contains(&app) {
                    apps.push(app);
                }
            }
            None => buckets.push((name.to_string(), vec![app])),
        }
    }
    let mut out: Vec<SuggestedTag> = buckets
        .into_iter()
        .filter(|(_, apps)| !apps.is_empty())
        .map(|(name, mut apps)| {
            apps.sort();
            SuggestedTag {
                color: color_for(&name).to_string(),
                name,
                apps,
            }
        })
        .collect();
    out.sort_by_key(|tag| {
        RECOMMEND_ORDER
            .iter()
            .position(|name| *name == tag.name)
            .unwrap_or(usize::MAX)
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app<'a>(key: &'a str, name: &'a str, category: Option<&'a str>) -> AppSignal<'a> {
        AppSignal {
            key,
            name,
            category,
        }
    }

    fn group(id: &str, name: &str) -> TagGroup {
        TagGroup {
            id: id.into(),
            name: name.into(),
        }
    }

    fn tag(id: &str, group_id: &str, name: &str, apps: &[&str]) -> Tag {
        Tag {
            id: id.into(),
            group_id: group_id.into(),
            name: name.into(),
            color: "#6F8465".into(),
            apps: apps.iter().map(|app| app.to_string()).collect(),
        }
    }

    #[test]
    fn sanitize_keeps_one_owner_per_app() {
        let mut book = TagBook {
            schema_version: 99,
            groups: vec![group("g1", "学习"), group("g1", "重复")],
            tags: vec![
                tag("t1", "g1", "英语", &["momo", "momo"]),
                tag("t2", "g2", "其它", &["momo", "msedge"]),
            ],
        };
        book.sanitize();
        assert_eq!(book.schema_version, TAGS_SCHEMA_VERSION);
        assert_eq!(book.groups.len(), 1);
        // 未知分组落到第一个组，不再丢标签。
        assert_eq!(book.tags[1].group_id, "g1");
        assert_eq!(book.tags[0].apps, vec!["momo"]);
        assert_eq!(book.tags[1].apps, vec!["msedge"]);
        assert_eq!(book.tag_for("momo").unwrap().id, "t1");
    }

    #[test]
    fn tag_minutes_sum_tagged_and_untagged() {
        let book = TagBook {
            schema_version: TAGS_SCHEMA_VERSION,
            groups: vec![group("g1", "学习")],
            tags: vec![
                tag("t1", "g1", "英语", &["momo", "eudic"]),
                tag("t2", "g1", "编程", &["code"]),
            ],
        };
        let apps = vec![
            AppMinutes {
                app_key: "momo".into(),
                minutes: 60,
            },
            AppMinutes {
                app_key: "eudic".into(),
                minutes: 20,
            },
            AppMinutes {
                app_key: "code".into(),
                minutes: 30,
            },
            AppMinutes {
                app_key: "msedge".into(),
                minutes: 15,
            },
        ];
        let (rows, untagged) = tag_minutes(&book, &apps);
        assert_eq!(rows[0].name, "英语");
        assert_eq!(rows[0].minutes, 80);
        assert_eq!(rows[1].minutes, 30);
        assert_eq!(untagged, 15);
    }

    #[test]
    fn recommendation_is_local_and_skips_browsers_and_chat() {
        let signals = vec![
            app("momo", "墨墨背单词", Some("vocab")),
            app("msedge", "Microsoft Edge", Some("other")),
            app("wechat", "微信", None),
            app("code", "Visual Studio Code", Some("coding")),
            app("potplayermini64", "PotPlayer", None),
            app("unknownapp", "不认识", None),
        ];
        let tags = suggest_tags(&signals);
        let names: Vec<&str> = tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, vec!["英语学习", "编程", "影音"]);
        assert_eq!(tags[0].apps, vec!["momo"]);
        assert_eq!(tags[1].apps, vec!["code"]);
        assert_eq!(tags[2].apps, vec!["potplayermini64"]);
    }

    #[test]
    fn recommendation_merges_apps_under_one_tag() {
        let signals = vec![
            app("momo", "墨墨", Some("vocab")),
            app("eudic", "欧路词典", None),
        ];
        let tags = suggest_tags(&signals);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].apps, vec!["eudic", "momo"]);
    }
}

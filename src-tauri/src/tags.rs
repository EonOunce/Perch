//! 活动标签的宿主侧：`tags.json` 状态、保存与推荐命令（DESIGN §16 设置 · 活动标签）。
//!
//! 推荐只用本地关键词规则，不联网；结论与「只归类用途明确的应用」的口径在 `perch-core::tags`。

use std::path::PathBuf;
use std::sync::Mutex;

use perch_core::tags::{
    suggest_tags, tag_minutes, AppSignal, SuggestedTag, Tag, TagBook, TagGroup, TagMinutes,
};
use perch_core::{StorageError, TagStore};
use serde::Serialize;
use tauri::Emitter;

use crate::clock;
use crate::store::SharedPrefs;

pub struct TagState {
    store: TagStore,
    book: Mutex<TagBook>,
    read_only: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagView {
    pub groups: Vec<TagGroup>,
    pub tags: Vec<Tag>,
    pub read_only: Option<String>,
}

impl TagState {
    pub fn load(root: PathBuf) -> TagState {
        let store = TagStore::new(root);
        match store.load() {
            Ok(book) => TagState {
                store,
                book: Mutex::new(book),
                read_only: None,
            },
            Err(StorageError::NotFound) => TagState {
                store,
                book: Mutex::new(TagBook::empty()),
                read_only: None,
            },
            Err(err) => TagState {
                store,
                book: Mutex::new(TagBook::empty()),
                read_only: Some(err.user_message()),
            },
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TagBook> {
        self.book
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn view(&self) -> TagView {
        let book = self.lock();
        TagView {
            groups: book.groups.clone(),
            tags: book.tags.clone(),
            read_only: self.read_only.clone(),
        }
    }

    pub fn save(&self, groups: Vec<TagGroup>, tags: Vec<Tag>) -> Result<TagView, String> {
        if let Some(reason) = &self.read_only {
            return Err(reason.clone());
        }
        let mut next = TagBook {
            schema_version: perch_core::tags::TAGS_SCHEMA_VERSION,
            groups,
            tags,
        };
        next.sanitize();
        let now = clock::now();
        self.store
            .save(&mut next, now.instant_ms, now.offset_secs)
            .map_err(|err| err.user_message())?;
        crate::db::mirror_at(self.store.root(), "tags.json");
        *self.lock() = next;
        Ok(self.view())
    }

    pub fn tag_minutes(&self, apps: &[perch_core::study::AppMinutes]) -> (Vec<TagMinutes>, i64) {
        tag_minutes(&self.lock(), apps)
    }
}

#[tauri::command]
pub fn tags_get(state: tauri::State<'_, TagState>) -> TagView {
    state.view()
}

#[tauri::command]
pub fn tags_save(
    app: tauri::AppHandle,
    groups: Vec<TagGroup>,
    tags: Vec<Tag>,
    state: tauri::State<'_, TagState>,
) -> Result<TagView, String> {
    let view = state.save(groups, tags)?;
    let _ = app.emit("perch:tags", ());
    Ok(view)
}

/// 本地推荐：把当前台账里的应用按用途归类；已在某个标签里的应用不再建议。
#[tauri::command]
pub fn tags_recommend(
    state: tauri::State<'_, crate::study::StudyState>,
    tags: tauri::State<'_, TagState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Vec<SuggestedTag> {
    let hidden = prefs
        .with(|prefs| Ok(prefs.settings().study_hidden_apps.clone()))
        .unwrap_or_default();
    let book = tags.view();
    let claimed: std::collections::BTreeSet<String> = book
        .tags
        .iter()
        .flat_map(|tag| tag.apps.iter().cloned())
        .collect();
    let rows = crate::apps::rows(&state);
    let signals: Vec<AppSignal<'_>> = rows
        .iter()
        .filter(|row| !hidden.iter().any(|key| key == &row.app_key))
        .filter(|row| !claimed.contains(&row.app_key))
        .map(|row| AppSignal {
            key: &row.app_key,
            name: &row.name,
            category: row.category.as_deref(),
        })
        .collect();
    suggest_tags(&signals)
}

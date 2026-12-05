//! 计划册的命令层（DESIGN §16）：`plan.json` 的读写、一周排布与实际进度。
//!
//! 吸附、跨日、列排布与「实际多少分钟」全在 `perch_core::plan`；
//! 这里只负责加锁、落盘、按周取数，以及把结果拼成界面要的形状。

use std::path::PathBuf;
use std::sync::Mutex;

use perch_core::date_boundary::{add_days, week_start};
use perch_core::plan::{actual_minutes, lanes, PlanBlock, PlanData};
use perch_core::study::Category;
use perch_core::{PlanStore, StorageError};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::clock;
use crate::study::StudyState;

pub struct PlanState {
    inner: Mutex<Runtime>,
}

struct Runtime {
    store: PlanStore,
    data: PlanData,
    read_only: Option<String>,
}

impl PlanState {
    pub fn load(root: PathBuf) -> PlanState {
        let store = PlanStore::new(root);
        let (data, read_only) = match store.load() {
            Ok(data) => (data, None),
            Err(StorageError::NotFound) => (PlanData::empty(), None),
            Err(err) => (PlanData::empty(), Some(err.user_message())),
        };
        PlanState {
            inner: Mutex::new(Runtime {
                store,
                data,
                read_only,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Runtime> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn commit(&self, candidate: PlanData) -> Result<(), String> {
        let now = clock::now();
        let mut rt = self.lock();
        if candidate == rt.data {
            return Ok(());
        }
        if let Some(reason) = &rt.read_only {
            return Err(reason.clone());
        }
        rt.store
            .save(&candidate, now.instant_ms, now.offset_secs)
            .map_err(|err| err.user_message())?;
        crate::db::mirror_at(rt.store.root(), "plan.json");
        rt.data = candidate;
        Ok(())
    }

    fn board(&self, week: Option<&str>, study: &StudyState) -> PlanBoardView {
        let now = clock::now();
        let offset = now.offset_secs;
        let today = now.date();
        let monday = week
            .and_then(week_start)
            .or_else(|| week_start(&today))
            .unwrap_or_else(|| today.clone());
        let rt = self.lock();
        let days = (0..7)
            .filter_map(|offset_days| add_days(&monday, offset_days))
            .map(|date| {
                let blocks = rt.data.live_blocks_on(&date);
                let owned: Vec<PlanBlock> = blocks.iter().map(|block| (*block).clone()).collect();
                let columns = lanes(&owned);
                let views: Vec<PlanBlockView> = blocks
                    .iter()
                    .map(|block| {
                        let (lane, lane_count) = columns.get(&block.id).copied().unwrap_or((0, 1));
                        PlanBlockView {
                            id: block.id.clone(),
                            local_date: block.local_date.clone(),
                            start_minute: block.start_minute,
                            end_minute: block.end_minute,
                            planned_minutes: block.planned_minutes(),
                            category: block.category.map(|category| category.as_str()),
                            title: block.title.clone(),
                            note: block.note.clone(),
                            actual_minutes: study
                                .with_data(|data| actual_minutes(block, data, offset)),
                            lane,
                            lane_count,
                        }
                    })
                    .collect();
                PlanDayView {
                    date,
                    planned_minutes: views.iter().map(|block| block.planned_minutes).sum(),
                    actual_minutes: views.iter().map(|block| block.actual_minutes).sum(),
                    blocks: views,
                }
            })
            .collect::<Vec<_>>();
        PlanBoardView {
            monday,
            today,
            days,
            storage_error: rt.read_only.clone(),
        }
    }

    fn add(&self, edit: NewBlock) -> Result<String, String> {
        let now = clock::now();
        let category = parse_category(edit.category.as_deref())?;
        let id = format!("p_{}", uuid::Uuid::new_v4().simple());
        let block = PlanBlock::create(
            &id,
            &edit.local_date,
            edit.start_minute,
            edit.end_minute,
            category,
            edit.title.unwrap_or_default(),
            now.stamp(),
        )?;
        let mut candidate = self.lock().data.clone();
        candidate.blocks.push(block);
        self.commit(candidate)?;
        Ok(id)
    }

    fn update(&self, edit: BlockEdit) -> Result<(), String> {
        let now = clock::now();
        let mut candidate = self.lock().data.clone();
        let Some(block) = candidate
            .blocks
            .iter_mut()
            .find(|block| block.id == edit.id)
        else {
            return Err("找不到这个计划块。".to_string());
        };
        if let Some(date) = edit.local_date.as_deref() {
            block.set_date(date)?;
        }
        if let Some(start) = edit.start_minute {
            let end = edit.end_minute.unwrap_or(block.end_minute);
            block.set_span(start, end)?;
        } else if let Some(end) = edit.end_minute {
            let start = block.start_minute;
            block.set_span(start, end)?;
        }
        if edit.clear_category {
            block.set_category(None)?;
        } else if let Some(category) = edit.category.as_deref() {
            block.set_category(parse_category(Some(category))?)?;
        }
        if let Some(title) = edit.title {
            block.title = title;
        }
        if let Some(note) = edit.note {
            block.note = note;
        }
        block.updated_at = now.stamp();
        self.commit(candidate)
    }

    fn remove(&self, id: &str) -> Result<(), String> {
        let now = clock::now();
        let mut candidate = self.lock().data.clone();
        let Some(block) = candidate.blocks.iter_mut().find(|block| block.id == id) else {
            return Ok(());
        };
        block.deleted_at = Some(now.stamp());
        block.updated_at = now.stamp();
        self.commit(candidate)
    }

    fn restore(&self, id: &str) -> Result<(), String> {
        let now = clock::now();
        let mut candidate = self.lock().data.clone();
        let Some(block) = candidate.blocks.iter_mut().find(|block| block.id == id) else {
            return Err("找不到这个计划块。".to_string());
        };
        block.deleted_at = None;
        block.updated_at = now.stamp();
        self.commit(candidate)
    }
}

fn parse_category(value: Option<&str>) -> Result<Option<Category>, String> {
    match value {
        None | Some("") => Ok(None),
        Some(text) => Category::parse(text)
            .map(Some)
            .ok_or_else(|| "不认识的类别。".to_string()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBlock {
    pub local_date: String,
    pub start_minute: i32,
    pub end_minute: i32,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockEdit {
    pub id: String,
    #[serde(default)]
    pub local_date: Option<String>,
    #[serde(default)]
    pub start_minute: Option<i32>,
    #[serde(default)]
    pub end_minute: Option<i32>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub clear_category: bool,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBlockView {
    pub id: String,
    pub local_date: String,
    pub start_minute: i32,
    pub end_minute: i32,
    pub planned_minutes: i32,
    pub category: Option<&'static str>,
    pub title: String,
    pub note: String,
    pub actual_minutes: i64,
    pub lane: usize,
    pub lane_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDayView {
    pub date: String,
    pub planned_minutes: i32,
    pub actual_minutes: i64,
    pub blocks: Vec<PlanBlockView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBoardView {
    pub monday: String,
    pub today: String,
    pub days: Vec<PlanDayView>,
    pub storage_error: Option<String>,
}

#[tauri::command]
pub fn plan_board(
    week: Option<String>,
    state: tauri::State<'_, PlanState>,
    study: tauri::State<'_, StudyState>,
) -> PlanBoardView {
    state.board(week.as_deref(), &study)
}

#[tauri::command]
pub fn plan_block_add(
    app: AppHandle,
    block: NewBlock,
    state: tauri::State<'_, PlanState>,
) -> Result<String, String> {
    let id = state.add(block)?;
    let _ = app.emit("perch:plan", ());
    Ok(id)
}

#[tauri::command]
pub fn plan_block_update(
    app: AppHandle,
    edit: BlockEdit,
    state: tauri::State<'_, PlanState>,
) -> Result<(), String> {
    state.update(edit)?;
    let _ = app.emit("perch:plan", ());
    Ok(())
}

#[tauri::command]
pub fn plan_block_remove(
    app: AppHandle,
    id: String,
    state: tauri::State<'_, PlanState>,
) -> Result<(), String> {
    state.remove(&id)?;
    let _ = app.emit("perch:plan", ());
    Ok(())
}

#[tauri::command]
pub fn plan_block_restore(
    app: AppHandle,
    id: String,
    state: tauri::State<'_, PlanState>,
) -> Result<(), String> {
    state.restore(&id)?;
    let _ = app.emit("perch:plan", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "perch-plan-shell-{}-{}-{tag}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_new_block_snaps_and_survives_a_round_trip() {
        let dir = scratch("add");
        let state = PlanState::load(dir.clone());
        let id = state
            .add(NewBlock {
                local_date: "2026-12-05".into(),
                start_minute: 63,
                end_minute: 78,
                category: Some("vocab".into()),
                title: Some("背词".into()),
            })
            .unwrap();
        let loaded = PlanStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.blocks.len(), 1);
        assert_eq!(loaded.blocks[0].id, id);
        assert_eq!(
            (loaded.blocks[0].start_minute, loaded.blocks[0].end_minute),
            (60, 90)
        );
        assert_eq!(loaded.blocks[0].category, Some(Category::Vocab));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn removing_leaves_a_tombstone_and_restore_brings_it_back() {
        let dir = scratch("remove");
        let state = PlanState::load(dir.clone());
        let id = state
            .add(NewBlock {
                local_date: "2026-12-05".into(),
                start_minute: 600,
                end_minute: 660,
                category: None,
                title: None,
            })
            .unwrap();
        state.remove(&id).unwrap();
        let loaded = PlanStore::new(dir.clone()).load().unwrap();
        assert!(loaded.blocks[0].deleted_at.is_some(), "删除要留墓碑");
        assert!(loaded.live_blocks_on("2026-12-05").is_empty());

        state.restore(&id).unwrap();
        let loaded = PlanStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.live_blocks_on("2026-12-05").len(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_corrupt_plan_file_is_read_only_and_never_overwritten() {
        const BROKEN: &str = "{ 这不是 JSON";
        let dir = scratch("corrupt");
        fs::write(dir.join("plan.json"), BROKEN).unwrap();
        let state = PlanState::load(dir.clone());
        let err = state
            .add(NewBlock {
                local_date: "2026-12-05".into(),
                start_minute: 600,
                end_minute: 660,
                category: None,
                title: None,
            })
            .unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(fs::read_to_string(dir.join("plan.json")).unwrap(), BROKEN);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn category_parsing_refuses_rule_only_values() {
        assert_eq!(parse_category(None).unwrap(), None);
        assert_eq!(parse_category(Some("")).unwrap(), None);
        assert_eq!(
            parse_category(Some("cards")).unwrap(),
            Some(Category::Cards)
        );
        assert!(parse_category(Some("nope")).is_err());
    }

    #[test]
    fn undo_uses_the_same_block_id() {
        // 前端撤销删除时按 id 恢复；id 不能变，否则选中态与撤销都会断。
        let dir = scratch("undo");
        let state = PlanState::load(dir.clone());
        let id = state
            .add(NewBlock {
                local_date: "2026-12-05".into(),
                start_minute: 540,
                end_minute: 600,
                category: None,
                title: None,
            })
            .unwrap();
        state.remove(&id).unwrap();
        state.restore(&id).unwrap();
        let loaded = PlanStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.blocks[0].id, id);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_board_lists_seven_days_from_monday() {
        let dir = scratch("board");
        let state = PlanState::load(dir.clone());
        let study_dir = scratch("board-study");
        let study = StudyState::load(study_dir.clone(), "pc");
        let board = state.board(Some("2026-12-06"), &study);
        assert_eq!(board.monday, "2026-11-30", "周日归上一周的周一");
        assert_eq!(board.days.len(), 7);
        assert_eq!(board.days[6].date, "2026-12-06");
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(study_dir);
    }
}

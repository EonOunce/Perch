//! 工具箱的命令层：`tools.json` 的读写（待办、便签、提醒、番茄钟偏好）。
//!
//! 与计划册同一套做法：core 管结构与落盘，这里只加锁、生成 ID、发出刷新事件。
//! 提醒是否到点由界面比较本地 ISO 时间，不在后台假装一个闹钟。

use std::path::PathBuf;
use std::sync::Mutex;

use perch_core::toolbox::{Note, Pomodoro, Reminder, Todo, ToolData, ToolStore};
use perch_core::StorageError;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::clock;

pub struct ToolState {
    inner: Mutex<Runtime>,
}

struct Runtime {
    store: ToolStore,
    data: ToolData,
    read_only: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolView {
    pub todos: Vec<Todo>,
    pub notes: Vec<Note>,
    pub reminders: Vec<Reminder>,
    pub pomodoro: Pomodoro,
    pub storage_error: Option<String>,
}

impl ToolState {
    pub fn load(root: PathBuf) -> ToolState {
        let store = ToolStore::new(root);
        let (data, read_only) = match store.load() {
            Ok(data) => (data, None),
            Err(StorageError::NotFound) => (ToolData::empty(), None),
            Err(err) => (ToolData::empty(), Some(err.user_message())),
        };
        ToolState {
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

    fn view(&self) -> ToolView {
        let rt = self.lock();
        view_of(&rt.data, &rt.read_only)
    }

    fn commit(&self, candidate: ToolData) -> Result<ToolView, String> {
        let now = clock::now();
        let mut rt = self.lock();
        if candidate == rt.data {
            return Ok(view_of(&rt.data, &rt.read_only));
        }
        if let Some(reason) = &rt.read_only {
            return Err(reason.clone());
        }
        rt.store
            .save(&candidate, now.instant_ms, now.offset_secs)
            .map_err(|err| err.user_message())?;
        crate::db::mirror_at(rt.store.root(), "tools.json");
        rt.data = candidate;
        Ok(view_of(&rt.data, &rt.read_only))
    }

    fn todo_add(&self, text: &str) -> Result<ToolView, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("先写一句要做什么。".to_string());
        }
        let now = clock::now().stamp();
        let mut candidate = self.lock().data.clone();
        candidate.todos.insert(
            0,
            Todo {
                id: format!("t_{}", uuid::Uuid::new_v4().simple()),
                text: text.to_string(),
                done: false,
                created_at: now.clone(),
                updated_at: now,
            },
        );
        self.commit(candidate)
    }

    fn todo_toggle(&self, id: &str, done: bool) -> Result<ToolView, String> {
        let now = clock::now().stamp();
        let mut candidate = self.lock().data.clone();
        let Some(todo) = candidate.todos.iter_mut().find(|todo| todo.id == id) else {
            return Err("找不到这条待办。".to_string());
        };
        todo.done = done;
        todo.updated_at = now;
        self.commit(candidate)
    }

    fn todo_remove(&self, id: &str) -> Result<ToolView, String> {
        let mut candidate = self.lock().data.clone();
        candidate.todos.retain(|todo| todo.id != id);
        self.commit(candidate)
    }

    fn note_add(&self) -> Result<ToolView, String> {
        let now = clock::now().stamp();
        let mut candidate = self.lock().data.clone();
        candidate.notes.insert(
            0,
            Note {
                id: format!("n_{}", uuid::Uuid::new_v4().simple()),
                text: String::new(),
                updated_at: now,
            },
        );
        self.commit(candidate)
    }

    fn note_update(&self, id: &str, text: &str) -> Result<ToolView, String> {
        let now = clock::now().stamp();
        let mut candidate = self.lock().data.clone();
        let Some(note) = candidate.notes.iter_mut().find(|note| note.id == id) else {
            return Err("找不到这张便签。".to_string());
        };
        note.text = text.to_string();
        note.updated_at = now;
        self.commit(candidate)
    }

    fn note_remove(&self, id: &str) -> Result<ToolView, String> {
        let mut candidate = self.lock().data.clone();
        candidate.notes.retain(|note| note.id != id);
        self.commit(candidate)
    }

    fn reminder_add(&self, text: &str, due_at: &str) -> Result<ToolView, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("先写一句要提醒什么。".to_string());
        }
        if perch_core::date_boundary::parse_instant(due_at).is_none() {
            return Err("提醒时间读不出来。".to_string());
        }
        let now = clock::now().stamp();
        let mut candidate = self.lock().data.clone();
        candidate.reminders.push(Reminder {
            id: format!("r_{}", uuid::Uuid::new_v4().simple()),
            text: text.to_string(),
            due_at: due_at.to_string(),
            done: false,
            created_at: now.clone(),
            updated_at: now,
        });
        candidate.reminders.sort_by(|a, b| a.due_at.cmp(&b.due_at));
        self.commit(candidate)
    }

    fn reminder_toggle(&self, id: &str, done: bool) -> Result<ToolView, String> {
        let now = clock::now().stamp();
        let mut candidate = self.lock().data.clone();
        let Some(reminder) = candidate.reminders.iter_mut().find(|item| item.id == id) else {
            return Err("找不到这条提醒。".to_string());
        };
        reminder.done = done;
        reminder.updated_at = now;
        self.commit(candidate)
    }

    fn reminder_remove(&self, id: &str) -> Result<ToolView, String> {
        let mut candidate = self.lock().data.clone();
        candidate.reminders.retain(|item| item.id != id);
        self.commit(candidate)
    }

    fn pomodoro_set(&self, work_minutes: i32, break_minutes: i32) -> Result<ToolView, String> {
        let mut candidate = self.lock().data.clone();
        candidate.pomodoro = Pomodoro {
            work_minutes,
            break_minutes,
        }
        .clamp();
        self.commit(candidate)
    }
}

fn view_of(data: &ToolData, read_only: &Option<String>) -> ToolView {
    ToolView {
        todos: data.todos.clone(),
        notes: data.notes.clone(),
        reminders: data.reminders.clone(),
        pomodoro: data.pomodoro.clone(),
        storage_error: read_only.clone(),
    }
}

#[tauri::command]
pub fn tools_state(state: tauri::State<'_, ToolState>) -> ToolView {
    state.view()
}

#[tauri::command]
pub fn todo_add(
    app: AppHandle,
    text: String,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.todo_add(&text)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn todo_toggle(
    app: AppHandle,
    id: String,
    done: bool,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.todo_toggle(&id, done)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn todo_remove(
    app: AppHandle,
    id: String,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.todo_remove(&id)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn tool_note_add(
    app: AppHandle,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.note_add()?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn tool_note_update(
    app: AppHandle,
    id: String,
    text: String,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.note_update(&id, &text)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn tool_note_remove(
    app: AppHandle,
    id: String,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.note_remove(&id)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn reminder_add(
    app: AppHandle,
    text: String,
    due_at: String,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.reminder_add(&text, &due_at)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn reminder_toggle(
    app: AppHandle,
    id: String,
    done: bool,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.reminder_toggle(&id, done)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn reminder_remove(
    app: AppHandle,
    id: String,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.reminder_remove(&id)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[tauri::command]
pub fn pomodoro_set(
    app: AppHandle,
    work_minutes: i32,
    break_minutes: i32,
    state: tauri::State<'_, ToolState>,
) -> Result<ToolView, String> {
    let view = state.pomodoro_set(work_minutes, break_minutes)?;
    let _ = app.emit("perch:tools", ());
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "perch-tools-shell-{}-{}-{tag}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn todo_add_toggle_and_remove_round_trip() {
        let dir = scratch("todo");
        let state = ToolState::load(dir.clone());
        let view = state.todo_add("  背 Unit 3  ").unwrap();
        assert_eq!(view.todos.len(), 1);
        assert_eq!(view.todos[0].text, "背 Unit 3");
        let id = view.todos[0].id.clone();
        let view = state.todo_toggle(&id, true).unwrap();
        assert!(view.todos[0].done);
        let view = state.todo_remove(&id).unwrap();
        assert!(view.todos.is_empty());
        let loaded = ToolStore::new(dir.clone()).load().unwrap();
        assert!(loaded.todos.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_todo_or_bad_reminder_time_is_refused() {
        let dir = scratch("bad");
        let state = ToolState::load(dir.clone());
        assert!(state.todo_add("   ").is_err());
        assert!(state.reminder_add("交作业", "明天").is_err());
        let view = state
            .reminder_add("交作业", "2026-12-05T21:00:00+08:00")
            .unwrap();
        assert_eq!(view.reminders.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pomodoro_settings_are_clamped() {
        let dir = scratch("pomodoro");
        let state = ToolState::load(dir.clone());
        let view = state.pomodoro_set(0, 999).unwrap();
        assert_eq!(view.pomodoro.work_minutes, 1);
        assert_eq!(view.pomodoro.break_minutes, 60);
        fs::remove_dir_all(&dir).unwrap();
    }
}

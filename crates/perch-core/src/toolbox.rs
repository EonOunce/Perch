//! 工具箱数据：待办、便签、提醒与番茄钟偏好（DESIGN §16）。
//!
//! `tools.json` 与 `plan.json` 同一套原子写、备份与版本检查；路径由宿主传进来。
//! 番茄钟的运行状态只在界面里，落盘的是时长偏好，避免重启后「还在跑」的假象。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::storage::{backup_stamp, io_err, write_atomically, StorageError};

pub const TOOLS_SCHEMA_VERSION: u32 = 1;
pub const TOOLS_BACKUP_KEEP: usize = 14;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolData {
    pub schema_version: u32,
    pub generated_at: Option<String>,
    pub todos: Vec<Todo>,
    pub notes: Vec<Note>,
    pub reminders: Vec<Reminder>,
    pub pomodoro: Pomodoro,
}

impl Default for ToolData {
    fn default() -> Self {
        ToolData::empty()
    }
}

impl ToolData {
    pub fn empty() -> Self {
        ToolData {
            schema_version: TOOLS_SCHEMA_VERSION,
            generated_at: None,
            todos: Vec::new(),
            notes: Vec::new(),
            reminders: Vec::new(),
            pomodoro: Pomodoro::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Todo {
    pub id: String,
    pub text: String,
    pub done: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl Default for Todo {
    fn default() -> Self {
        Todo {
            id: String::new(),
            text: String::new(),
            done: false,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Note {
    pub id: String,
    pub text: String,
    pub updated_at: String,
}

impl Default for Note {
    fn default() -> Self {
        Note {
            id: String::new(),
            text: String::new(),
            updated_at: String::new(),
        }
    }
}

/// 提醒时间用本地 ISO 字符串（`2026-12-05T21:30:00+08:00`）；是否到点由界面比较。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reminder {
    pub id: String,
    pub text: String,
    pub due_at: String,
    pub done: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl Default for Reminder {
    fn default() -> Self {
        Reminder {
            id: String::new(),
            text: String::new(),
            due_at: String::new(),
            done: false,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pomodoro {
    pub work_minutes: i32,
    pub break_minutes: i32,
}

impl Default for Pomodoro {
    fn default() -> Self {
        Pomodoro {
            work_minutes: 25,
            break_minutes: 5,
        }
    }
}

impl Pomodoro {
    pub fn clamp(self) -> Self {
        Pomodoro {
            work_minutes: self.work_minutes.clamp(1, 180),
            break_minutes: self.break_minutes.clamp(1, 60),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolStore {
    root: PathBuf,
}

impl ToolStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        ToolStore { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn tools_path(&self) -> PathBuf {
        self.root.join("tools.json")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn load(&self) -> Result<ToolData, StorageError> {
        read_tools(&self.tools_path())
    }

    pub fn save(
        &self,
        data: &ToolData,
        instant_ms: i64,
        offset_secs: i32,
    ) -> Result<(), StorageError> {
        let mut snapshot = data.clone();
        snapshot.schema_version = TOOLS_SCHEMA_VERSION;
        snapshot.pomodoro = snapshot.pomodoro.clamp();
        snapshot.generated_at = Some(crate::date_boundary::format_instant(
            instant_ms,
            offset_secs,
        ));
        let json = serde_json::to_string_pretty(&snapshot)
            .map(|text| format!("{text}\n"))
            .map_err(|err| StorageError::Io(format!("序列化工具箱失败: {err}")))?;

        let path = self.tools_path();
        self.backup(&path, instant_ms, offset_secs)?;
        write_atomically(&path, json.as_bytes())?;
        let _ = self.prune_backups();
        Ok(())
    }

    fn backup(&self, path: &Path, instant_ms: i64, offset_secs: i32) -> Result<(), StorageError> {
        if fs::metadata(path).is_err() {
            return Ok(());
        }
        let dir = self.backups_dir();
        fs::create_dir_all(&dir).map_err(|err| io_err("创建备份目录", &dir, err))?;
        let to = dir.join(format!(
            "tools-{}.json",
            backup_stamp(instant_ms, offset_secs)
        ));
        fs::copy(path, &to).map_err(|err| io_err("写入工具箱备份", &to, err))?;
        Ok(())
    }

    pub fn backup_files(&self) -> Result<Vec<PathBuf>, StorageError> {
        let dir = self.backups_dir();
        let mut files = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(files),
            Err(err) => return Err(io_err("列出工具箱备份", &dir, err)),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name.starts_with("tools-") && name.ends_with(".json") {
                files.push(path);
            }
        }
        files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        Ok(files)
    }

    pub fn prune_backups(&self) -> Result<usize, StorageError> {
        let files = self.backup_files()?;
        let mut removed = 0;
        for path in files.iter().skip(TOOLS_BACKUP_KEEP) {
            if fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

fn read_tools(path: &Path) -> Result<ToolData, StorageError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(StorageError::NotFound)
        }
        Err(err) => return Err(io_err("读取工具箱", path, err)),
    };
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| StorageError::Parse(format!("{path:?}: {err}")))?;
    let found = value
        .get("schemaVersion")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    if found > TOOLS_SCHEMA_VERSION as u64 {
        return Err(StorageError::SchemaTooNew { found });
    }
    serde_json::from_value(value).map_err(|err| StorageError::Parse(format!("{path:?}: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_000_000_000;
    const CST: i32 = 8 * 3600;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("perch-tools-{}-{}-{tag}", std::process::id(), NOW));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> ToolData {
        let mut data = ToolData::empty();
        data.todos.push(Todo {
            id: "t1".into(),
            text: "背 Unit 3".into(),
            done: false,
            created_at: "2026-12-05T20:00:00+08:00".into(),
            updated_at: "2026-12-05T20:00:00+08:00".into(),
        });
        data.reminders.push(Reminder {
            id: "r1".into(),
            text: "交作业".into(),
            due_at: "2026-12-05T21:00:00+08:00".into(),
            done: false,
            created_at: "2026-12-05T20:00:00+08:00".into(),
            updated_at: "2026-12-05T20:00:00+08:00".into(),
        });
        data
    }

    #[test]
    fn round_trip_keeps_toolbox_items() {
        let dir = scratch("roundtrip");
        let store = ToolStore::new(&dir);
        store.save(&sample(), NOW, CST).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.todos.len(), 1);
        assert_eq!(loaded.todos[0].text, "背 Unit 3");
        assert_eq!(loaded.reminders[0].due_at, "2026-12-05T21:00:00+08:00");
        assert_eq!(loaded.pomodoro, Pomodoro::default());
        assert_eq!(loaded.schema_version, TOOLS_SCHEMA_VERSION);
        assert!(loaded.generated_at.is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aborted_write_leaves_the_original_intact() {
        let dir = scratch("abort");
        let store = ToolStore::new(&dir);
        store.save(&sample(), NOW, CST).unwrap();
        let before = fs::read(store.tools_path()).unwrap();

        let _ = fs::remove_dir_all(store.backups_dir());
        fs::write(store.backups_dir(), "").unwrap();
        let err = store
            .save(&ToolData::empty(), NOW + 60_000, CST)
            .expect_err("备份失败时不该继续覆盖");
        assert!(matches!(err, StorageError::Io(_)));
        assert_eq!(fs::read(store.tools_path()).unwrap(), before);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = scratch("newer");
        let store = ToolStore::new(&dir);
        fs::write(store.tools_path(), r#"{"schemaVersion":2,"todos":[]}"#).unwrap();
        assert!(matches!(
            store.load(),
            Err(StorageError::SchemaTooNew { found: 2 })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn toolbox_backups_do_not_mix_with_plan_backups() {
        let dir = scratch("backups");
        let store = ToolStore::new(&dir);
        store.save(&sample(), NOW, CST).unwrap();
        store.save(&ToolData::empty(), NOW + 1_000, CST).unwrap();
        fs::create_dir_all(store.backups_dir()).unwrap();
        fs::write(
            store.backups_dir().join("plan-20261205-090000-000.json"),
            "{}",
        )
        .unwrap();
        let files = store.backup_files().unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("tools-"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pomodoro_is_clamped_when_saved() {
        let dir = scratch("clamp");
        let store = ToolStore::new(&dir);
        let mut data = ToolData::empty();
        data.pomodoro = Pomodoro {
            work_minutes: 0,
            break_minutes: 999,
        };
        store.save(&data, NOW, CST).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.pomodoro.work_minutes, 1);
        assert_eq!(loaded.pomodoro.break_minutes, 60);
        fs::remove_dir_all(&dir).unwrap();
    }
}

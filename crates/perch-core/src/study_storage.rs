//! `study.json` 的读写：与 `data.json` 同一套原子写、滚动备份与版本检查（DESIGN §3.1、§15.2）。
//!
//! 单独一个文件是 0.8.0 的明确取舍：安卓学习壳只认学习数据，不需要理解习惯、记录与心情。
//! 路径仍由宿主传进来，core 不猜 `%LOCALAPPDATA%`。

use std::fs;
use std::path::{Path, PathBuf};

use crate::storage::{backup_stamp, io_err, write_atomically, StorageError};
use crate::study::{StudyData, STUDY_SCHEMA_VERSION};

pub const STUDY_BACKUP_KEEP: usize = 14;

#[derive(Debug, Clone)]
pub struct StudyStore {
    root: PathBuf,
}

impl StudyStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        StudyStore { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn study_path(&self) -> PathBuf {
        self.root.join("study.json")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn load(&self) -> Result<StudyData, StorageError> {
        read_study(&self.study_path())
    }

    /// 先备份现有文件，再原子替换，最后只留最近 14 份 `study-*` 备份。
    pub fn save(
        &self,
        data: &StudyData,
        instant_ms: i64,
        offset_secs: i32,
    ) -> Result<(), StorageError> {
        let mut snapshot = data.clone();
        snapshot.schema_version = STUDY_SCHEMA_VERSION;
        snapshot.generated_at = Some(crate::date_boundary::format_instant(
            instant_ms,
            offset_secs,
        ));
        let json = serde_json::to_string_pretty(&snapshot)
            .map(|s| format!("{s}\n"))
            .map_err(|e| StorageError::Io(format!("序列化学习数据失败: {e}")))?;

        let path = self.study_path();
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
        fs::create_dir_all(&dir).map_err(|e| io_err("创建备份目录", &dir, e))?;
        let to = dir.join(format!(
            "study-{}.json",
            backup_stamp(instant_ms, offset_secs)
        ));
        fs::copy(path, &to).map_err(|e| io_err("写入学习备份", &to, e))?;
        Ok(())
    }

    /// 只列出 `study-*`；`data.json` 的备份与它各留各的，不互相挤占。
    pub fn backup_files(&self) -> Result<Vec<PathBuf>, StorageError> {
        let dir = self.backups_dir();
        let mut files = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(files),
            Err(e) => return Err(io_err("列出学习备份", &dir, e)),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with("study-") && name.ends_with(".json") {
                files.push(path);
            }
        }
        files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        Ok(files)
    }

    pub fn prune_backups(&self) -> Result<usize, StorageError> {
        let files = self.backup_files()?;
        let mut removed = 0;
        for path in files.iter().skip(STUDY_BACKUP_KEEP) {
            if fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

fn read_study(path: &Path) -> Result<StudyData, StorageError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(StorageError::NotFound),
        Err(e) => return Err(io_err("读取学习数据", path, e)),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| StorageError::Parse(format!("{path:?}: {e}")))?;
    let found = value
        .get("schemaVersion")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if found > STUDY_SCHEMA_VERSION as u64 {
        return Err(StorageError::SchemaTooNew { found });
    }
    serde_json::from_value(value).map_err(|e| StorageError::Parse(format!("{path:?}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::study::{Category, Session, SessionSource, SessionStatus};

    const NOW: i64 = 1_795_000_000_000;
    const CST: i32 = 8 * 3600;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("perch-study-{}-{}-{tag}", std::process::id(), NOW));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample(category: Category) -> StudyData {
        let mut data = StudyData::empty("pc-a");
        data.goal.minutes = 180;
        data.sessions.push(Session {
            id: "s1".into(),
            device_id: "pc-a".into(),
            app_key: "momo".into(),
            rule_id: None,
            category,
            local_date: "2026-12-04".into(),
            started_at: "2026-12-04T19:00:00+08:00".into(),
            ended_at: "2026-12-04T19:40:00+08:00".into(),
            source: SessionSource::Auto,
            status: SessionStatus::Counted,
            counted_minutes: None,
            flags: Vec::new(),
            end_reason: None,
            created_at: "2026-12-04T19:41:00+08:00".into(),
            updated_at: "2026-12-04T19:41:00+08:00".into(),
        });
        data
    }

    #[test]
    fn round_trip_keeps_study_fields() {
        let dir = scratch("roundtrip");
        let store = StudyStore::new(&dir);
        store.save(&sample(Category::Cards), NOW, CST).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].category, Category::Cards);
        assert_eq!(loaded.goal.minutes, 180);
        assert_eq!(loaded.schema_version, STUDY_SCHEMA_VERSION);
        assert!(loaded.generated_at.is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aborted_write_leaves_the_original_intact() {
        let dir = scratch("abort");
        let store = StudyStore::new(&dir);
        store.save(&sample(Category::Cards), NOW, CST).unwrap();
        let before = fs::read(store.study_path()).unwrap();

        let _ = fs::remove_dir_all(store.backups_dir());
        fs::write(store.backups_dir(), "").unwrap();
        let err = store
            .save(&sample(Category::Vocab), NOW + 60_000, CST)
            .expect_err("备份失败时不该继续覆盖");
        assert!(matches!(err, StorageError::Io(_)));
        assert_eq!(fs::read(store.study_path()).unwrap(), before);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = scratch("newer");
        let store = StudyStore::new(&dir);
        fs::write(store.study_path(), r#"{"schemaVersion":2,"sessions":[]}"#).unwrap();
        assert!(matches!(
            store.load(),
            Err(StorageError::SchemaTooNew { found: 2 })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn study_backups_do_not_mix_with_data_backups() {
        let dir = scratch("backups");
        let store = StudyStore::new(&dir);
        store.save(&sample(Category::Cards), NOW, CST).unwrap();
        store
            .save(&sample(Category::Vocab), NOW + 1_000, CST)
            .unwrap();
        fs::create_dir_all(store.backups_dir()).unwrap();
        fs::write(
            store.backups_dir().join("data-20261204-190000-000.json"),
            "{}",
        )
        .unwrap();
        let files = store.backup_files().unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("study-"));
        fs::remove_dir_all(&dir).unwrap();
    }
}

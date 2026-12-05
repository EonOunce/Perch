//! `plan.json` 的读写：原子替换、写前备份、版本检查。
//!
//! 计划是用户手写的内容，和习惯记录一样值得留几份退路；备份放在同一个
//! `backups/` 目录里，用 `plan-` 前缀与 `data-`、`study-` 分开。

use std::fs;
use std::path::{Path, PathBuf};

use crate::plan::{PlanData, PLAN_SCHEMA_VERSION};
use crate::storage::{backup_stamp, io_err, write_atomically, StorageError};

pub const PLAN_BACKUP_KEEP: usize = 14;

#[derive(Debug, Clone)]
pub struct PlanStore {
    root: PathBuf,
}

impl PlanStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        PlanStore { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn plan_path(&self) -> PathBuf {
        self.root.join("plan.json")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn load(&self) -> Result<PlanData, StorageError> {
        read_plan(&self.plan_path())
    }

    pub fn save(
        &self,
        data: &PlanData,
        instant_ms: i64,
        offset_secs: i32,
    ) -> Result<(), StorageError> {
        let mut snapshot = data.clone();
        snapshot.schema_version = PLAN_SCHEMA_VERSION;
        snapshot.generated_at = Some(crate::date_boundary::format_instant(
            instant_ms,
            offset_secs,
        ));
        let json = serde_json::to_string_pretty(&snapshot)
            .map(|text| format!("{text}\n"))
            .map_err(|err| StorageError::Io(format!("序列化计划失败: {err}")))?;

        let path = self.plan_path();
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
            "plan-{}.json",
            backup_stamp(instant_ms, offset_secs)
        ));
        fs::copy(path, &to).map_err(|err| io_err("写入计划备份", &to, err))?;
        Ok(())
    }

    pub fn backup_files(&self) -> Result<Vec<PathBuf>, StorageError> {
        let dir = self.backups_dir();
        let mut files = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(files),
            Err(err) => return Err(io_err("列出计划备份", &dir, err)),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name.starts_with("plan-") && name.ends_with(".json") {
                files.push(path);
            }
        }
        files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        Ok(files)
    }

    pub fn prune_backups(&self) -> Result<usize, StorageError> {
        let files = self.backup_files()?;
        let mut removed = 0;
        for path in files.iter().skip(PLAN_BACKUP_KEEP) {
            if fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

fn read_plan(path: &Path) -> Result<PlanData, StorageError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(StorageError::NotFound)
        }
        Err(err) => return Err(io_err("读取计划", path, err)),
    };
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| StorageError::Parse(format!("{path:?}: {err}")))?;
    let found = value
        .get("schemaVersion")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    if found > PLAN_SCHEMA_VERSION as u64 {
        return Err(StorageError::SchemaTooNew { found });
    }
    serde_json::from_value(value).map_err(|err| StorageError::Parse(format!("{path:?}: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::PlanBlock;

    const NOW: i64 = 1_796_000_000_000;
    const CST: i32 = 8 * 3600;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("perch-plan-{}-{}-{tag}", std::process::id(), NOW));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> PlanData {
        let mut data = PlanData::empty();
        data.blocks.push(
            PlanBlock::create(
                "p1",
                "2026-12-05",
                16 * 60,
                17 * 60,
                None,
                "背词",
                "2026-12-05T09:00:00+08:00",
            )
            .unwrap(),
        );
        data
    }

    #[test]
    fn round_trip_keeps_plan_blocks() {
        let dir = scratch("roundtrip");
        let store = PlanStore::new(&dir);
        store.save(&sample(), NOW, CST).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.blocks.len(), 1);
        assert_eq!(loaded.blocks[0].title, "背词");
        assert_eq!(loaded.blocks[0].start_minute, 16 * 60);
        assert_eq!(loaded.schema_version, PLAN_SCHEMA_VERSION);
        assert!(loaded.generated_at.is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aborted_write_leaves_the_original_intact() {
        let dir = scratch("abort");
        let store = PlanStore::new(&dir);
        store.save(&sample(), NOW, CST).unwrap();
        let before = fs::read(store.plan_path()).unwrap();

        let _ = fs::remove_dir_all(store.backups_dir());
        fs::write(store.backups_dir(), "").unwrap();
        let err = store
            .save(&PlanData::empty(), NOW + 60_000, CST)
            .expect_err("备份失败时不该继续覆盖");
        assert!(matches!(err, StorageError::Io(_)));
        assert_eq!(fs::read(store.plan_path()).unwrap(), before);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = scratch("newer");
        let store = PlanStore::new(&dir);
        fs::write(store.plan_path(), r#"{"schemaVersion":2,"blocks":[]}"#).unwrap();
        assert!(matches!(
            store.load(),
            Err(StorageError::SchemaTooNew { found: 2 })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plan_backups_do_not_mix_with_other_files() {
        let dir = scratch("backups");
        let store = PlanStore::new(&dir);
        store.save(&sample(), NOW, CST).unwrap();
        store.save(&PlanData::empty(), NOW + 1_000, CST).unwrap();
        fs::create_dir_all(store.backups_dir()).unwrap();
        fs::write(
            store.backups_dir().join("study-20261205-090000-000.json"),
            "{}",
        )
        .unwrap();
        let files = store.backup_files().unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("plan-"));
        fs::remove_dir_all(&dir).unwrap();
    }
}

//! `tags.json` 的读写：原子写、滚动备份与版本检查，和 `study.json` 同一套规矩。
//!
//! 标签是个人设置但属于数据：丢了要重配一遍，所以也留滚动备份；
//! 路径仍由宿主传进来，core 不猜 `%LOCALAPPDATA%`。

use std::fs;
use std::path::{Path, PathBuf};

use crate::storage::{backup_stamp, io_err, write_atomically, StorageError};
use crate::tags::{TagBook, TAGS_SCHEMA_VERSION};

pub const TAGS_BACKUP_KEEP: usize = 7;

#[derive(Debug, Clone)]
pub struct TagStore {
    root: PathBuf,
}

impl TagStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        TagStore { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn tags_path(&self) -> PathBuf {
        self.root.join("tags.json")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn load(&self) -> Result<TagBook, StorageError> {
        read_tags(&self.tags_path())
    }

    pub fn save(
        &self,
        book: &mut TagBook,
        instant_ms: i64,
        offset_secs: i32,
    ) -> Result<(), StorageError> {
        book.sanitize();
        let json = serde_json::to_string_pretty(book)
            .map(|s| format!("{s}\n"))
            .map_err(|e| StorageError::Io(format!("序列化活动标签失败: {e}")))?;
        let path = self.tags_path();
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
            "tags-{}.json",
            backup_stamp(instant_ms, offset_secs)
        ));
        fs::copy(path, &to).map_err(|e| io_err("写入标签备份", &to, e))?;
        Ok(())
    }

    pub fn backup_files(&self) -> Result<Vec<PathBuf>, StorageError> {
        let dir = self.backups_dir();
        let mut files = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(files),
            Err(e) => return Err(io_err("列出标签备份", &dir, e)),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with("tags-") && name.ends_with(".json") {
                files.push(path);
            }
        }
        files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        Ok(files)
    }

    pub fn prune_backups(&self) -> Result<usize, StorageError> {
        let files = self.backup_files()?;
        let mut removed = 0;
        for path in files.iter().skip(TAGS_BACKUP_KEEP) {
            if fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

fn read_tags(path: &Path) -> Result<TagBook, StorageError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(StorageError::NotFound),
        Err(e) => return Err(io_err("读取活动标签", path, e)),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| StorageError::Parse(format!("{path:?}: {e}")))?;
    let found = value
        .get("schemaVersion")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if found > TAGS_SCHEMA_VERSION as u64 {
        return Err(StorageError::SchemaTooNew { found });
    }
    serde_json::from_value(value).map_err(|e| StorageError::Parse(format!("{path:?}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::{Tag, TagGroup};

    const NOW: i64 = 1_795_000_000_000;
    const CST: i32 = 8 * 3600;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("perch-tags-{}-{}-{tag}", std::process::id(), NOW));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> TagBook {
        TagBook {
            schema_version: TAGS_SCHEMA_VERSION,
            groups: vec![TagGroup {
                id: "g1".into(),
                name: "学习".into(),
            }],
            tags: vec![Tag {
                id: "t1".into(),
                group_id: "g1".into(),
                name: "英语".into(),
                color: "#6F8465".into(),
                apps: vec!["momo".into()],
            }],
        }
    }

    #[test]
    fn round_trip_keeps_tags() {
        let dir = scratch("roundtrip");
        let store = TagStore::new(&dir);
        let mut book = sample();
        store.save(&mut book, NOW, CST).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.tags.len(), 1);
        assert_eq!(loaded.tags[0].apps, vec!["momo"]);
        assert_eq!(loaded.groups[0].name, "学习");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aborted_write_keeps_the_old_file() {
        let dir = scratch("abort");
        let store = TagStore::new(&dir);
        let mut book = sample();
        store.save(&mut book, NOW, CST).unwrap();
        let before = fs::read(store.tags_path()).unwrap();

        let _ = fs::remove_dir_all(store.backups_dir());
        fs::write(store.backups_dir(), "").unwrap();
        let mut next = sample();
        next.tags[0].name = "改坏".into();
        assert!(store.save(&mut next, NOW + 1_000, CST).is_err());
        assert_eq!(fs::read(store.tags_path()).unwrap(), before);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = scratch("newer");
        let store = TagStore::new(&dir);
        fs::write(store.tags_path(), r#"{"schemaVersion":2,"tags":[]}"#).unwrap();
        assert!(matches!(
            store.load(),
            Err(StorageError::SchemaTooNew { found: 2 })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }
}

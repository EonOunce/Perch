//! 本机 SQLite 主存储（DESIGN §16.6）。
//!
//! 现有业务代码仍然围绕 JSON 文档读写；这一层把它们镜像进 `perch.db`：
//! 启动时以 SQLite 里的文档为准复原 JSON，写入后再把新内容写回 SQLite。
//! WebDAV 仍只同步明文 JSON 快照，`.db` 不出本机。
//!
//! 选择文档表而不是一上来就拆 80 张表：`perch-core` 的合并、日界与统计都建立在
//! 整份 JSON 上，先保住唯一口径；等页面需要按天/按应用聚合时，再在 SQLite 里
//! 加派生表，不把口径复制到 SQL。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

use crate::probe_log;

pub const DB_FILE: &str = "perch.db";
/// 参与镜像的文档。顺序就是迁移与复原的顺序，先设置、后数据。
const DOCS: [&str; 8] = [
    "settings.json",
    "data.json",
    "study.json",
    "study-local.json",
    "plan.json",
    "tools.json",
    "apps-local.json",
    "sync-state.json",
];

static DB: OnceLock<Db> = OnceLock::new();

pub struct Db {
    root: PathBuf,
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open_at(root: &Path) -> Result<Db, String> {
        fs::create_dir_all(root).map_err(|err| format!("创建数据目录失败：{err}"))?;
        let fresh = !root.join(DB_FILE).exists();
        let path = root.join(DB_FILE);
        let conn = Connection::open(&path)
            .map_err(|err| format!("打开 {} 失败：{err}", path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS documents (
               name TEXT PRIMARY KEY,
               body TEXT NOT NULL,
               updated_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS meta (
               key TEXT PRIMARY KEY,
               value TEXT NOT NULL
             );
             INSERT INTO meta (key, value) VALUES ('schemaVersion', '1')
               ON CONFLICT(key) DO NOTHING;",
        )
        .map_err(|err| format!("初始化 SQLite 失败：{err}"))?;
        let db = Db {
            root: root.to_path_buf(),
            conn: Mutex::new(conn),
        };
        db.hydrate(fresh)?;
        Ok(db)
    }

    fn hydrate(&self, fresh: bool) -> Result<(), String> {
        if fresh {
            backup_legacy(self.root.as_path());
        }
        for name in DOCS {
            if let Err(err) = self.hydrate_doc(name) {
                probe_log::note(format!("[db] {name} 复原失败：{err}"));
            }
        }
        Ok(())
    }

    /// DB 有就复原文件；文件更新（崩溃在「文件已写、DB 未写」之间）就收进 DB；
    /// DB 没有而文件在，就是第一次迁移。
    fn hydrate_doc(&self, name: &str) -> Result<(), String> {
        let path = self.root.join(name);
        let db_row: Option<(String, i64)> = {
            let conn = self
                .conn
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            conn.query_row(
                "SELECT body, updated_ms FROM documents WHERE name = ?1",
                params![name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|err| err.to_string())?
        };
        let file = fs::read_to_string(&path);
        let file_ms = modified_ms(&path);

        match (db_row, file) {
            (None, Ok(body)) => self.upsert(name, &body, file_ms.unwrap_or_else(now_ms)),
            (None, Err(_)) => Ok(()),
            (Some((body, _)), Err(_)) => write_file(&path, &body),
            (Some((db_body, db_ms)), Ok(file_body)) => {
                if file_body == db_body {
                    // 同一份内容：把文件时间跟上，避免下次误判成外部改动。
                    if file_ms.unwrap_or(0) > db_ms {
                        self.upsert(name, &file_body, file_ms.unwrap_or(db_ms))?;
                    }
                    Ok(())
                } else if file_ms.unwrap_or(0) > db_ms + 2_000 {
                    self.upsert(name, &file_body, file_ms.unwrap_or_else(now_ms))
                } else {
                    write_file(&path, &db_body)
                }
            }
        }
    }

    fn upsert(&self, name: &str, body: &str, updated_ms: i64) -> Result<(), String> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        conn.execute(
            "INSERT INTO documents (name, body, updated_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET body = excluded.body, updated_ms = excluded.updated_ms",
            params![name, body, updated_ms],
        )
        .map(|_| ())
        .map_err(|err| err.to_string())
    }

    /// 文件写成功后调用：把当前快照收进 SQLite。失败只记日志，文件仍是可恢复的那份。
    pub fn mirror(&self, name: &str) -> Result<(), String> {
        let path = self.root.join(name);
        match fs::read_to_string(&path) {
            Ok(body) => self.upsert(name, &body, now_ms()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let conn = self
                    .conn
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let _ = conn.execute("DELETE FROM documents WHERE name = ?1", params![name]);
                Ok(())
            }
            Err(err) => Err(format!("读 {} 失败：{err}", path.display())),
        }
    }

    #[cfg(test)]
    fn read(&self, name: &str) -> Option<String> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        conn.query_row(
            "SELECT body FROM documents WHERE name = ?1",
            params![name],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }
}

/// 启动时调用一次；失败就继续用 JSON 文件，不让数据库问题拦住应用。
pub fn init(root: &Path) {
    match Db::open_at(root) {
        Ok(db) => {
            if DB.set(db).is_err() {
                probe_log::note("[db] SQLite 已经初始化过，跳过");
            } else {
                probe_log::note(format!("[db] 已打开 {}", root.join(DB_FILE).display()));
            }
        }
        Err(err) => probe_log::note(format!("[db] 打不开数据库，退回 JSON：{err}")),
    }
}

pub fn mirror_at(root: &Path, name: &str) {
    let Some(db) = DB.get() else {
        probe_log::note(format!("[db] 未初始化，跳过 {name} 镜像"));
        return;
    };
    if db.root != root {
        return;
    }
    if let Err(err) = db.mirror(name) {
        probe_log::note(format!("[db] 镜像 {name} 失败：{err}"));
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn modified_ms(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
}

fn write_file(path: &Path, body: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.db-tmp");
    fs::write(&tmp, body).map_err(|err| format!("写 {} 失败：{err}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("替换 {} 失败：{err}", path.display())
    })
}

/// 第一次建库前把旧 JSON 原样留在 `backups/pre-sqlite/`，迁移失败也能人工找回。
fn backup_legacy(root: &Path) {
    let dir = root.join("backups").join("pre-sqlite");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    for name in DOCS {
        let from = root.join(name);
        if from.exists() {
            let _ = fs::copy(&from, dir.join(name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("perch-db-{}-{tag}-{stamp}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn migrates_existing_json_into_sqlite() {
        let dir = temp_dir("migrate");
        fs::write(dir.join("data.json"), r#"{"schemaVersion":1}"#).unwrap();
        let db = Db::open_at(&dir).unwrap();
        assert_eq!(
            db.read("data.json").as_deref(),
            Some(r#"{"schemaVersion":1}"#)
        );
        assert!(dir.join("backups/pre-sqlite/data.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restores_a_missing_json_file_from_sqlite() {
        let dir = temp_dir("restore-file");
        fs::write(dir.join("study.json"), r#"{"schemaVersion":1}"#).unwrap();
        let _ = Db::open_at(&dir).unwrap();
        fs::remove_file(dir.join("study.json")).unwrap();
        let _ = Db::open_at(&dir).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("study.json")).unwrap(),
            r#"{"schemaVersion":1}"#
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_a_newer_file_when_the_database_is_stale() {
        let dir = temp_dir("newer-file");
        fs::create_dir_all(&dir).unwrap();
        let db = Db::open_at(&dir).unwrap();
        db.upsert("plan.json", r#"{"old":true}"#, 0).unwrap();
        fs::write(dir.join("plan.json"), r#"{"new":true}"#).unwrap();
        let _ = Db::open_at(&dir).unwrap();
        assert_eq!(db.read("plan.json").as_deref(), Some(r#"{"new":true}"#));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mirror_reads_the_file_after_a_write() {
        let dir = temp_dir("mirror");
        let db = Db::open_at(&dir).unwrap();
        fs::write(dir.join("apps-local.json"), r#"{"apps":[]}"#).unwrap();
        db.mirror("apps-local.json").unwrap();
        assert_eq!(
            db.read("apps-local.json").as_deref(),
            Some(r#"{"apps":[]}"#)
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

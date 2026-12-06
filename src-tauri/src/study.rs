//! 学习计时的 Windows 采集端（DESIGN §15.4）。
//!
//! 口径（分类、04:00 拆分、并集、复核、合并）全在 `perch_core::study`；这一层只做系统相关的事：
//! 每 5 秒问一次前台窗口与最后输入时间、把连续采样并成 session、原子写 `study.json`，
//! 以及在本机留一份未完成片段的检查点（`study-local.json`），崩溃或重启后能补上。
//!
//! 隐私（§15.9）：只在内存里比较标题；落盘前丢掉标题，只留规范化进程名、类别与起止时刻。
//! 日志只写计数与失败原因。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use perch_core::date_boundary::{
    date_range, format_instant, local_date, parse_date, parse_instant, DAY_START_HOUR,
};
use perch_core::study::{
    classify, day_summary, merge as merge_study, overlapping_ids, range_summary_with, review_dates,
    review_need, session_minutes, split_at_boundary, AppMinutes, Category, DayReview, EndReason,
    Goal, MatchKind, RangeSummary, ReviewResolution, Rule, Session, SessionFlag, SessionSource,
    SessionStatus, StudyData, LONG_SESSION_MS, SESSION_GAP_MS,
};
use perch_core::{Now, StorageError, StudyStore};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::clock;
use crate::probe_log;
use crate::store::{Settings, SharedPrefs};

const LOCAL_FILE: &str = "study-local.json";
/// 空闲判定的默认值；设置里可改（§16 追踪设置 · 离开判定）。
#[cfg(test)]
const DEFAULT_IDLE_STOP_MS: u64 = 5 * 60_000;
/// 未完成片段每 30 秒落一次检查点；崩溃最多丢半分钟。
const CHECKPOINT_MS: i64 = 30_000;
/// 两次采样隔这么久，说明电脑睡过/合过盖；不把这段空白补进会话。
const SLEEP_GAP_MS: i64 = 2 * 60_000;
/// 单段最多记 8 小时，到点自动切成两段；这是防跑飞，不是目标。
const MAX_SESSION_MS: i64 = 8 * 3_600_000;
/// 手动计时超过这个长度就标 `unclosed`，次日复核会问算到几点（§15.6）。
const MANUAL_STALE_MS: i64 = 12 * 3_600_000;
/// 手动/纸质会话不是某个应用，`app_key` 用这个占位；它不该出现在「待归类」里。
const MANUAL_APP_KEY: &str = "manual";

// ── 系统采样 ────────────────────────────────────────────────────────────────

static OWN_APP_KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// 栖迟自己的进程名。盯着卡片看不算学习，也不该出现在「待归类」里。
fn own_app_key() -> &'static str {
    OWN_APP_KEY.get_or_init(|| {
        std::env::current_exe()
            .map(|path| perch_core::study::normalize_app_key(&path.to_string_lossy()))
            .unwrap_or_default()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreground {
    /// 已规范化的进程名（小写、去 `.exe`、去路径）。
    pub app_key: String,
    /// 完整可执行文件路径，只用于取图标与版本信息，不进 session。
    pub exe_path: Option<String>,
    /// 只在内存里用于标题规则；落盘前丢弃。
    pub title: Option<String>,
}

/// 当前前台窗口的进程名与标题。取不到（锁屏、系统界面）返回 `None`。
pub fn foreground() -> Option<Foreground> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return None;
    }

    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&path[..len as usize]);
    let app_key = perch_core::study::normalize_app_key(&full);
    if app_key.is_empty() || app_key == own_app_key() {
        return None;
    }

    let mut title_buf = [0u16; 512];
    let title_len = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32) };
    let title = if title_len > 0 {
        Some(String::from_utf16_lossy(&title_buf[..title_len as usize]))
    } else {
        None
    };

    Some(Foreground {
        app_key,
        exe_path: Some(full),
        title,
    })
}

/// 距离最后一次键盘/鼠标输入的毫秒数。取不到按 0（当作正在使用）。
pub fn idle_ms() -> u64 {
    use windows_sys::Win32::System::SystemInformation::GetTickCount64;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return 0;
    }
    // dwTime 是 32 位 tick count；取低 32 位相减，49.7 天回绕也不会算成天文数字。
    let now = unsafe { GetTickCount64() } as u32;
    u64::from(now.wrapping_sub(info.dwTime))
}

/// 是否锁屏或停在安全桌面（UAC、Ctrl+Alt+Del）。
///
/// `OpenInputDesktop` 在普通桌面上能拿到句柄，锁屏时会被拒绝；这比等
/// `WM_WTSSESSION_CHANGE` 少一个隐藏窗口，也覆盖了 UAC 桌面。
pub fn is_locked() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, DESKTOP_SWITCHDESKTOP,
    };

    let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP) };
    if desktop.is_null() {
        return true;
    }
    unsafe { CloseDesktop(desktop) };
    false
}

// ── 本机检查点 ──────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LocalState {
    auto: Option<OpenAuto>,
    manual: Option<OpenManual>,
    /// 最后一次采集到的时刻；恢复未完成片段时用它当结束点。
    last_sample_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenAuto {
    app_key: String,
    rule_id: Option<String>,
    category: Category,
    started_ms: i64,
    last_seen_ms: i64,
    unknown: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenManual {
    started_ms: i64,
    category: Category,
    source: SessionSource,
}

fn read_local(root: &Path) -> LocalState {
    fs::read_to_string(root.join(LOCAL_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_local(root: &Path, local: &LocalState) -> Result<(), String> {
    let json = serde_json::to_string_pretty(local)
        .map_err(|err| format!("写不出 study-local.json: {err}"))?;
    fs::create_dir_all(root).map_err(|err| format!("创建 {} 失败: {err}", root.display()))?;
    let path = root.join(LOCAL_FILE);
    let tmp = root.join(format!("{LOCAL_FILE}.tmp"));
    fs::write(&tmp, json).map_err(|err| format!("写 {} 失败: {err}", tmp.display()))?;
    fs::rename(&tmp, &path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("替换 {} 失败: {err}", path.display())
    })?;
    crate::db::mirror_at(root, LOCAL_FILE);
    Ok(())
}

// ── 运行时 ──────────────────────────────────────────────────────────────────

pub struct StudyState {
    inner: Mutex<Runtime>,
}

struct Runtime {
    root: PathBuf,
    store: StudyStore,
    data: StudyData,
    device_id: String,
    /// 文件坏了或版本更新过：照旧展示，但一个字节都不写。
    read_only: Option<String>,
    local: LocalState,
    last_checkpoint_ms: i64,
    /// 最后一次「有人在」的时刻：键鼠输入，或系统有声音在放。
    last_presence_ms: i64,
}

impl StudyState {
    /// 打开（或首次创建）学习数据。首次启动不写 `study.json`。
    pub fn load(root: PathBuf, device_id: impl Into<String>) -> StudyState {
        let device_id = device_id.into();
        let store = StudyStore::new(root.clone());
        let (mut data, read_only) = match store.load() {
            Ok(data) => (data, None),
            Err(StorageError::NotFound) => (StudyData::empty(&device_id), None),
            Err(err) => (StudyData::empty(&device_id), Some(err.user_message())),
        };
        data.device_id = device_id.clone();
        let local = read_local(&root);
        let mut rt = Runtime {
            root: root.clone(),
            store: store.clone(),
            data,
            device_id,
            read_only,
            local,
            last_checkpoint_ms: 0,
            last_presence_ms: 0,
        };
        // 崩溃前还没关掉的片段补进数据；只读时不动任何文件。
        if rt.read_only.is_none() {
            let now = clock::now();
            let mut changed = rt.local.auto.take().is_some_and(|open| {
                let flags = if open.unknown {
                    vec![SessionFlag::UnknownApp]
                } else {
                    Vec::new()
                };
                rt.push_segments(
                    &open.app_key,
                    open.rule_id.as_deref(),
                    open.category,
                    SessionSource::Auto,
                    open.started_ms,
                    open.last_seen_ms.max(open.started_ms),
                    &flags,
                    None,
                    &now,
                )
            });
            if let Some(open) = rt.local.manual.clone() {
                let started = local_date(open.started_ms, now.offset_secs, DAY_START_HOUR);
                if started < now.date() {
                    rt.local.manual = None;
                    let end = rt.local.last_sample_ms.max(open.started_ms);
                    changed |= rt.push_segments(
                        MANUAL_APP_KEY,
                        None,
                        open.category,
                        open.source,
                        open.started_ms,
                        end,
                        &[SessionFlag::Unclosed],
                        None,
                        &now,
                    );
                }
            }
            if changed {
                rt.persist(&now);
            }
            let _ = write_local(&root, &rt.local);
        }
        StudyState {
            inner: Mutex::new(rt),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Runtime> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 采集一拍。返回数据是否变了（界面据此刷新）。
    fn tick(&self, audio_enabled: bool, idle_stop_ms: u64) -> bool {
        let now = clock::now();
        let fg = foreground();
        if let Some(fg) = &fg {
            crate::apps::observe(&fg.app_key, fg.exe_path.as_deref());
        }
        let idle = idle_ms();
        let audio = audio_enabled && crate::audio::output_active();
        self.advance_full_with(now, fg, idle, audio, is_locked(), idle_stop_ms)
    }

    /// 采集一拍的可测试版本：前台样本、空闲时长与在座信号都由调用方给。
    /// 真实采集每 5 秒一拍，这里也把上一拍当成 5 秒前，只有 `advance_full_with` 才模拟睡眠空档。
    #[cfg(test)]
    fn advance(&self, now: Now, fg: Option<Foreground>, idle: u64) -> bool {
        self.lock().local.last_sample_ms = now.instant_ms - 5_000;
        self.advance_full_with(now, fg, idle, false, false, DEFAULT_IDLE_STOP_MS)
    }

    #[cfg(test)]
    fn advance_full(
        &self,
        now: Now,
        fg: Option<Foreground>,
        idle: u64,
        audio: bool,
        locked: bool,
    ) -> bool {
        self.advance_full_with(now, fg, idle, audio, locked, DEFAULT_IDLE_STOP_MS)
    }

    fn advance_full_with(
        &self,
        now: Now,
        fg: Option<Foreground>,
        idle: u64,
        audio: bool,
        locked: bool,
        idle_stop_ms: u64,
    ) -> bool {
        let mut rt = self.lock();
        if rt.read_only.is_some() {
            return false;
        }
        let last_sample = rt.local.last_sample_ms;
        let slept = last_sample > 0 && now.instant_ms - last_sample > SLEEP_GAP_MS;
        rt.local.last_sample_ms = rt.local.last_sample_ms.max(now.instant_ms);

        let input_ms = now.instant_ms - idle as i64;
        if rt.last_presence_ms == 0 {
            rt.last_presence_ms = input_ms;
        }
        // 有声音在放就当「人在」；声音停了以后从最后一次声音或最后一次输入里取较晚的。
        rt.last_presence_ms =
            rt.last_presence_ms
                .max(if audio { now.instant_ms } else { input_ms });

        let mut changed = false;
        if slept {
            changed |= rt.close_auto(last_sample, &now, EndReason::Sleep);
        }
        if locked {
            changed |= rt.close_auto(input_ms.min(now.instant_ms), &now, EndReason::Lock);
            rt.checkpoint(now.instant_ms, false);
            return changed;
        }
        if now.instant_ms - rt.last_presence_ms >= idle_stop_ms as i64 {
            // 结束点取最后一次在座；如果它早于片段开头，片段自然归零被丢掉。
            let last_presence = rt.last_presence_ms;
            changed |= rt.close_auto(last_presence, &now, EndReason::Idle);
            rt.checkpoint(now.instant_ms, false);
            return changed;
        }

        let Some(fg) = fg else {
            changed |= rt.close_auto(now.instant_ms, &now, EndReason::AppSwitch);
            rt.checkpoint(now.instant_ms, false);
            return changed;
        };

        let hit = classify(&fg.app_key, fg.title.as_deref(), &rt.data.rules);
        let (category, rule_id, unknown) = match &hit {
            Some(hit) if hit.category == Category::Ignore => {
                changed |= rt.close_auto(now.instant_ms, &now, EndReason::AppSwitch);
                rt.checkpoint(now.instant_ms, false);
                return changed;
            }
            Some(hit) => (hit.category, Some(hit.rule_id.clone()), false),
            // 没有规则也留痕（§15.2 的 `unknownApp`），但不计入目标；归类后只影响之后。
            None => (Category::Other, None, true),
        };

        let continues = rt.local.auto.as_ref().is_some_and(|open| {
            open.app_key == fg.app_key && open.rule_id == rule_id && open.category == category
        });
        if continues {
            if let Some(open) = rt.local.auto.as_mut() {
                open.last_seen_ms = now.instant_ms;
            }
        } else {
            changed |= rt.close_auto(now.instant_ms, &now, EndReason::AppSwitch);
            rt.local.auto = Some(OpenAuto {
                app_key: fg.app_key.clone(),
                rule_id: rule_id.clone(),
                category,
                started_ms: now.instant_ms,
                last_seen_ms: now.instant_ms,
                unknown,
            });
        }

        // 到了 8 小时就把这一段封口，再在同一时刻续一条；时间不丢，只防止一段无限长。
        let cap_due = rt
            .local
            .auto
            .as_ref()
            .is_some_and(|open| now.instant_ms - open.started_ms >= MAX_SESSION_MS);
        if cap_due {
            let cap_at = rt
                .local
                .auto
                .as_ref()
                .map_or(now.instant_ms, |open| open.started_ms + MAX_SESSION_MS);
            changed |= rt.close_auto(cap_at, &now, EndReason::Cap);
            // 只有封口成功（自动片段已被取走）才续；写盘失败时保留原片段，下一拍再试。
            if rt.local.auto.is_none() {
                rt.local.auto = Some(OpenAuto {
                    app_key: fg.app_key,
                    rule_id,
                    category,
                    started_ms: now.instant_ms,
                    last_seen_ms: now.instant_ms,
                    unknown,
                });
            }
        }

        rt.checkpoint(now.instant_ms, false);
        changed
    }

    /// 退出前补记：结束自动片段，手动计时留着（同一台机器重启后继续，§15.7）。
    pub fn flush_for_exit(&self) {
        let now = clock::now();
        let mut rt = self.lock();
        if rt.read_only.is_some() {
            return;
        }
        rt.close_auto(now.instant_ms, &now, EndReason::Quit);
        rt.checkpoint(now.instant_ms, true);
    }

    /// 同步用：拿一份当前快照。网络往返期间采集线程还会继续写，落回时再合并一次。
    pub fn snapshot(&self) -> StudyData {
        self.lock().data.clone()
    }

    pub fn read_only_reason(&self) -> Option<String> {
        self.lock().read_only.clone()
    }

    /// 把远端快照并进来。先与「现在」的内存数据再合并一次，避免覆盖同步期间刚记下的会话。
    pub fn apply_merged(&self, remote: &StudyData) -> Result<bool, String> {
        let mut rt = self.lock();
        if let Some(reason) = &rt.read_only {
            return Err(reason.clone());
        }
        let merged = merge_study(&rt.data, remote);
        let changed = merged != rt.data;
        rt.data = StudyData {
            device_id: rt.device_id.clone(),
            ..merged
        };
        if changed {
            let now = clock::now();
            rt.persist(&now);
        }
        Ok(changed)
    }

    fn view(&self, prefs: Option<&Settings>) -> StudyView {
        let now = clock::now();
        let rt = self.lock();
        rt.view(&now, prefs)
    }

    /// 当前进行中的会话；没有就 `None`。只读内存，不写盘。
    fn live(&self) -> Option<LiveView> {
        let now = clock::now();
        let rt = self.lock();
        rt.live_view(&now)
    }

    /// 应用台账用：`(app_key, 今天, 最近 N 天)`，含正在进行的自动会话。
    pub(crate) fn app_totals(&self, days: i64) -> Vec<(String, i64, i64)> {
        self.lock().app_totals(days)
    }

    /// 应用台账用：进程级规则的类别。
    pub(crate) fn app_categories(&self) -> BTreeMap<String, String> {
        self.lock().app_categories()
    }

    /// 只读借用会话数据（计划册算实际进度用），不克隆整个 `StudyData`。
    pub(crate) fn with_data<R>(&self, f: impl FnOnce(&StudyData) -> R) -> R {
        f(&self.lock().data)
    }

    /// 日/周/月/年概览；最多一年，只读。`devices` 为空表示全部设备。
    /// 隐藏应用不进入统计；标签中环与专注卡片也在这里一并算好，界面只负责画。
    pub(crate) fn overview(
        &self,
        from: &str,
        to: &str,
        devices: Option<&[String]>,
        hidden: Option<&BTreeSet<String>>,
        focus: &BTreeSet<String>,
        day_start_hour: u32,
        tags: &crate::tags::TagState,
    ) -> Result<OverviewView, String> {
        let dates = date_range(from, to).ok_or_else(|| "起止日期读不出来。".to_string())?;
        if dates.len() > 366 {
            return Err("一次最多看一年。".to_string());
        }
        let now = clock::now();
        let filter = devices
            .filter(|ids| !ids.is_empty())
            .map(|ids| ids.iter().cloned().collect::<BTreeSet<_>>());
        let rt = self.lock();
        let summary =
            range_summary_with(&rt.data, from, to, now.offset_secs, filter.as_ref(), hidden);
        let (tag_rows, untagged) = tags.tag_minutes(&summary.apps);
        let focus_apps: Vec<AppMinutes> = summary
            .apps
            .iter()
            .filter(|app| focus.contains(&app.app_key))
            .cloned()
            .collect();
        Ok(OverviewView {
            today: now.date(),
            goal_minutes: rt.data.goal.minutes,
            summary,
            tags: tag_rows,
            untagged_minutes: untagged,
            focus: FocusView {
                minutes: focus_apps.iter().map(|app| app.minutes).sum(),
                apps: focus_apps,
            },
            day_start_hour,
            storage_error: rt.read_only.clone(),
        })
    }

    /// 概览设备筛选用的设备清单：本机总在第一位，其余按 id 排序。
    pub(crate) fn device_ids(&self) -> Vec<String> {
        let rt = self.lock();
        let mut ids: BTreeSet<String> = rt
            .data
            .sessions
            .iter()
            .map(|s| s.device_id.clone())
            .collect();
        ids.insert(rt.device_id.clone());
        let mut list: Vec<String> = ids.into_iter().collect();
        if let Some(index) = list.iter().position(|id| *id == rt.device_id) {
            let local = list.remove(index);
            list.insert(0, local);
        }
        list
    }

    fn toggle_manual(
        &self,
        source: SessionSource,
        category: Option<Category>,
        prefs: &SharedPrefs,
    ) -> Result<StudyView, String> {
        let now = clock::now();
        let mut rt = self.lock();
        if rt.read_only.is_some() {
            return Err(rt.read_only.clone().unwrap_or_default());
        }
        if rt.local.manual.is_some() {
            rt.close_manual(&now);
        } else {
            let category = category.unwrap_or_else(|| {
                prefs
                    .with(|prefs| {
                        Ok(parse_manual_category(
                            &prefs.settings().study_manual_category,
                        ))
                    })
                    .unwrap_or(Category::OtherEnglish)
            });
            rt.start_manual(now.instant_ms, category, source);
            let _ = prefs.with(|prefs| {
                prefs.update(|settings| {
                    settings.study_manual_category = category.as_str().to_string();
                })
            });
        }
        let settings = prefs.with(|prefs| Ok(prefs.settings().clone()))?;
        Ok(rt.view(&now, Some(&settings)))
    }

    fn upsert_rule(&self, rule: Rule, prefs: Option<&Settings>) -> Result<StudyView, String> {
        let now = clock::now();
        let mut rt = self.lock();
        let mut candidate = rt.data.clone();
        match candidate.rules.iter_mut().find(|r| r.id == rule.id) {
            Some(existing) => {
                let mut next = rule;
                next.deleted_at = None;
                *existing = next;
            }
            None => candidate.rules.push(rule),
        }
        rt.commit(candidate, &now)?;
        Ok(rt.view(&now, prefs))
    }

    /// 一次给多个应用归类（台账里的批量操作）。每个应用一条进程规则，
    /// 已存在的就地改类别，不重复插入。
    fn assign_apps(
        &self,
        items: Vec<(String, String)>,
        category: Category,
        prefs: Option<&Settings>,
    ) -> Result<StudyView, String> {
        let now = clock::now();
        let mut rt = self.lock();
        let mut candidate = rt.data.clone();
        for (app_key, label) in items {
            if app_key.is_empty() {
                continue;
            }
            let id = perch_core::study::rule_id(MatchKind::Process, &app_key);
            match candidate.rules.iter_mut().find(|r| r.id == id) {
                Some(existing) => {
                    existing.category = category;
                    existing.deleted_at = None;
                    if !label.is_empty() {
                        existing.label = label;
                    }
                    existing.updated_at = now.stamp();
                }
                None => candidate.rules.push(Rule::new(
                    MatchKind::Process,
                    &app_key,
                    category,
                    label,
                    now.stamp(),
                    rt.device_id.clone(),
                )),
            }
        }
        rt.commit(candidate, &now)?;
        Ok(rt.view(&now, prefs))
    }

    fn remove_rule(&self, id: &str, prefs: Option<&Settings>) -> Result<StudyView, String> {
        let now = clock::now();
        let mut rt = self.lock();
        let mut candidate = rt.data.clone();
        let Some(rule) = candidate.rules.iter_mut().find(|r| r.id == id) else {
            return Ok(rt.view(&now, prefs));
        };
        rule.deleted_at = Some(now.stamp());
        rule.updated_at = now.stamp();
        rt.commit(candidate, &now)?;
        Ok(rt.view(&now, prefs))
    }

    fn set_goal(&self, minutes: i32, prefs: Option<&Settings>) -> Result<StudyView, String> {
        let now = clock::now();
        let mut rt = self.lock();
        let mut candidate = rt.data.clone();
        candidate.goal = Goal {
            minutes: minutes.max(0),
            updated_at: now.stamp(),
            updated_by: rt.device_id.clone(),
        };
        rt.commit(candidate, &now)?;
        Ok(rt.view(&now, prefs))
    }

    fn update_session(
        &self,
        edit: SessionChange,
        prefs: Option<&Settings>,
    ) -> Result<StudyView, String> {
        let now = clock::now();
        let mut rt = self.lock();
        let mut candidate = rt.data.clone();
        let Some(session) = candidate.sessions.iter_mut().find(|s| s.id == edit.id) else {
            return Err("找不到这条学习记录。".to_string());
        };
        if let Some(category) = edit.category {
            if category == Category::Ignore {
                return Err("「不计入」只用于规则，不写进记录。".to_string());
            }
            session.category = category;
        }
        if let Some(status) = edit.status {
            session.status = status;
        }
        if edit.clear_counted {
            session.counted_minutes = None;
        } else if let Some(minutes) = edit.counted_minutes {
            session.counted_minutes = Some(minutes.max(0));
        }
        session.updated_at = now.stamp();
        rt.commit(candidate, &now)?;
        Ok(rt.view(&now, prefs))
    }

    fn set_review(
        &self,
        date: &str,
        resolution: ReviewResolution,
        note: String,
        prefs: Option<&Settings>,
    ) -> Result<StudyView, String> {
        if parse_date(date).is_none() {
            return Err("日期格式不对。".to_string());
        }
        let now = clock::now();
        let mut rt = self.lock();
        let mut candidate = rt.data.clone();
        let review = DayReview {
            local_date: date.to_string(),
            resolution,
            note,
            updated_at: now.stamp(),
            updated_by: rt.device_id.clone(),
        };
        match candidate
            .day_reviews
            .iter_mut()
            .find(|r| r.local_date == date)
        {
            Some(existing) => *existing = review,
            None => candidate.day_reviews.push(review),
        }
        rt.commit(candidate, &now)?;
        Ok(rt.view(&now, prefs))
    }

    fn set_longpress_settings(vk: u32, hold_ms: u32, prefs: &SharedPrefs) -> Result<(), String> {
        if matches!(vk, 0x5B | 0x5C) {
            return Err("Win 键留给系统，换一个。".to_string());
        }
        prefs.with(|prefs| {
            prefs.update(|settings| {
                settings.study_longpress_vk = vk;
                settings.study_longpress_hold_ms = hold_ms.clamp(200, 3000);
            })
        })
    }
}

impl Runtime {
    /// 把一段时刻拆成不跨日界的 session 并落盘。写失败时内存保持旧值。
    fn close_auto(&mut self, end_ms: i64, now: &Now, reason: EndReason) -> bool {
        let Some(open) = self.local.auto.take() else {
            return false;
        };
        let flags = if open.unknown {
            vec![SessionFlag::UnknownApp]
        } else {
            Vec::new()
        };
        let mut candidate = self.data.clone();
        let changed = push_segments(
            &mut candidate,
            &self.device_id,
            &open.app_key,
            open.rule_id.as_deref(),
            open.category,
            SessionSource::Auto,
            open.started_ms,
            end_ms.max(open.started_ms),
            &flags,
            Some(reason),
            now,
        );
        if !changed {
            return false;
        }
        match self.store.save(&candidate, now.instant_ms, now.offset_secs) {
            Ok(()) => {
                crate::db::mirror_at(&self.root, "study.json");
                self.data = candidate;
                true
            }
            Err(err) => {
                probe_log::note(format!(
                    "[study] 写 study.json 失败：{}",
                    err.user_message()
                ));
                // 片段放回去，下一拍再试；内存仍是磁盘上的那份。
                self.local.auto = Some(open);
                false
            }
        }
    }

    fn start_manual(&mut self, started_ms: i64, category: Category, source: SessionSource) {
        self.local.manual = Some(OpenManual {
            started_ms,
            category,
            source,
        });
        let _ = write_local(&self.root, &self.local);
    }

    fn close_manual(&mut self, now: &Now) {
        let Some(open) = self.local.manual.take() else {
            return;
        };
        let mut flags = Vec::new();
        if now.instant_ms - open.started_ms > MANUAL_STALE_MS {
            flags.push(SessionFlag::Unclosed);
        }
        let mut candidate = self.data.clone();
        let changed = push_segments(
            &mut candidate,
            &self.device_id,
            MANUAL_APP_KEY,
            None,
            open.category,
            open.source,
            open.started_ms,
            now.instant_ms,
            &flags,
            Some(EndReason::Manual),
            now,
        );
        if changed {
            match self.store.save(&candidate, now.instant_ms, now.offset_secs) {
                Ok(()) => {
                    crate::db::mirror_at(&self.root, "study.json");
                    self.data = candidate;
                }
                Err(err) => {
                    probe_log::note(format!(
                        "[study] 写 study.json 失败：{}",
                        err.user_message()
                    ));
                    self.local.manual = Some(open);
                }
            }
        }
        let _ = write_local(&self.root, &self.local);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_segments(
        &mut self,
        app_key: &str,
        rule_id: Option<&str>,
        category: Category,
        source: SessionSource,
        start_ms: i64,
        end_ms: i64,
        flags: &[SessionFlag],
        end_reason: Option<EndReason>,
        now: &Now,
    ) -> bool {
        push_segments(
            &mut self.data,
            &self.device_id,
            app_key,
            rule_id,
            category,
            source,
            start_ms,
            end_ms,
            flags,
            end_reason,
            now,
        )
    }

    fn commit(&mut self, candidate: StudyData, now: &Now) -> Result<(), String> {
        if candidate == self.data {
            return Ok(());
        }
        if let Some(reason) = &self.read_only {
            return Err(reason.clone());
        }
        self.store
            .save(&candidate, now.instant_ms, now.offset_secs)
            .map_err(|err| err.user_message())?;
        crate::db::mirror_at(&self.root, "study.json");
        self.data = candidate;
        Ok(())
    }

    fn persist(&mut self, now: &Now) {
        if let Some(reason) = &self.read_only {
            probe_log::note(format!("[study] 只读，跳过恢复写入：{reason}"));
            return;
        }
        let _ = self.store.save(&self.data, now.instant_ms, now.offset_secs);
        crate::db::mirror_at(&self.root, "study.json");
    }

    fn checkpoint(&mut self, now_ms: i64, force: bool) {
        if !force && now_ms - self.last_checkpoint_ms < CHECKPOINT_MS {
            return;
        }
        self.local.last_sample_ms = now_ms;
        match write_local(&self.root, &self.local) {
            Ok(()) => self.last_checkpoint_ms = now_ms,
            Err(err) => probe_log::note(format!("[study] 检查点写入失败：{err}")),
        }
    }

    fn view(&self, now: &Now, prefs: Option<&Settings>) -> StudyView {
        let today = now.date();
        let summary = day_summary(&self.data, &today);
        let percent = if self.data.goal.minutes > 0 {
            Some(
                ((summary.total_minutes * 100) / i64::from(self.data.goal.minutes)).clamp(0, 100)
                    as i32,
            )
        } else {
            None
        };

        let sessions = self.session_views_on(&today);
        let review = review_dates(&self.data, &today)
            .into_iter()
            .filter_map(|date| {
                let need = review_need(&self.data, &date)?;
                Some(ReviewDayView {
                    local_date: date.clone(),
                    overlap_minutes: need.overlap_minutes,
                    long_sessions: need.long_sessions,
                    unclosed_sessions: need.unclosed_sessions,
                    sessions: self.session_views_on(&date),
                })
            })
            .collect();

        let mut rules: Vec<RuleView> = self
            .data
            .rules
            .iter()
            .filter(|r| r.is_live())
            .map(|r| RuleView {
                id: r.id.clone(),
                kind: match r.rule_match.kind {
                    MatchKind::Process => "process",
                    MatchKind::Package => "package",
                    MatchKind::Title => "title",
                },
                pattern: r.rule_match.pattern.clone(),
                category: r.category.as_str(),
                label: r.label.clone(),
            })
            .collect();
        rules.sort_by(|a, b| {
            a.label
                .cmp(&b.label)
                .then_with(|| a.pattern.cmp(&b.pattern))
        });

        StudyView {
            today: today.clone(),
            device_id: self.device_id.clone(),
            goal_minutes: self.data.goal.minutes,
            total_minutes: summary.total_minutes,
            percent,
            categories: summary
                .categories
                .into_iter()
                .map(|c| CategoryView {
                    category: c.category.as_str(),
                    minutes: c.minutes,
                })
                .collect(),
            sessions,
            review,
            recent_apps: self.recent_apps(&today),
            rules,
            manual: self.local.manual.as_ref().map(|m| ManualView {
                started_at: format_instant(m.started_ms, now.offset_secs),
                category: m.category.as_str(),
            }),
            longpress_vk: prefs.map_or(0, |p| p.study_longpress_vk),
            longpress_hold_ms: prefs.map_or(600, |p| p.study_longpress_hold_ms),
            storage_error: self.read_only.clone(),
        }
    }

    /// 进行中的自动会话或手动计时。规则被删掉后回退到进程名并按待归类显示。
    fn live_view(&self, now: &Now) -> Option<LiveView> {
        if let Some(manual) = &self.local.manual {
            return Some(LiveView {
                app_key: MANUAL_APP_KEY.to_string(),
                app_label: "纸质学习".to_string(),
                category: manual.category.as_str(),
                minutes: minutes_since(manual.started_ms, now.instant_ms),
                pending: false,
            });
        }
        let open = self.local.auto.as_ref()?;
        let rule = open.rule_id.as_deref().and_then(|id| {
            self.data
                .rules
                .iter()
                .find(|rule| rule.id == id && rule.is_live())
        });
        let (app_label, pending) = match rule {
            Some(rule) if !rule.label.is_empty() => (rule.label.clone(), false),
            _ => (open.app_key.clone(), true),
        };
        Some(LiveView {
            app_key: open.app_key.clone(),
            app_label,
            category: open.category.as_str(),
            minutes: minutes_since(open.started_ms, now.instant_ms),
            pending,
        })
    }

    fn sessions_on(&self, date: &str) -> Vec<&Session> {
        let mut sessions: Vec<&Session> = self
            .data
            .sessions
            .iter()
            .filter(|s| s.local_date == date)
            .collect();
        sessions.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        sessions
    }

    /// 某一天的会话（按开始时刻倒序），顺带标出彼此重叠的 id。
    fn session_views_on(&self, date: &str) -> Vec<SessionView> {
        let sessions = self.sessions_on(date);
        let counted: Vec<&Session> = sessions
            .iter()
            .copied()
            .filter(|s| s.status == SessionStatus::Counted)
            .collect();
        let overlaps = overlapping_ids(&counted);
        sessions
            .into_iter()
            .map(|s| {
                let mut view = self.session_view(s);
                view.overlaps_with = overlaps.get(&s.id).cloned().unwrap_or_default();
                view
            })
            .collect()
    }

    fn session_view(&self, session: &Session) -> SessionView {
        // 手动计时不是某个应用：app_key 只是个占位，界面上要说人话。
        let label = if session.app_key == MANUAL_APP_KEY {
            "纸质学习".to_string()
        } else {
            session
                .rule_id
                .as_deref()
                .and_then(|id| self.data.rules.iter().find(|r| r.id == id))
                .map(|r| r.label.clone())
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| session.app_key.clone())
        };
        SessionView {
            id: session.id.clone(),
            device_id: session.device_id.clone(),
            app_key: session.app_key.clone(),
            app_label: label,
            category: session.category.as_str(),
            local_date: session.local_date.clone(),
            started_at: session.started_at.clone(),
            ended_at: session.ended_at.clone(),
            minutes: session_minutes(session),
            status: status_text(session.status),
            source: source_text(session.source),
            counted_minutes: session.counted_minutes,
            flags: session.flags.iter().map(|flag| flag_text(*flag)).collect(),
            end_reason: session.end_reason.map(end_reason_text),
            overlaps_with: Vec::new(),
        }
    }

    /// 应用台账用的分钟数：`(app_key, 今天, 最近 N 天)`，含正在进行的自动会话。
    pub(crate) fn app_totals(&self, days: i64) -> Vec<(String, i64, i64)> {
        let now = clock::now();
        let today = now.date();
        let from = perch_core::date_boundary::add_days(&today, -(days.max(1) - 1))
            .unwrap_or_else(|| today.clone());
        let mut totals: BTreeMap<String, (i64, i64)> = BTreeMap::new();
        for session in &self.data.sessions {
            if session.app_key == MANUAL_APP_KEY
                || session.status != SessionStatus::Counted
                || session.local_date < from
                || session.local_date > today
            {
                continue;
            }
            let entry = totals.entry(session.app_key.clone()).or_default();
            let minutes = i64::from(session_minutes(session));
            entry.1 += minutes;
            if session.local_date == today {
                entry.0 += minutes;
            }
        }
        if let Some(open) = &self.local.auto {
            let entry = totals.entry(open.app_key.clone()).or_default();
            let minutes = minutes_since(open.started_ms, now.instant_ms);
            entry.0 += minutes;
            entry.1 += minutes;
        }
        let mut list: Vec<(String, i64, i64)> = totals
            .into_iter()
            .map(|(key, (today, window))| (key, today, window))
            .collect();
        list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        list
    }

    /// 应用台账用：进程级规则的类别，`app_key → category`。
    pub(crate) fn app_categories(&self) -> BTreeMap<String, String> {
        self.data
            .rules
            .iter()
            .filter(|rule| rule.is_live() && rule.rule_match.kind == MatchKind::Process)
            .map(|rule| {
                (
                    rule.rule_match.pattern.clone(),
                    rule.category.as_str().to_string(),
                )
            })
            .collect()
    }

    fn recent_apps(&self, date: &str) -> Vec<AppView> {
        let mut apps: BTreeMap<String, i64> = BTreeMap::new();
        for session in self
            .data
            .sessions
            .iter()
            .filter(|s| s.local_date == date && s.app_key != MANUAL_APP_KEY)
        {
            *apps.entry(session.app_key.clone()).or_default() +=
                i64::from(session_minutes(session));
        }
        let mut list: Vec<AppView> = apps
            .into_iter()
            .map(|(app_key, minutes)| {
                // 归过类就立刻从「待归类」里消失；不看历史会话上的 unknownApp 标记。
                let known = self.data.rules.iter().any(|rule| {
                    rule.is_live()
                        && matches!(
                            rule.rule_match.kind,
                            MatchKind::Process | MatchKind::Package
                        )
                        && rule.rule_match.pattern == app_key
                });
                AppView {
                    app_key,
                    minutes,
                    unknown: !known,
                }
            })
            .collect();
        list.sort_by(|a, b| {
            b.minutes
                .cmp(&a.minutes)
                .then_with(|| a.app_key.cmp(&b.app_key))
        });
        list
    }
}

/// 纯函数：把一段起止拆成不跨 04:00 的 session，附近 ≤90 秒的同一应用片段并回去。
#[allow(clippy::too_many_arguments)]
fn push_segments(
    data: &mut StudyData,
    device_id: &str,
    app_key: &str,
    rule_id: Option<&str>,
    category: Category,
    source: SessionSource,
    start_ms: i64,
    end_ms: i64,
    flags: &[SessionFlag],
    end_reason: Option<EndReason>,
    now: &Now,
) -> bool {
    let mut changed = false;
    for segment in split_at_boundary(start_ms, end_ms, now.offset_secs) {
        let minutes = (segment.end_ms - segment.start_ms + 30_000) / 60_000;
        if minutes <= 0 {
            continue;
        }
        if source == SessionSource::Auto {
            if let Some(prev) = data.sessions.iter_mut().rev().find(|s| {
                s.device_id == device_id
                    && s.app_key == app_key
                    && s.rule_id.as_deref() == rule_id
                    && s.category == category
                    && s.local_date == segment.local_date
                    && s.source == SessionSource::Auto
                    && s.status == SessionStatus::Counted
                    // 8 小时封口是刻意的切分，下一段不能再并回来。
                    && s.end_reason != Some(EndReason::Cap)
            }) {
                let prev_end = parse_instant(&prev.ended_at).unwrap_or(0);
                if segment.start_ms >= prev_end && segment.start_ms - prev_end <= SESSION_GAP_MS {
                    prev.ended_at = format_instant(segment.end_ms, now.offset_secs);
                    prev.updated_at = now.stamp();
                    // 结束原因跟着最新一次收尾走；恢复补记没有原因时保留原来的。
                    if end_reason.is_some() {
                        prev.end_reason = end_reason;
                    }
                    let started = parse_instant(&prev.started_at).unwrap_or(segment.start_ms);
                    if segment.end_ms - started >= LONG_SESSION_MS
                        && !prev.flags.contains(&SessionFlag::LongSession)
                    {
                        prev.flags.push(SessionFlag::LongSession);
                    }
                    for flag in flags {
                        if !prev.flags.contains(flag) {
                            prev.flags.push(*flag);
                        }
                    }
                    changed = true;
                    continue;
                }
            }
        }

        let mut segment_flags = flags.to_vec();
        if segment.end_ms - segment.start_ms >= LONG_SESSION_MS
            && !segment_flags.contains(&SessionFlag::LongSession)
        {
            segment_flags.push(SessionFlag::LongSession);
        }
        data.sessions.push(Session {
            id: format!("s_{}", uuid::Uuid::new_v4().simple()),
            device_id: device_id.to_string(),
            app_key: app_key.to_string(),
            rule_id: rule_id.map(str::to_string),
            category,
            local_date: segment.local_date,
            started_at: format_instant(segment.start_ms, now.offset_secs),
            ended_at: format_instant(segment.end_ms, now.offset_secs),
            source,
            status: SessionStatus::Counted,
            counted_minutes: None,
            flags: segment_flags,
            end_reason,
            created_at: now.stamp(),
            updated_at: now.stamp(),
        });
        changed = true;
    }
    changed
}

fn parse_manual_category(value: &str) -> Category {
    Category::parse(value)
        .filter(|c| *c != Category::Ignore)
        .unwrap_or(Category::OtherEnglish)
}

fn minutes_since(started_ms: i64, now_ms: i64) -> i64 {
    (now_ms - started_ms).max(0) / 60_000
}

fn status_text(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Counted => "counted",
        SessionStatus::Excluded => "excluded",
        SessionStatus::Pending => "pending",
    }
}

fn source_text(source: SessionSource) -> &'static str {
    match source {
        SessionSource::Auto => "auto",
        SessionSource::Manual => "manual",
        SessionSource::Tile => "tile",
        SessionSource::Longpress => "longpress",
        SessionSource::Import => "import",
    }
}

fn flag_text(flag: SessionFlag) -> &'static str {
    match flag {
        SessionFlag::LongSession => "longSession",
        SessionFlag::Concurrent => "concurrent",
        SessionFlag::UnknownApp => "unknownApp",
        SessionFlag::Unclosed => "unclosed",
    }
}

fn end_reason_text(reason: EndReason) -> &'static str {
    match reason {
        EndReason::Idle => "idle",
        EndReason::AppSwitch => "appSwitch",
        EndReason::Sleep => "sleep",
        EndReason::Lock => "lock",
        EndReason::Quit => "quit",
        EndReason::Cap => "cap",
        EndReason::Manual => "manual",
    }
}

// ── 给前端的形状 ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryView {
    pub category: &'static str,
    pub minutes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: String,
    pub device_id: String,
    pub app_key: String,
    pub app_label: String,
    pub category: &'static str,
    pub local_date: String,
    pub started_at: String,
    pub ended_at: String,
    pub minutes: i32,
    pub status: &'static str,
    pub source: &'static str,
    pub counted_minutes: Option<i32>,
    pub flags: Vec<&'static str>,
    /// 这段为什么结束；只是说明，不参与时长计算。
    pub end_reason: Option<&'static str>,
    /// 同一天里与这段重叠（不同应用、≥1 分钟）的会话 id，给对方「只算这段」用。
    pub overlaps_with: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDayView {
    pub local_date: String,
    pub overlap_minutes: i64,
    pub long_sessions: usize,
    pub unclosed_sessions: usize,
    pub sessions: Vec<SessionView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppView {
    pub app_key: String,
    pub minutes: i64,
    pub unknown: bool,
}

/// 主对象行（§15.10）：只读，不落盘。`pending` 为真时界面用「待归类」代替分钟。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveView {
    pub app_key: String,
    pub app_label: String,
    pub category: &'static str,
    pub minutes: i64,
    pub pending: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub id: String,
    pub kind: &'static str,
    pub pattern: String,
    pub category: &'static str,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualView {
    pub started_at: String,
    pub category: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudyView {
    pub today: String,
    pub device_id: String,
    pub goal_minutes: i32,
    pub total_minutes: i64,
    pub percent: Option<i32>,
    pub categories: Vec<CategoryView>,
    pub sessions: Vec<SessionView>,
    pub review: Vec<ReviewDayView>,
    pub recent_apps: Vec<AppView>,
    pub rules: Vec<RuleView>,
    pub manual: Option<ManualView>,
    pub longpress_vk: u32,
    pub longpress_hold_ms: u32,
    pub storage_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewView {
    pub today: String,
    pub goal_minutes: i32,
    pub summary: RangeSummary,
    /// 按活动标签汇总的中环；未归到标签的应用分钟单列。
    pub tags: Vec<perch_core::tags::TagMinutes>,
    pub untagged_minutes: i64,
    /// 专注应用在所选范围内的时长；没设置时为空。
    pub focus: FocusView,
    /// 概览小时图的显示起点（0–12），只影响绘制顺序。
    pub day_start_hour: u32,
    pub storage_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusView {
    pub minutes: i64,
    pub apps: Vec<AppMinutes>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub current: bool,
}

// ── 命令 ────────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn study_state(
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> StudyView {
    let settings = settings_of(&prefs);
    state.view(settings.as_ref())
}

#[tauri::command]
pub fn study_overview(
    from: String,
    to: String,
    devices: Option<Vec<String>>,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
    tags: tauri::State<'_, crate::tags::TagState>,
) -> Result<OverviewView, String> {
    let settings = settings_of(&prefs).unwrap_or_default();
    let hidden: BTreeSet<String> = settings.study_hidden_apps.iter().cloned().collect();
    let focus: BTreeSet<String> = settings.study_focus_apps.iter().cloned().collect();
    state.overview(
        &from,
        &to,
        devices.as_deref(),
        (!hidden.is_empty()).then_some(&hidden),
        &focus,
        settings.study_day_start_hour,
        &tags,
    )
}

/// 概览的设备筛选：列出会话里出现过的设备；本机排在第一位。
#[tauri::command]
pub fn study_devices(state: tauri::State<'_, StudyState>) -> Vec<DeviceView> {
    let current = state_device(&state);
    state
        .device_ids()
        .into_iter()
        .map(|id| DeviceView {
            current: id == current,
            id,
        })
        .collect()
}

/// 主对象行用：只读当前进行中的会话，不触发任何写入。
#[tauri::command]
pub fn study_live(state: tauri::State<'_, StudyState>) -> Option<LiveView> {
    state.live()
}

/// 设置只影响界面展示（长按键、复核时长的默认值），读不到就按默认值画。
fn settings_of(prefs: &tauri::State<'_, SharedPrefs>) -> Option<Settings> {
    prefs.with(|prefs| Ok(prefs.settings().clone())).ok()
}

#[tauri::command]
pub fn study_rule_set(
    app: AppHandle,
    kind: String,
    pattern: String,
    category: String,
    label: String,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<StudyView, String> {
    let kind = match kind.as_str() {
        "process" => MatchKind::Process,
        "package" => MatchKind::Package,
        "title" => MatchKind::Title,
        _ => return Err("匹配方式只有应用与标题两种。".to_string()),
    };
    let Some(category) = Category::parse(&category) else {
        return Err("不认识的类别。".to_string());
    };
    let now = clock::now();
    let rule = Rule::new(
        kind,
        &pattern,
        category,
        label,
        now.stamp(),
        state_device(&state),
    );
    if rule.rule_match.pattern.is_empty() {
        return Err("匹配词不能为空。".to_string());
    }
    let settings = settings_of(&prefs);
    let view = state.upsert_rule(rule, settings.as_ref())?;
    let _ = app.emit("perch:study", ());
    Ok(view)
}

#[tauri::command]
pub fn study_rule_remove(
    app: AppHandle,
    id: String,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<StudyView, String> {
    let settings = settings_of(&prefs);
    let view = state.remove_rule(&id, settings.as_ref())?;
    let _ = app.emit("perch:study", ());
    Ok(view)
}

#[tauri::command]
pub fn study_goal_set(
    app: AppHandle,
    minutes: i32,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<StudyView, String> {
    let settings = settings_of(&prefs);
    let view = state.set_goal(minutes, settings.as_ref())?;
    let _ = app.emit("perch:study", ());
    Ok(view)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEdit {
    pub id: String,
    pub category: Option<String>,
    pub status: Option<String>,
    pub counted_minutes: Option<i32>,
    #[serde(default)]
    pub clear_counted: bool,
}

/// 校验过、给内部用的一份改动。
struct SessionChange {
    id: String,
    category: Option<Category>,
    status: Option<SessionStatus>,
    counted_minutes: Option<i32>,
    clear_counted: bool,
}

#[tauri::command]
pub fn study_session_update(
    app: AppHandle,
    edit: SessionEdit,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<StudyView, String> {
    let category = match edit.category.as_deref() {
        Some(text) => match Category::parse(text) {
            Some(category) => Some(category),
            None => return Err("不认识的类别。".to_string()),
        },
        None => None,
    };
    let status = match edit.status.as_deref() {
        Some("counted") => Some(SessionStatus::Counted),
        Some("excluded") => Some(SessionStatus::Excluded),
        Some("pending") => Some(SessionStatus::Pending),
        Some(_) => return Err("不认识的状态。".to_string()),
        None => None,
    };
    let settings = settings_of(&prefs);
    let view = state.update_session(
        SessionChange {
            id: edit.id,
            category,
            status,
            counted_minutes: edit.counted_minutes,
            clear_counted: edit.clear_counted,
        },
        settings.as_ref(),
    )?;
    let _ = app.emit("perch:study", ());
    Ok(view)
}

#[tauri::command]
pub fn study_review_set(
    app: AppHandle,
    date: String,
    resolution: String,
    note: Option<String>,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<StudyView, String> {
    let resolution = match resolution.as_str() {
        "union" => ReviewResolution::Union,
        "custom" => ReviewResolution::Custom,
        _ => return Err("复核方式只有「都算」与「改过」两种。".to_string()),
    };
    let settings = settings_of(&prefs);
    let view = state.set_review(
        &date,
        resolution,
        note.unwrap_or_default(),
        settings.as_ref(),
    )?;
    let _ = app.emit("perch:study", ());
    Ok(view)
}

#[tauri::command]
pub fn study_manual_toggle(
    app: AppHandle,
    category: Option<String>,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<StudyView, String> {
    let category = match category.as_deref() {
        Some(text) => Some(match Category::parse(text) {
            Some(category) if category != Category::Ignore => category,
            _ => return Err("不认识的类别。".to_string()),
        }),
        None => None,
    };
    let view = state.toggle_manual(SessionSource::Manual, category, &prefs)?;
    let _ = app.emit("perch:study", ());
    Ok(view)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppAssign {
    pub app_key: String,
    #[serde(default)]
    pub label: String,
}

/// 应用台账的批量归类：一次写一个候选版本，不会为每个应用各落一次盘。
#[tauri::command]
pub fn study_apps_assign(
    app: AppHandle,
    items: Vec<AppAssign>,
    category: String,
    state: tauri::State<'_, StudyState>,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<(), String> {
    let Some(category) = Category::parse(&category) else {
        return Err("不认识的类别。".to_string());
    };
    let settings = settings_of(&prefs);
    state.assign_apps(
        items
            .into_iter()
            .map(|item| (item.app_key, item.label))
            .collect(),
        category,
        settings.as_ref(),
    )?;
    let _ = app.emit("perch:study", ());
    let _ = app.emit("perch:apps", ());
    Ok(())
}

#[tauri::command]
pub fn study_longpress_set(
    vk: u32,
    hold_ms: u32,
    prefs: tauri::State<'_, SharedPrefs>,
) -> Result<(), String> {
    StudyState::set_longpress_settings(vk, hold_ms, &prefs)
}

fn state_device(state: &tauri::State<'_, StudyState>) -> String {
    state.lock().device_id.clone()
}

/// 采集线程：每 5 秒一拍；前台没变时只更新内存，不写盘。
/// 主对象行只在「换了对象 / 分钟数变了」时推一次，不逐拍刷界面。
pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last_live: Option<LiveView> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let state = app.state::<StudyState>();
            let (audio_enabled, idle_seconds) = app
                .state::<SharedPrefs>()
                .with(|prefs| {
                    let settings = prefs.settings();
                    Ok((
                        settings.study_audio_presence,
                        settings.study_idle_seconds.clamp(60, 3600),
                    ))
                })
                .unwrap_or((true, 300));
            if state.tick(audio_enabled, u64::from(idle_seconds) * 1000) {
                let _ = app.emit("perch:study", ());
            }
            let live = state.live();
            if live != last_live {
                last_live = live.clone();
                let _ = app.emit("perch:study-live", live);
            }
        }
    });
}

/// 长按钩子用：切换纸质计时，走与命令完全相同的一条路。
pub fn toggle_from_hook(app: &AppHandle, source: SessionSource) {
    let state = app.state::<StudyState>();
    let prefs = app.state::<SharedPrefs>();
    match state.toggle_manual(source, None, &prefs) {
        Ok(_) => {
            let _ = app.emit("perch:study", ());
        }
        Err(err) => probe_log::note(format!("[study] 长按切换失败：{err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CST: i32 = 8 * 3600;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "perch-study-shell-{}-{}-{tag}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn now_at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> Now {
        let date = format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:00+08:00");
        Now {
            instant_ms: parse_instant(&date).unwrap(),
            offset_secs: CST,
        }
    }

    fn momo_rule() -> Rule {
        Rule::new(
            MatchKind::Process,
            "momo",
            Category::Cards,
            "墨墨",
            "2026-12-04T08:00:00+08:00",
            "pc",
        )
    }

    fn fg(app: &str, title: Option<&str>) -> Foreground {
        Foreground {
            app_key: app.to_string(),
            exe_path: None,
            title: title.map(str::to_string),
        }
    }

    #[test]
    fn a_known_app_becomes_a_session_when_another_app_takes_over() {
        let dir = scratch("switch");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);

        assert!(
            !state.advance(t0, Some(fg("momo", None)), 0),
            "开一条片段先不落盘"
        );
        let t1 = Now {
            instant_ms: t0.instant_ms + 120_000,
            ..t0
        };
        assert!(state.advance(t1, Some(fg("msedge", None)), 0));

        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].app_key, "momo");
        assert_eq!(loaded.sessions[0].category, Category::Cards);
        assert_eq!(session_minutes(&loaded.sessions[0]), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_apps_are_kept_but_do_not_count_toward_the_goal() {
        let dir = scratch("unknown");
        let state = StudyState::load(dir.clone(), "pc");
        let t0 = now_at(2026, 12, 4, 9, 0);
        state.advance(t0, Some(fg("steam", Some("商店"))), 0);
        let t1 = Now {
            instant_ms: t0.instant_ms + 180_000,
            ..t0
        };
        state.advance(t1, Some(fg("momo", None)), 0);

        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        let unknown = &loaded.sessions[0];
        assert_eq!(unknown.category, Category::Other);
        assert!(unknown.flags.contains(&SessionFlag::UnknownApp));
        let summary = day_summary(&loaded, "2026-12-04");
        assert_eq!(summary.total_minutes, 0, "没有规则的应用不该算进目标");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn live_view_names_the_rule_and_floors_to_minutes() {
        let dir = scratch("live-rule");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance(t0, Some(fg("momo", None)), 0);
        let t1 = Now {
            instant_ms: t0.instant_ms + 23 * 60_000 + 59_000,
            ..t0
        };

        let live = state.lock().live_view(&t1).expect("进行中该有主对象");
        assert_eq!(live.app_label, "墨墨");
        assert_eq!(live.category, "cards");
        assert_eq!(live.minutes, 23);
        assert!(!live.pending);

        state
            .lock()
            .close_auto(t1.instant_ms, &t1, EndReason::Manual);
        assert!(state.lock().live_view(&t1).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn live_view_marks_an_app_without_rules_as_pending() {
        let dir = scratch("live-unknown");
        let state = StudyState::load(dir.clone(), "pc");
        let t0 = now_at(2026, 12, 4, 9, 0);
        state.advance(t0, Some(fg("steam", Some("商店"))), 0);

        let live = state.lock().live_view(&t0).expect("未知应用也在计时");
        assert_eq!(live.app_label, "steam");
        assert_eq!(live.category, "other");
        assert!(live.pending);
        assert_eq!(live.minutes, 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn live_view_falls_back_when_the_rule_was_removed() {
        let dir = scratch("live-deleted-rule");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance(t0, Some(fg("momo", None)), 0);
        state.lock().data.rules[0].deleted_at = Some("2026-12-04T19:10:00+08:00".into());

        let live = state.lock().live_view(&t0).expect("规则删了也还有片段");
        assert_eq!(live.app_label, "momo");
        assert!(live.pending);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn live_view_says_paper_for_a_manual_timer() {
        let dir = scratch("live-manual");
        let state = StudyState::load(dir.clone(), "pc");
        let t0 = now_at(2026, 12, 4, 10, 0);
        state.lock().local.manual = Some(OpenManual {
            started_ms: t0.instant_ms - 7 * 60_000,
            category: Category::OtherEnglish,
            source: SessionSource::Longpress,
        });

        let live = state.lock().live_view(&t0).expect("手动计时也是主对象");
        assert_eq!(live.app_label, "纸质学习");
        assert_eq!(live.category, "otherEnglish");
        assert_eq!(live.minutes, 7);
        assert!(!live.pending);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn idle_five_minutes_ends_at_the_last_input() {
        let dir = scratch("idle");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance(t0, Some(fg("momo", None)), 0);
        let t1 = Now {
            instant_ms: t0.instant_ms + 400_000,
            ..t0
        };
        assert!(state.advance(t1, Some(fg("momo", None)), 300_000));

        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        // 结束点 = 采样时刻 - 空闲 5 分钟 = t0 + 100 秒，四舍五入 2 分钟。
        assert_eq!(session_minutes(&loaded.sessions[0]), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn sessions_split_at_four_am_and_keep_both_dates() {
        let dir = scratch("boundary");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 3, 50);
        state.advance(t0, Some(fg("momo", None)), 0);
        let t1 = Now {
            instant_ms: t0.instant_ms + 20 * 60_000,
            ..t0
        };
        state.advance(t1, Some(fg("msedge", None)), 0);

        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 2);
        assert_eq!(loaded.sessions[0].local_date, "2026-12-03");
        assert_eq!(loaded.sessions[1].local_date, "2026-12-04");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_crash_checkpoint_is_recovered_on_next_open() {
        let dir = scratch("recover");
        {
            let state = StudyState::load(dir.clone(), "pc");
            state.lock().data.rules.push(momo_rule());
            let t0 = now_at(2026, 12, 4, 19, 0);
            state.advance(t0, Some(fg("momo", None)), 0);
            let t1 = Now {
                instant_ms: t0.instant_ms + 90_000,
                ..t0
            };
            state.advance(t1, Some(fg("momo", None)), 0);
            // 模拟进程被杀：只落检查点，不结束片段。
            state.lock().checkpoint(t1.instant_ms, true);
        }

        let state = StudyState::load(dir.clone(), "pc");
        let rt = state.lock();
        assert_eq!(rt.data.sessions.len(), 1, "重启后补上崩溃前的片段");
        assert_eq!(rt.data.sessions[0].app_key, "momo");
        assert_eq!(session_minutes(&rt.data.sessions[0]), 2);
        drop(rt);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_corrupt_study_file_is_read_only_and_never_overwritten() {
        const BROKEN: &str = "{ 这不是 JSON";
        let dir = scratch("corrupt");
        fs::write(dir.join("study.json"), BROKEN).unwrap();
        let state = StudyState::load(dir.clone(), "pc");
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.lock().data.rules.push(momo_rule());
        state.advance(t0, Some(fg("momo", None)), 0);
        state.flush_for_exit();

        assert_eq!(fs::read_to_string(dir.join("study.json")).unwrap(), BROKEN);
        assert!(state.view(None).storage_error.is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn manual_sessions_use_the_last_category_and_stop_on_toggle() {
        let dir = scratch("manual");
        let state = StudyState::load(dir.clone(), "pc");
        let prefs = SharedPrefs::new(crate::store::Prefs::load(&dir));
        // 用真实时钟，`toggle_manual` 会按「今天」回列表；固定日期跨天后会找不到。
        let now = clock::now();
        {
            let mut rt = state.lock();
            rt.start_manual(now.instant_ms, Category::Reading, SessionSource::Longpress);
            let later = Now {
                instant_ms: now.instant_ms + 25 * 60_000,
                ..now
            };
            rt.close_manual(&later);
        }
        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].category, Category::Reading);
        assert_eq!(loaded.sessions[0].source, SessionSource::Longpress);
        assert_eq!(session_minutes(&loaded.sessions[0]), 25);

        // 上一次的类别记进本机设置，下次长按直接用它。
        let view = state
            .toggle_manual(SessionSource::Manual, None, &prefs)
            .unwrap();
        assert!(view.manual.is_some());
        // 手动计时不是某个应用：明细里叫「纸质学习」，也不进「待归类」。
        let session = view
            .sessions
            .iter()
            .find(|s| s.source == "longpress")
            .unwrap();
        assert_eq!(session.app_label, "纸质学习");
        assert!(view
            .recent_apps
            .iter()
            .all(|app| app.app_key != MANUAL_APP_KEY));
        assert_eq!(
            prefs
                .with(|p| Ok(p.settings().study_manual_category.clone()))
                .unwrap(),
            "otherEnglish"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn write_commands_return_the_longpress_settings_unhidden() {
        let dir = scratch("prefs");
        let state = StudyState::load(dir.clone(), "pc");
        let prefs = SharedPrefs::new(crate::store::Prefs::load(&dir));
        StudyState::set_longpress_settings(120, 750, &prefs).unwrap();
        let settings = prefs.with(|p| Ok(p.settings().clone())).unwrap();

        // 每个写命令都会回一份新 view；带上设置，界面才不会把按键重置成「未设置」。
        let view = state.set_goal(240, Some(&settings)).unwrap();
        assert_eq!(view.goal_minutes, 240);
        assert_eq!((view.longpress_vk, view.longpress_hold_ms), (120, 750));

        let t = clock::now();
        state.lock().data.rules.push(momo_rule());
        state.advance(t, Some(fg("momo", None)), 0);
        state.advance(
            Now {
                instant_ms: t.instant_ms + 120_000,
                ..t
            },
            Some(fg("msedge", None)),
            0,
        );
        let id = state.lock().data.sessions[0].id.clone();
        let view = state
            .update_session(
                SessionChange {
                    id,
                    category: Some(Category::Vocab),
                    status: None,
                    counted_minutes: None,
                    clear_counted: false,
                },
                Some(&settings),
            )
            .unwrap();
        assert_eq!(view.sessions[0].category, "vocab");
        assert_eq!((view.longpress_vk, view.longpress_hold_ms), (120, 750));

        let view = state
            .set_review(
                "2026-12-04",
                ReviewResolution::Union,
                String::new(),
                Some(&settings),
            )
            .unwrap();
        assert_eq!((view.longpress_vk, view.longpress_hold_ms), (120, 750));

        let rule = Rule::new(
            MatchKind::Process,
            "msedge",
            Category::Reading,
            "Edge",
            "2026-12-04T08:00:00+08:00",
            "pc",
        );
        let view = state.upsert_rule(rule, Some(&settings)).unwrap();
        assert_eq!((view.longpress_vk, view.longpress_hold_ms), (120, 750));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rules_are_upserted_by_content_and_tombstoned_on_remove() {
        let dir = scratch("rules");
        let state = StudyState::load(dir.clone(), "pc");
        let mut rule = momo_rule();
        let view = state.upsert_rule(rule.clone(), None).unwrap();
        assert_eq!(view.rules.len(), 1);
        assert_eq!(view.rules[0].label, "墨墨");

        rule.category = Category::Vocab;
        rule.updated_at = "2026-12-04T09:00:00+08:00".into();
        let view = state.upsert_rule(rule.clone(), None).unwrap();
        assert_eq!(view.rules.len(), 1, "同一个目标改类别仍是同一条规则");
        assert_eq!(view.rules[0].category, "vocab");

        let view = state.remove_rule(&rule.id, None).unwrap();
        assert!(view.rules.is_empty());
        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.rules.len(), 1);
        assert!(loaded.rules[0].deleted_at.is_some(), "墓碑要留着传播删除");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn view_aggregates_goal_categories_and_unknown_apps() {
        let dir = scratch("view");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance(t0, Some(fg("momo", None)), 0);
        let t1 = Now {
            instant_ms: t0.instant_ms + 30 * 60_000,
            ..t0
        };
        state.advance(t1, Some(fg("steam", None)), 0);
        let t2 = Now {
            instant_ms: t1.instant_ms + 10 * 60_000,
            ..t0
        };
        state.advance(t2, Some(fg("momo", None)), 0);
        let t3 = Now {
            instant_ms: t2.instant_ms + 5 * 60_000,
            ..t0
        };
        state.advance(t3, Some(fg("msedge", None)), 0);

        let view = state.lock().view(&now_at(2026, 12, 4, 23, 0), None);
        assert_eq!(view.total_minutes, 35, "两段墨墨并集 35 分钟");
        assert_eq!(view.goal_minutes, 180);
        assert_eq!(view.percent, Some(19));
        assert_eq!(view.categories.len(), 2, "卡片与「其他」各一条");
        let cards = view
            .categories
            .iter()
            .find(|c| c.category == "cards")
            .unwrap();
        assert_eq!(cards.minutes, 35);
        assert!(view
            .recent_apps
            .iter()
            .any(|a| a.app_key == "steam" && a.unknown));
        assert!(
            view.recent_apps
                .iter()
                .any(|a| a.app_key == "momo" && !a.unknown),
            "归过类的不再算待归类"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn previous_days_with_overlap_or_long_sessions_are_listed_for_review() {
        let dir = scratch("review");
        let state = StudyState::load(dir.clone(), "pc");
        let rule = momo_rule();
        let day = now_at(2026, 12, 3, 19, 0);
        {
            let mut rt = state.lock();
            rt.data.rules.push(rule.clone());
            rt.push_segments(
                "momo",
                Some(&rule.id),
                Category::Cards,
                SessionSource::Auto,
                day.instant_ms,
                day.instant_ms + 100 * 60_000,
                &[],
                Some(EndReason::AppSwitch),
                &day,
            );
            rt.push_segments(
                "steam",
                None,
                Category::Other,
                SessionSource::Auto,
                day.instant_ms + 30 * 60_000,
                day.instant_ms + 60 * 60_000,
                &[SessionFlag::UnknownApp],
                Some(EndReason::AppSwitch),
                &day,
            );
        }
        let view = state.lock().view(&now_at(2026, 12, 4, 9, 0), None);
        assert_eq!(view.review.len(), 1);
        assert_eq!(view.review[0].local_date, "2026-12-03");
        assert!(view.review[0].overlap_minutes >= 30);
        assert!(view.review[0].long_sessions >= 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ended_sessions_say_why_they_ended() {
        let dir = scratch("reason");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance(t0, Some(fg("momo", None)), 0);
        state.advance(
            Now {
                instant_ms: t0.instant_ms + 60_000,
                ..t0
            },
            Some(fg("msedge", None)),
            0,
        );

        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions[0].end_reason, Some(EndReason::AppSwitch));
        let view = state.lock().view(&now_at(2026, 12, 4, 20, 0), None);
        assert_eq!(view.sessions[0].end_reason, Some("appSwitch"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn audio_keeps_a_session_alive_until_it_stops() {
        let dir = scratch("audio");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance_full(t0, Some(fg("momo", None)), 0, false, false);

        // 十分钟没碰键鼠，但在放声音：不该被空闲停。
        let t1 = Now {
            instant_ms: t0.instant_ms + 10 * 60_000,
            ..t0
        };
        state.lock().local.last_sample_ms = t1.instant_ms - 5_000;
        assert!(
            !state.advance_full(t1, Some(fg("momo", None)), 600_000, true, false),
            "有声音时不算离开"
        );

        // 声音停了五分钟：从最后一次声音结束。
        let t2 = Now {
            instant_ms: t1.instant_ms + 5 * 60_000,
            ..t0
        };
        state.lock().local.last_sample_ms = t2.instant_ms - 5_000;
        assert!(state.advance_full(t2, Some(fg("momo", None)), 600_000, false, false));
        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(session_minutes(&loaded.sessions[0]), 10);
        assert_eq!(loaded.sessions[0].end_reason, Some(EndReason::Idle));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn idle_limit_is_configurable() {
        // 同样 6 分钟没输入：默认 5 分钟算离开，设到 10 分钟则继续记。
        for (limit_ms, expected_sessions) in [(DEFAULT_IDLE_STOP_MS, 1usize), (10 * 60_000, 0usize)]
        {
            let dir = scratch(&format!("idle-{limit_ms}"));
            let state = StudyState::load(dir.clone(), "pc");
            state.lock().data.rules.push(momo_rule());
            let t0 = now_at(2026, 12, 4, 19, 0);
            state.advance_full_with(t0, Some(fg("momo", None)), 0, false, false, limit_ms);
            let t_mid = Now {
                instant_ms: t0.instant_ms + 2 * 60_000,
                ..t0
            };
            state.advance_full_with(t_mid, Some(fg("momo", None)), 0, false, false, limit_ms);
            // 最后一拍到 t0+8 分钟，最后一次在座是 t0+2 分钟：静了 6 分钟。
            let t1 = Now {
                instant_ms: t0.instant_ms + 8 * 60_000,
                ..t0
            };
            state.lock().local.last_sample_ms = t1.instant_ms - 5_000;
            let changed = state.advance_full_with(
                t1,
                Some(fg("momo", None)),
                8 * 60_000,
                false,
                false,
                limit_ms,
            );
            assert_eq!(changed, expected_sessions == 1);
            if expected_sessions == 1 {
                let loaded = StudyStore::new(dir.clone()).load().unwrap();
                assert_eq!(loaded.sessions.len(), 1, "静了 6 分钟应按 5 分钟上限收口");
            }
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn locking_the_screen_closes_with_lock() {
        let dir = scratch("lock");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance(t0, Some(fg("momo", None)), 0);
        let t1 = Now {
            instant_ms: t0.instant_ms + 60_000,
            ..t0
        };
        assert!(state.advance_full(t1, None, 0, false, true));

        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].end_reason, Some(EndReason::Lock));
        assert_eq!(session_minutes(&loaded.sessions[0]), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sleep_gap_is_closed_at_the_last_sample() {
        let dir = scratch("sleep");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 19, 0);
        state.advance(t0, Some(fg("momo", None)), 0);
        let t1 = Now {
            instant_ms: t0.instant_ms + 90_000,
            ..t0
        };
        state.advance(t1, Some(fg("momo", None)), 0);

        // 三分钟后才又采到样：电脑睡过，空白不算进会话。
        let t2 = Now {
            instant_ms: t1.instant_ms + 180_000,
            ..t0
        };
        assert!(state.advance_full(t2, Some(fg("momo", None)), 0, false, false));
        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(session_minutes(&loaded.sessions[0]), 2);
        assert_eq!(loaded.sessions[0].end_reason, Some(EndReason::Sleep));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn eight_hours_are_split_and_do_not_merge_back() {
        let dir = scratch("cap");
        let state = StudyState::load(dir.clone(), "pc");
        state.lock().data.rules.push(momo_rule());
        let t0 = now_at(2026, 12, 4, 5, 0);
        state.advance(t0, Some(fg("momo", None)), 0);

        let t1 = Now {
            instant_ms: t0.instant_ms + MAX_SESSION_MS + 10_000,
            ..t0
        };
        // 真实采集每 5 秒一拍；这里只模拟「一直在用」，避免被当成睡过。
        state.lock().local.last_sample_ms = t1.instant_ms - 5_000;
        assert!(state.advance_full(t1, Some(fg("momo", None)), 0, false, false));
        state.advance_full(
            Now {
                instant_ms: t1.instant_ms + 60_000,
                ..t0
            },
            Some(fg("msedge", None)),
            0,
            false,
            false,
        );

        let loaded = StudyStore::new(dir.clone()).load().unwrap();
        assert_eq!(loaded.sessions.len(), 2, "到 8 小时切成两段");
        assert_eq!(session_minutes(&loaded.sessions[0]), 480);
        assert_eq!(loaded.sessions[0].end_reason, Some(EndReason::Cap));
        assert_eq!(session_minutes(&loaded.sessions[1]), 1);
        let _ = fs::remove_dir_all(dir);
    }
}

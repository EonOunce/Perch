//! 同步的运行时（DESIGN §4.3、§4.4、§4.7）。
//!
//! 决策全在 `perch_core::sync::run` 里。这一层只做四件事：
//! ① 从设置与 DPAPI 里凑出「地址 + 账号 + 密码」；
//! ② 把同步放到自己的线程上跑——网络慢不能把卡片卡住；
//! ③ 按 §4.3 的节奏决定下一次什么时候跑（启动/聚焦节流、本地改动防抖、周期、手动）；
//! ④ 把结果与 [`SyncState`] 落盘、把状态与错误交给界面。
//!
//! 同步内容是**明文**（AGENTS.md 不可逆决定 #1）：这里不做任何客户端加密，
//! 界面上也不说「已加密」。只有应用专用密码留在本机 DPAPI 里，且它不参与同步。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use perch_core::date_boundary::format_instant;
use perch_core::study::{
    fingerprint as study_fingerprint, merge as merge_study, unknown_schema as study_too_new,
    StudyData,
};
use perch_core::sync::{
    backoff_ms, jitter_ms, run, Condition, Env, NetError, Outcome, SyncError, SyncState, Transport,
    MAX_RETRIES, PERIODIC_MS, SNAPSHOT_PATH,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::clock;
use crate::credential;
use crate::probe_log;
use crate::store::{SharedPrefs, SharedState, DEFAULT_SYNC_ENDPOINT};
use crate::study::StudyState;
use crate::webdav::{Conditional, Webdav};

/// 同步状态与基线。放进本机设置目录，**不进 `data.json`、不参与同步**（§4.4）。
const STATE_FILE: &str = "sync-state.json";

/// 学习记录是单独一份快照：安卓学习壳只认它，不必理解习惯与碎碎念（§15.2）。
pub const STUDY_PATH: &str = "Perch/study.json";
const STUDY_STATE_FILE: &str = "study-sync-state.json";

/// 本地 WebDAV 桩的地址开关。只在调试构建里认，且必须是回环地址（§4.2）。
pub const STUB_ENV: &str = "PERCH_SYNC_STUB";

/// 自动同步的运行状态与持久化基线。跨线程共享，后台线程独占「什么时候跑」。
pub struct Syncer {
    root: PathBuf,
    inner: Mutex<Signal>,
    wake: Condvar,
}

struct Signal {
    /// 持久化的那一份：ETag、基线、最后成功时间、连续失败次数、是否暂停。
    state: SyncState,
    /// 学习记录的另一份基线：同一套条件写，但版本与合并规则在 `perch_core::study`。
    study: StudySyncState,
    /// 上次**真正发请求**的时刻（毫秒）。失败也记，退避靠它。
    last_attempt_ms: i64,
    /// 一次待跑的触发。手动请求会覆盖它。
    pending: Option<Pending>,
    /// 本地数据的改动代数。同步跑完时没变，才把 pending 清掉——
    /// 否则网络那几秒里新写的正文会被当成「已经同步过」。
    change_seq: u64,
    running: bool,
    /// 最近一次失败的原文（§4.7 的「下一步」）。成功即清。
    last_error: Option<String>,
    /// 手动同步没跑起来的原因（没配、正在跑）。不是错误，不按失败算。
    last_note: Option<String>,
}

/// 学习记录同步的持久化基线。字段只描述「上次与远端对齐到哪」。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StudySyncState {
    pub etag: Option<String>,
    /// 上次成功对齐时那份合并内容的摘要，用来判断本地有没有新东西。
    pub fingerprint: Option<String>,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    /// 远端读不懂或版本更新：停掉学习记录的自动同步，等用户处理或手动点一次。
    pub paused: bool,
    /// 与数据通道分开计失败，退避取两者较慢的那个（§4.3）。
    pub consecutive_failures: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// 启动、窗口重新获得焦点：尽快跑。周期已经是 10 秒，触发只用来提前唤醒。
    Soon,
    /// 本地写了新东西：下一拍就跑，不再等两分钟防抖。
    Touched,
    /// 手动「立即同步」：不看退避。
    Manual,
}

/// 界面读的那一份状态。字段名就是前端的词。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncView {
    pub enabled: bool,
    /// 账号、密码、地址都齐了。缺一样就不会自动跑。
    pub configured: bool,
    /// 本机存着一份口令。界面据此决定说「已保存」还是「还没填」。
    pub has_password: bool,
    pub running: bool,
    pub queued: bool,
    pub auto_paused: bool,
    pub consecutive_failures: u32,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    pub last_note: Option<String>,
    pub study_last_synced_at: Option<String>,
    pub study_error: Option<String>,
    pub study_paused: bool,
}

/// 设置页读的那一份：账号与地址可以看，口令只看「有没有」。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSettingsView {
    pub enabled: bool,
    pub account: String,
    pub endpoint: String,
    pub has_password: bool,
}

impl Syncer {
    /// 打开同步状态。文件坏了就当没有基线——§4.5 的保守合并会保住双方正文，
    /// 而「因为一份状态文件读不出来就不同步」才是更糟的选择。
    pub fn load(root: PathBuf) -> Syncer {
        let state = read_state(&root);
        let study = read_study_state(&root);
        Syncer {
            root,
            inner: Mutex::new(Signal {
                state,
                study,
                last_attempt_ms: 0,
                pending: None,
                change_seq: 0,
                running: false,
                last_error: None,
                last_note: None,
            }),
            wake: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Signal> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 本地写入了新数据：下一拍同步时带上。周期已经是 10 秒，不需要防抖。
    ///
    /// 代数只在这里前进：同步跑完时它没变，才说明网络那几秒没人写过东西。
    pub fn touch(&self) {
        let mut sig = self.lock();
        sig.change_seq = sig.change_seq.saturating_add(1);
        if !matches!(sig.pending, Some(Pending::Manual)) {
            sig.pending = Some(Pending::Touched);
        }
        self.wake.notify_all();
    }

    /// 启动或窗口重新获得焦点：提前唤醒一次，不必等周期到点。
    pub fn soon(&self) {
        let mut sig = self.lock();
        if !matches!(sig.pending, Some(Pending::Manual)) {
            sig.pending = Some(Pending::Soon);
        }
        self.wake.notify_all();
    }

    /// 手动「立即同步」。不配置就什么都不跑，由 worker 给出说明。
    pub fn request_manual(&self) {
        let mut sig = self.lock();
        sig.pending = Some(Pending::Manual);
        sig.last_note = None;
        self.wake.notify_all();
    }

    fn change_seq(&self) -> u64 {
        self.lock().change_seq
    }

    fn set_running(&self, running: bool) {
        self.lock().running = running;
    }

    fn resume(&self) {
        // 手动同步或改完设置：暂停位与退避一起清，不然改对了还要空等 15 分钟（§4.7）。
        // 上一轮的报错也一起收起——人已经动手处理了；这一轮要是还不行，会重新写一条。
        let mut sig = self.lock();
        sig.state.resume();
        sig.study.paused = false;
        sig.last_error = None;
        sig.last_note = None;
        let study = sig.study.clone();
        drop(sig);
        persist_study_state(&self.root, &study);
    }

    /// 换账号或换地址时把基线清掉：旧的 ETag 与旧的「上次合并快照」属于另一个远端，
    /// 拿它当共同祖先就会把新远端里本来就有的东西误判成删除。清掉之后第一次同步按
    /// 「没有基线」做保守并集，宁可多留，不误删。
    fn reset_baseline(&self) {
        let mut sig = self.lock();
        sig.state = SyncState::default();
        sig.study = StudySyncState::default();
        sig.last_error = None;
        sig.last_note = None;
        let (data, study) = (sig.state.clone(), sig.study.clone());
        drop(sig);
        persist_state(&self.root, &data);
        persist_study_state(&self.root, &study);
    }

    /// 恢复本机数据之后调用：旧 ETag 与旧基线描述的是被替换掉的那份数据，留到下一轮
    /// 会把恢复进来的条目当成「远端已删」的并发修改（§4.4）。其余状态（暂停位、失败计数、
    /// 上次成功时间）保持不变——恢复数据不代表密码或网络已经修好。
    pub fn forget_baseline_after_restore(&self) {
        let mut sig = self.lock();
        sig.state.etag = None;
        sig.state.base = None;
        let snapshot = sig.state.clone();
        drop(sig);
        persist_state(&self.root, &snapshot);
    }

    /// 同步成功：基线、ETag、最后成功时间全换成这一份，失败计数清零。
    fn record_success(&self, outcome: &Outcome, seq: u64, now_ms: i64) {
        let mut sig = self.lock();
        sig.state = outcome.state.clone();
        sig.last_attempt_ms = now_ms;
        sig.last_error = None;
        sig.last_note = None;
        if sig.change_seq == seq {
            sig.pending = None;
        }
        let snapshot = sig.state.clone();
        drop(sig);
        persist_state(&self.root, &snapshot);
    }

    /// 同步失败：只动失败计数与暂停位，`etag` 与基线保持上次成功的值（§4.4）。
    fn record_failure(&self, error: &SyncError, seq: u64, now_ms: i64) {
        let mut sig = self.lock();
        sig.state.record_failure(error);
        sig.last_attempt_ms = now_ms;
        sig.last_error = Some(error.user_message());
        sig.last_note = None;
        if sig.change_seq == seq {
            sig.pending = None;
        }
        let snapshot = sig.state.clone();
        drop(sig);
        persist_state(&self.root, &snapshot);
    }

    /// 条件 GET 回了 304：远端没变，本地也没变。这也是一次成功的连通性检查。
    fn record_unchanged(&self, seq: u64, now_ms: i64) {
        let mut sig = self.lock();
        sig.last_attempt_ms = now_ms;
        sig.last_error = None;
        sig.last_note = None;
        sig.state.consecutive_failures = 0;
        sig.state.auto_paused = false;
        if sig.change_seq == seq {
            sig.pending = None;
        }
        let snapshot = sig.state.clone();
        drop(sig);
        persist_state(&self.root, &snapshot);
    }

    fn record_study(&self, state: StudySyncState) {
        let mut sig = self.lock();
        sig.study = state;
        let snapshot = sig.study.clone();
        drop(sig);
        persist_study_state(&self.root, &snapshot);
    }

    /// 学习记录同步失败：只改它自己那一份状态，不影响习惯/碎碎念的同步。
    fn record_study_failure(&self, error: &SyncError) {
        let mut sig = self.lock();
        sig.study.last_error = Some(study_message(error));
        sig.study.consecutive_failures = sig.study.consecutive_failures.saturating_add(1);
        if error.pauses_auto() {
            sig.study.paused = true;
        }
        let snapshot = sig.study.clone();
        drop(sig);
        persist_study_state(&self.root, &snapshot);
    }

    /// 这一轮学习记录没跑（本机数据只读等）：把原因放进状态区，但不算失败，不动退避。
    fn record_study_note(&self, note: String) {
        let mut sig = self.lock();
        sig.study.last_error = Some(note);
        let snapshot = sig.study.clone();
        drop(sig);
        persist_study_state(&self.root, &snapshot);
    }

    fn note(&self, text: String) {
        let mut sig = self.lock();
        sig.last_note = Some(text);
        // 没真的发请求，不算一次尝试：退避与周期都不动。
        if matches!(sig.pending, Some(Pending::Manual)) {
            sig.pending = None;
        }
    }

    /// 下一次该跑的毫秒时刻。`None` 表示现在不该自动跑。
    fn due_at(sig: &Signal, ready: bool) -> Option<i64> {
        if !ready || sig.state.auto_paused {
            return None;
        }
        let wait = {
            // 两条通道共用一次唤醒：谁失败得久就按谁退避，否则一条一直坏着、另一条
            // 一直 304 成功，就会把坏的那条也拖着每 10 秒敲一次。
            // 已经暂停的那条不会再发请求，不该拖慢另一条。
            let study_failures = if sig.study.paused {
                0
            } else {
                sig.study.consecutive_failures
            };
            let failures = sig.state.consecutive_failures.max(study_failures);
            if failures > 0 {
                backoff_ms(failures) as i64
            } else {
                PERIODIC_MS as i64
            }
        };
        // `last_attempt_ms == 0` 是「这次开机还没跑过」：启动就该同步一次，不等一个周期。
        Some(if sig.last_attempt_ms <= 0 {
            0
        } else {
            sig.last_attempt_ms.saturating_add(wait)
        })
    }
}

/// 后台线程：等一个到点或一次提醒，跑一轮（习惯 + 学习记录），把状态说清楚。
pub fn spawn(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || loop {
        let why = wait_for_due(&handle);
        let syncer = handle.state::<Syncer>();
        let seq = syncer.change_seq();
        syncer.set_running(true);
        probe_log::note(format!("[sync] 开始（{:?}）", why));
        let round = attempt(&handle, why);
        syncer.set_running(false);
        let now = clock::now().instant_ms;

        match round.data {
            Attempt::Synced(outcome) => {
                probe_log::note(format!(
                    "[sync] 完成：{} 轮，上传={}，本地写入={}",
                    outcome.rounds, outcome.uploaded, outcome.local_saved
                ));
                let saved = outcome.local_saved;
                syncer.record_success(&outcome, seq, now);
                if saved {
                    let _ = handle.emit("perch:changed", ());
                }
            }
            Attempt::Unchanged => {
                probe_log::note("[sync] 没有变化（304）");
                syncer.record_unchanged(seq, now);
            }
            Attempt::Failed(error) => {
                probe_log::note(format!("[sync] 失败：{}", error.user_message()));
                syncer.record_failure(&error, seq, now);
            }
            Attempt::Skipped(note) => {
                probe_log::note(format!("[sync] 没跑：{note}"));
                syncer.note(note);
            }
        }

        match round.study {
            StudyAttempt::Synced(changed) => {
                if changed {
                    let _ = handle.emit("perch:study", ());
                }
            }
            StudyAttempt::Paused => {}
            StudyAttempt::Skipped(note) => syncer.record_study_note(note),
            StudyAttempt::Failed(error) => {
                probe_log::note(format!("[study-sync] 失败：{}", study_message(&error)));
            }
        }
        let _ = handle.emit("perch:sync", view(&handle));
    });
}

fn wait_for_due(app: &AppHandle) -> Why {
    loop {
        let prefs = read_prefs(app);
        let syncer = app.state::<Syncer>();
        let ready = prefs.ready(&syncer.root);
        let mut sig = syncer.lock();
        let now = clock::now().instant_ms;

        if matches!(sig.pending, Some(Pending::Manual)) {
            sig.pending = None;
            return Why::Manual;
        }
        match Syncer::due_at(&sig, ready) {
            Some(due) if now >= due => {
                let why = match sig.pending.take() {
                    Some(Pending::Touched) => Why::Touched,
                    _ => Why::Soon,
                };
                return why;
            }
            Some(due) => {
                let wait = Duration::from_millis((due - now).clamp(1, 3_600_000) as u64);
                sig = syncer
                    .wake
                    .wait_timeout(sig, wait)
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0;
            }
            // 没开、没配好、或暂停中：一直等到有人改设置或点手动。
            // 排队的那次自动触发已经没有意义（界面上的「排队中」也不该一直亮着）。
            None => {
                sig.pending = None;
                sig = syncer
                    .wake
                    .wait(sig)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
    }
}

/// worker 为什么跑这一轮。只影响日志与「手动时清退避」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    Soon,
    Touched,
    Manual,
}

enum Attempt {
    /// 结果带着合并后的整份快照（要拿去当新基线），比另外两种大一个数量级。
    Synced(Box<Outcome>),
    /// 条件 GET 回 304：远端与本机都没有新东西。
    Unchanged,
    Failed(SyncError),
    Skipped(String),
}

enum StudyAttempt {
    /// 这一轮有没有把远端内容合进本地（界面要刷新）。
    Synced(bool),
    Paused,
    Skipped(String),
    Failed(SyncError),
}

/// 一轮同步的两部分。学习记录失败不连累习惯与碎碎念。
struct Round {
    data: Attempt,
    study: StudyAttempt,
}

fn attempt(app: &AppHandle, why: Why) -> Round {
    let prefs = read_prefs(app);
    let syncer = app.state::<Syncer>();
    let password = match credential::load(&syncer.root) {
        Ok(Some(password)) if !password.is_empty() => password,
        Ok(_) => {
            let note = "还没填应用专用密码。打开同步设置填一下。".to_string();
            return Round {
                data: Attempt::Skipped(note.clone()),
                study: StudyAttempt::Skipped(note),
            };
        }
        Err(err) => {
            let note = format!("{err}。请回同步设置重新填一次。");
            return Round {
                data: Attempt::Skipped(note.clone()),
                study: StudyAttempt::Skipped(note),
            };
        }
    };
    if prefs.account.is_empty() {
        let note = "还没填坚果云账号。打开同步设置填一下。".to_string();
        return Round {
            data: Attempt::Skipped(note.clone()),
            study: StudyAttempt::Skipped(note),
        };
    }
    if why == Why::Manual {
        syncer.resume();
    }

    let (endpoint, allow_plain_http) = match stub_endpoint() {
        Some(stub) => (stub, true),
        None => (prefs.endpoint.clone(), false),
    };
    let transport = match Webdav::new(&endpoint, &prefs.account, &password, allow_plain_http) {
        Ok(transport) => transport,
        Err(_) => {
            return Round {
                data: Attempt::Failed(SyncError::Endpoint),
                study: StudyAttempt::Failed(SyncError::Endpoint),
            };
        }
    };

    let data = attempt_data(app, &transport, &endpoint, allow_plain_http);
    let study = attempt_study(app, &transport, why);
    Round { data, study }
}

fn attempt_data(
    app: &AppHandle,
    transport: &Webdav,
    endpoint: &str,
    allow_plain_http: bool,
) -> Attempt {
    let syncer = app.state::<Syncer>();

    // 本地快照与基线必须成对：基线就是「这份本地快照上次同步到哪」。
    let (base, etag, failures) = {
        let sig = syncer.lock();
        (
            sig.state.base.clone(),
            sig.state.etag.clone(),
            sig.state.consecutive_failures,
        )
    };
    let local = match app
        .state::<SharedState>()
        .with(|perch| Ok(perch.data().clone()))
    {
        Ok(local) => local,
        Err(err) => return Attempt::Skipped(err),
    };

    // 本地没有新东西时先发一个条件 GET：304 就一个字节正文都不下载。
    // 远端有变化才回到完整的一轮（会再 GET 一次，但那种时候本来就该取正文）。
    if failures == 0 && etag.is_some() {
        let local_fp = perch_core::merge::fingerprint(&local);
        let base_fp = base.as_ref().map(perch_core::merge::fingerprint);
        if base_fp.as_ref() == Some(&local_fp) {
            match transport.fetch_conditional(SNAPSHOT_PATH, etag.as_deref()) {
                Ok(Conditional::NotModified) => return Attempt::Unchanged,
                Ok(Conditional::Missing) => {}
                Ok(Conditional::Found { .. }) => {}
                Err(error) => return Attempt::Failed(error.into()),
            }
        }
    }

    let now = clock::now();
    let save_base = base.clone();
    let handle = app.clone();
    let mut env = Env {
        now_ms: now.instant_ms,
        offset_secs: now.offset_secs,
        allow_plain_http,
        save_local: Box::new(move |merged| {
            match handle
                .state::<SharedState>()
                .with(|perch| perch.apply_merged(merged, save_base.as_ref()))
            {
                Ok(()) => true,
                Err(err) => {
                    probe_log::note(format!("[sync] 合并结果没写进本地：{err}"));
                    false
                }
            }
        }),
        sleep: Box::new(|ms| std::thread::sleep(Duration::from_millis(ms))),
        random: Box::new(random_unit),
    };
    match run(endpoint, &local, base.as_ref(), transport, &mut env) {
        Ok(outcome) => Attempt::Synced(Box::new(outcome)),
        Err(error) => Attempt::Failed(error),
    }
}

/// 学习记录单独走一遍条件读 + 合并 + 条件写（§15.2）。返回本地是否被远端更新。
fn attempt_study(app: &AppHandle, transport: &Webdav, why: Why) -> StudyAttempt {
    let syncer = app.state::<Syncer>();
    let mut state = syncer.lock().study.clone();
    if state.paused && why != Why::Manual {
        return StudyAttempt::Paused;
    }
    let study = app.state::<StudyState>();
    if let Some(reason) = study.read_only_reason() {
        return StudyAttempt::Skipped(reason);
    }
    if why == Why::Manual {
        state.paused = false;
    }

    let now = clock::now();
    match sync_study(&study, transport, &mut state, &now) {
        Ok(changed) => {
            syncer.record_study(state);
            StudyAttempt::Synced(changed)
        }
        Err(error) => {
            syncer.record_study_failure(&error);
            StudyAttempt::Failed(error)
        }
    }
}

/// 一次学习记录同步。与习惯快照同一套条件写入；多轮重试用于被另一台设备抢先写。
fn sync_study(
    study: &StudyState,
    transport: &Webdav,
    state: &mut StudySyncState,
    now: &perch_core::Now,
) -> Result<bool, SyncError> {
    let mut changed = false;
    let mut rounds = 0u32;
    loop {
        rounds += 1;
        if rounds > 1 {
            std::thread::sleep(Duration::from_millis(jitter_ms(random_unit())));
        }

        let local = study.snapshot();
        let local_fp = study_fingerprint(&local);
        let conditional = transport
            .fetch_conditional(STUDY_PATH, state.etag.as_deref())
            .map_err(SyncError::from)?;

        match conditional {
            Conditional::NotModified => {
                // 远端没变。本地也没变就结束；本地有新东西就直接传，不必重取正文。
                if state.fingerprint.as_deref() == Some(local_fp.as_str()) {
                    let etag = state.etag.clone();
                    return finish(state, now, etag, local_fp, changed);
                }
                let cond = state
                    .etag
                    .clone()
                    .map_or(Condition::Any, Condition::IfMatch);
                match upload_study(transport, &local, &cond, now) {
                    Ok(etag) => return finish(state, now, etag, local_fp, changed),
                    Err(NetError::Conflict) | Err(NetError::NotFound) => {
                        if rounds > MAX_RETRIES {
                            return Err(SyncError::Contended);
                        }
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Conditional::Missing => {
                if !study_has_content(&local) {
                    // 两台设备都还没记过任何学习内容：不在云上留空文件。
                    return finish(state, now, None, local_fp, changed);
                }
                ensure_perch_collection(transport)?;
                match upload_study(transport, &local, &Condition::Absent, now) {
                    Ok(etag) => return finish(state, now, etag, local_fp, changed),
                    Err(NetError::Conflict) | Err(NetError::NotFound) => {
                        if rounds > MAX_RETRIES {
                            return Err(SyncError::Contended);
                        }
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Conditional::Found { body, etag } => {
                let remote: StudyData =
                    serde_json::from_str(&body).map_err(|_| SyncError::RemoteUnreadable)?;
                if study_too_new(&remote) {
                    return Err(SyncError::RemoteTooNew {
                        found: remote.schema_version as u64,
                    });
                }
                let merged = merge_study(&local, &remote);
                let merged_fp = study_fingerprint(&merged);

                // 先落本地，再上传：传一半断了，本地仍是完整的一份（§4.4 末条）。
                if study
                    .apply_merged(&remote)
                    .map_err(|_| SyncError::LocalWrite)?
                {
                    changed = true;
                }

                if merged_fp == study_fingerprint(&remote) {
                    return finish(state, now, etag, merged_fp, changed);
                }
                let cond = etag.map_or(Condition::Any, Condition::IfMatch);
                match upload_study(transport, &merged, &cond, now) {
                    Ok(new_etag) => return finish(state, now, new_etag, merged_fp, changed),
                    Err(NetError::Conflict) | Err(NetError::NotFound) => {
                        if rounds > MAX_RETRIES {
                            return Err(SyncError::Contended);
                        }
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }
}

fn upload_study(
    transport: &Webdav,
    data: &StudyData,
    cond: &Condition,
    now: &perch_core::Now,
) -> Result<Option<String>, NetError> {
    let body = StudyData {
        generated_at: Some(format_instant(now.instant_ms, now.offset_secs)),
        ..data.clone()
    };
    let json = serde_json::to_string(&body).map_err(|_| NetError::Unreachable)?;
    transport.store(STUDY_PATH, &json, cond)
}

fn ensure_perch_collection(transport: &Webdav) -> Result<(), SyncError> {
    match transport.make_collection("Perch") {
        Ok(()) | Err(NetError::AlreadyExists) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn finish(
    state: &mut StudySyncState,
    now: &perch_core::Now,
    etag: Option<String>,
    fingerprint: String,
    changed: bool,
) -> Result<bool, SyncError> {
    state.etag = etag;
    state.fingerprint = Some(fingerprint);
    state.last_synced_at = Some(format_instant(now.instant_ms, now.offset_secs));
    state.last_error = None;
    state.paused = false;
    state.consecutive_failures = 0;
    Ok(changed)
}

/// 一个业务会话、规则或复核都没有。默认目标不算内容。
fn study_has_content(data: &StudyData) -> bool {
    !data.sessions.is_empty() || !data.rules.is_empty() || !data.day_reviews.is_empty()
}

/// 学习记录的错误文案：与习惯快照共用大多数类别，但那几个提到 `perch.json` 的要换成学习记录。
fn study_message(error: &SyncError) -> String {
    match error {
        SyncError::RemoteUnreadable => {
            "坚果云上的学习记录读不出来，已暂停上传以免覆盖。请在坚果云里确认 study.json 是否完整。"
                .to_string()
        }
        SyncError::RemoteTooNew { found } => format!(
            "坚果云上的学习记录由更新版本的栖迟写入（版本 {found}），这次只读不写。请先升级本机的栖迟。"
        ),
        SyncError::Contended => {
            "另一台设备刚刚改过学习记录，这次没合上去。本地已经存好，稍后再同步一次就好。"
                .to_string()
        }
        SyncError::LocalWrite => {
            "学习记录写不进本机（磁盘空间或权限问题），已取消上传。请腾出空间后重试。".to_string()
        }
        other => other.user_message(),
    }
}

/// 重试前的抖动只要 0.5–2 秒的区分度，不值得为它引一个随机数库：
/// 取当前纳秒的低位足够，而且失败重试本来就不需要不可预测。
fn random_unit() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    f64::from(nanos % 1_000) / 1_000.0
}

/// 调试构建里可以指到本地 WebDAV 桩（§4.2 的例外，只在回环地址上）。
fn stub_endpoint() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(STUB_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[derive(Clone, Default)]
struct Snapshot {
    enabled: bool,
    account: String,
    endpoint: String,
}

impl Snapshot {
    fn ready(&self, root: &Path) -> bool {
        self.enabled
            && !self.account.is_empty()
            && !self.endpoint.is_empty()
            && credential::path_of(root).is_file()
    }
}

fn read_prefs(app: &AppHandle) -> Snapshot {
    app.state::<SharedPrefs>()
        .with(|prefs| {
            let settings = prefs.settings();
            Ok(Snapshot {
                enabled: settings.sync_enabled,
                account: settings.sync_account.trim().to_string(),
                endpoint: settings.sync_endpoint.trim().to_string(),
            })
        })
        .unwrap_or_default()
}

/// 界面要的那一份状态。
pub fn view(app: &AppHandle) -> SyncView {
    let prefs = read_prefs(app);
    let syncer = app.state::<Syncer>();
    let has_password = credential::path_of(&syncer.root).is_file();
    let sig = syncer.lock();
    SyncView {
        enabled: prefs.enabled,
        configured: !prefs.account.is_empty() && !prefs.endpoint.is_empty() && has_password,
        has_password,
        running: sig.running,
        queued: sig.pending.is_some(),
        auto_paused: sig.state.auto_paused,
        consecutive_failures: sig.state.consecutive_failures,
        last_synced_at: sig.state.last_synced_at.clone(),
        last_error: sig.last_error.clone(),
        last_note: sig.last_note.clone(),
        study_last_synced_at: sig.study.last_synced_at.clone(),
        study_error: sig.study.last_error.clone(),
        study_paused: sig.study.paused,
    }
}

fn read_state(root: &Path) -> SyncState {
    match fs::read_to_string(root.join(STATE_FILE)) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
            probe_log::note(format!("[sync] 同步状态读不出来，按没有基线继续：{err}"));
            SyncState::default()
        }),
        Err(_) => SyncState::default(),
    }
}

fn read_study_state(root: &Path) -> StudySyncState {
    match fs::read_to_string(root.join(STUDY_STATE_FILE)) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
            probe_log::note(format!("[study-sync] 状态读不出来，按没有基线继续：{err}"));
            StudySyncState::default()
        }),
        Err(_) => StudySyncState::default(),
    }
}

/// 状态落盘。写失败只记一笔：下一次同步会重算，最坏是多传一次，
/// 但「因为状态没记住就把这次成功当失败」会让界面说谎。
fn persist_state(root: &Path, state: &SyncState) {
    persist_json(root, STATE_FILE, state, "[sync]");
}

fn persist_study_state(root: &Path, state: &StudySyncState) {
    persist_json(root, STUDY_STATE_FILE, state, "[study-sync]");
}

fn persist_json<T: Serialize>(root: &Path, file: &str, value: &T, tag: &str) {
    let json = match serde_json::to_string(value) {
        Ok(json) => json,
        Err(err) => {
            probe_log::note(format!("{tag} 状态序列化失败：{err}"));
            return;
        }
    };
    let tmp = root.join(format!("{file}.tmp"));
    let result = fs::create_dir_all(root)
        .and_then(|_| fs::write(&tmp, json))
        .and_then(|_| fs::rename(&tmp, root.join(file)));
    match result {
        Ok(()) => crate::db::mirror_at(root, file),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            probe_log::note(format!("{tag} 状态没写进磁盘：{err}"));
        }
    }
}

#[tauri::command]
pub fn sync_status(app: AppHandle) -> SyncView {
    view(&app)
}

/// 托盘「立即同步」与设置页的按钮都走这里：只排一次请求，不在这里等网络。
#[tauri::command]
pub fn sync_now(app: AppHandle) -> SyncView {
    app.state::<Syncer>().request_manual();
    view(&app)
}

#[tauri::command]
pub fn sync_settings(app: AppHandle) -> SyncSettingsView {
    let prefs = read_prefs(&app);
    let has_password = credential::path_of(&app.state::<Syncer>().root).is_file();
    SyncSettingsView {
        enabled: prefs.enabled,
        account: prefs.account,
        endpoint: prefs.endpoint,
        has_password,
    }
}

/// 改同步设置。`password` 传 `None` 表示不动，传空串表示清掉。
#[tauri::command]
pub fn sync_configure(
    app: AppHandle,
    account: Option<String>,
    endpoint: Option<String>,
    enabled: Option<bool>,
    password: Option<String>,
) -> Result<SyncView, String> {
    if let Some(message) = endpoint_error(endpoint.as_deref()) {
        return Err(message);
    }
    let root = app.state::<Syncer>().root.clone();
    if let Some(password) = &password {
        if password.trim().is_empty() {
            credential::forget(&root)?;
        } else {
            credential::save(&root, password)?;
        }
    }
    let before = app
        .state::<SharedPrefs>()
        .with(|prefs| Ok(prefs.settings().clone()))
        .unwrap_or_default();
    app.state::<SharedPrefs>().with(|prefs| {
        prefs.update(|settings| {
            if let Some(account) = &account {
                settings.sync_account = account.trim().to_string();
            }
            if let Some(endpoint) = &endpoint {
                let trimmed = endpoint.trim();
                settings.sync_endpoint = if trimmed.is_empty() {
                    DEFAULT_SYNC_ENDPOINT.to_string()
                } else {
                    trimmed.to_string()
                };
            }
            if let Some(enabled) = enabled {
                settings.sync_enabled = enabled;
            }
        })
    })?;

    let syncer = app.state::<Syncer>();
    let after = app
        .state::<SharedPrefs>()
        .with(|prefs| Ok(prefs.settings().clone()))
        .unwrap_or_default();
    if before.sync_account != after.sync_account || before.sync_endpoint != after.sync_endpoint {
        syncer.reset_baseline();
    }
    // 用户刚改过设置：暂停位与退避都清掉，然后马上试一次——改对了不该等 15 分钟。
    syncer.resume();
    syncer.soon();
    Ok(view(&app))
}

/// 地址规矩在落盘前就说清楚，不等第一次同步才报（§4.2）。
/// 本地桩开关只在调试构建里认，正式构建无论填什么都要求 `https://`。
fn endpoint_error(endpoint: Option<&str>) -> Option<String> {
    let trimmed = endpoint?.trim();
    let target = if trimmed.is_empty() {
        DEFAULT_SYNC_ENDPOINT
    } else {
        trimmed
    };
    let allow_plain = stub_endpoint().is_some();
    if perch_core::sync::webdav::endpoint_allowed(target, allow_plain) {
        None
    } else {
        Some("地址要以 https:// 开头，也不要把账号密码写进地址里。".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use perch_core::model::Data;

    fn signal() -> Signal {
        Signal {
            state: SyncState::default(),
            study: StudySyncState::default(),
            last_attempt_ms: 0,
            pending: None,
            change_seq: 0,
            running: false,
            last_error: None,
            last_note: None,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("perch-sync-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// §4.2 的地址规矩在保存时就拦住，不等第一次同步才报；留空等于用默认的坚果云地址。
    #[test]
    fn the_endpoint_must_be_https_and_carry_no_credentials() {
        assert!(endpoint_error(None).is_none(), "没传地址就不改");
        assert!(endpoint_error(Some("")).is_none(), "留空回到默认地址");
        assert!(endpoint_error(Some("https://dav.jianguoyun.com/dav/")).is_none());
        assert!(endpoint_error(Some("http://dav.jianguoyun.com/dav/")).is_some());
        assert!(endpoint_error(Some("https://user:pass@dav.jianguoyun.com/dav/")).is_some());
        assert!(endpoint_error(Some("dav.jianguoyun.com/dav/")).is_some());
    }

    /// 没开、没配好、暂停中，一律不该自动跑。
    #[test]
    fn auto_sync_never_runs_unless_enabled_configured_and_not_paused() {
        let mut sig = signal();
        assert!(Syncer::due_at(&sig, false).is_none(), "没配好不跑");
        assert!(Syncer::due_at(&sig, true).is_some(), "开着就该排");

        sig.state.auto_paused = true;
        assert!(Syncer::due_at(&sig, true).is_none(), "暂停中不跑");
    }

    /// 启动时没有待跑的触发，也该马上跑一次；之后按周期排。
    #[test]
    fn a_fresh_start_syncs_at_once_then_waits_the_periodic_interval() {
        let mut sig = signal();
        assert_eq!(Syncer::due_at(&sig, true), Some(0), "从没跑过，立刻到期");

        sig.last_attempt_ms = 1_000_000;
        assert_eq!(
            Syncer::due_at(&sig, true),
            Some(1_000_000 + PERIODIC_MS as i64)
        );
    }

    /// 本地写了新东西：下一拍（10 秒内）就带上，不再等两分钟防抖。
    #[test]
    fn a_local_edit_is_picked_up_by_the_next_poll() {
        let mut sig = signal();
        sig.last_attempt_ms = 10_000;
        sig.pending = Some(Pending::Touched);
        assert_eq!(
            Syncer::due_at(&sig, true),
            Some(10_000 + PERIODIC_MS as i64),
            "触发只负责唤醒，排期仍按 10 秒周期"
        );

        sig.last_attempt_ms = 11_000;
        assert_eq!(
            Syncer::due_at(&sig, true),
            Some(11_000 + PERIODIC_MS as i64)
        );
    }

    /// 启动/聚焦触发不会把下一轮推迟：周期本身就是 10 秒。
    #[test]
    fn a_focus_trigger_never_delays_the_next_poll() {
        let mut sig = signal();
        sig.last_attempt_ms = 1_000;
        sig.pending = Some(Pending::Soon);
        assert_eq!(Syncer::due_at(&sig, true), Some(1_000 + PERIODIC_MS as i64));
    }

    /// 失败之后按退避排，而且周期不能把退避盖掉。
    #[test]
    fn a_failed_sync_waits_for_the_backoff_instead_of_the_period() {
        let mut sig = signal();
        sig.last_attempt_ms = 5_000;
        sig.state.consecutive_failures = 1;
        assert_eq!(Syncer::due_at(&sig, true), Some(5_000 + 60_000));
        sig.state.consecutive_failures = 2;
        assert_eq!(Syncer::due_at(&sig, true), Some(5_000 + 300_000));
        sig.state.consecutive_failures = 5;
        assert_eq!(Syncer::due_at(&sig, true), Some(5_000 + 900_000));
    }

    /// 学习记录失败也要让整轮退避：否则数据通道一直 304 成功，会把坏掉的学习通道
    /// 拖着每 10 秒敲一次（§4.3）。
    #[test]
    fn a_study_failure_also_backs_off_the_shared_round() {
        let mut sig = signal();
        sig.last_attempt_ms = 5_000;
        sig.study.consecutive_failures = 2;
        assert_eq!(Syncer::due_at(&sig, true), Some(5_000 + 300_000));

        // 数据通道失败得更久时按数据通道退避。
        sig.state.consecutive_failures = 1;
        assert_eq!(Syncer::due_at(&sig, true), Some(5_000 + 300_000));
        sig.state.consecutive_failures = 6;
        assert_eq!(Syncer::due_at(&sig, true), Some(5_000 + 900_000));

        // 暂停的学习通道不再发请求，不应拖慢数据通道。
        sig.state.consecutive_failures = 0;
        sig.study.paused = true;
        assert_eq!(Syncer::due_at(&sig, true), Some(5_000 + PERIODIC_MS as i64));
    }

    /// 手动请求不看节流：点了就跑。
    #[test]
    fn a_manual_request_is_not_delayed_by_the_gap() {
        let mut sig = signal();
        sig.last_attempt_ms = 999_999;
        sig.pending = Some(Pending::Manual);
        // `due_at` 只管自动那一路；手动由 worker 在 `wait_for_due` 里直接放行，
        // 这里确认它不会被当成「还需要等」的状态卡住。
        assert_eq!(
            Syncer::due_at(&sig, true),
            Some(999_999 + PERIODIC_MS as i64)
        );
    }

    #[test]
    fn failure_keeps_the_baseline_and_success_replaces_it() {
        let mut sig = signal();
        let base = Data::empty("pc");
        sig.state.base = Some(base.clone());
        sig.state.etag = Some("\"V1\"".to_string());
        sig.state.record_failure(&SyncError::Offline);
        assert_eq!(sig.state.base, Some(base), "失败不能动基线");
        assert_eq!(sig.state.etag.as_deref(), Some("\"V1\""));
        assert_eq!(sig.state.consecutive_failures, 1);
        assert!(!sig.state.auto_paused, "断网只退避，不暂停");

        sig.state.record_failure(&SyncError::Credentials);
        assert!(sig.state.auto_paused, "密码错了要停自动同步");
        sig.state.resume();
        assert!(!sig.state.auto_paused);
        assert_eq!(sig.state.consecutive_failures, 0);
    }

    /// 状态落盘再读回来一个字都不差；文件坏了就当没有基线，而不是打不开应用。
    #[test]
    fn the_sync_state_survives_a_disk_round_trip() {
        let dir = temp_dir("state");
        let state = SyncState {
            etag: Some("\"V7\"".to_string()),
            base: Some(Data::empty("pc")),
            last_synced_at: Some("2026-10-28T12:00:00.000+08:00".to_string()),
            ..SyncState::default()
        };
        persist_state(&dir, &state);
        assert_eq!(read_state(&dir), state);

        fs::write(dir.join(STATE_FILE), "{ 坏了").unwrap();
        assert_eq!(read_state(&dir), SyncState::default());
        let _ = fs::remove_dir_all(dir);
    }

    /// 恢复数据只该丢掉「对不上号」的 ETag 与基线，不该顺手把密码错误的暂停位也清了。
    #[test]
    fn restoring_the_local_data_forgets_only_the_etag_and_baseline() {
        let dir = temp_dir("restore-baseline");
        let syncer = Syncer::load(dir.clone());
        let state = {
            let mut sig = syncer.lock();
            sig.state.etag = Some("\"V1\"".to_string());
            sig.state.base = Some(Data::empty("pc"));
            sig.state.auto_paused = true;
            sig.state.consecutive_failures = 2;
            sig.state.last_synced_at = Some("2026-10-28T12:00:00.000+08:00".to_string());
            sig.state.clone()
        };
        persist_state(&dir, &state);

        syncer.forget_baseline_after_restore();

        let after = read_state(&dir);
        assert!(after.etag.is_none(), "旧 ETag 对不上恢复后的数据");
        assert!(after.base.is_none(), "旧基线不能当恢复后数据的共同祖先");
        assert!(after.auto_paused, "恢复数据不代表密码已经修好");
        assert_eq!(after.consecutive_failures, 2);
        assert_eq!(
            after.last_synced_at.as_deref(),
            Some("2026-10-28T12:00:00.000+08:00")
        );
        let _ = fs::remove_dir_all(dir);
    }

    /// 「配好了」= 开关开着 + 账号 + 地址 + 本机真的有一份口令。
    #[test]
    fn ready_needs_a_switch_an_account_an_endpoint_and_a_password() {
        let dir = temp_dir("ready");
        let mut snapshot = Snapshot {
            enabled: true,
            account: "someone@example.com".to_string(),
            endpoint: DEFAULT_SYNC_ENDPOINT.to_string(),
        };
        assert!(!snapshot.ready(&dir), "没有口令就不算配好");
        credential::save(&dir, "app-password").unwrap();
        assert!(snapshot.ready(&dir));

        snapshot.enabled = false;
        assert!(!snapshot.ready(&dir));
        snapshot.enabled = true;
        snapshot.account.clear();
        assert!(!snapshot.ready(&dir));
        let _ = fs::remove_dir_all(dir);
    }

    /// 抖动只用来错开两台设备的重试，0–1 的抽头必须落在 0.5–2 秒之间。
    #[test]
    fn the_jitter_draw_stays_in_range() {
        for _ in 0..20 {
            let value = random_unit();
            assert!((0.0..1.0).contains(&value));
        }
    }

    /// `note` 只给手动没跑起来的情况用：不能把退避当失败记，也不能留着排队状态。
    #[test]
    fn a_skipped_manual_request_only_leaves_a_note() {
        let dir = temp_dir("note");
        let syncer = Syncer::load(dir.join("state"));
        syncer.request_manual();
        syncer.note("还没填账号".to_string());
        let sig = syncer.lock();
        assert_eq!(sig.last_note.as_deref(), Some("还没填账号"));
        assert_eq!(sig.state.consecutive_failures, 0);
        assert!(sig.pending.is_none(), "跳过之后不该还排着队");
        drop(sig);
        let _ = fs::remove_dir_all(dir);
    }

    /// 同步跑的那几秒里又改了一笔：跑完不能把这次改动当成已同步。
    #[test]
    fn a_change_during_the_run_keeps_the_sync_queued() {
        let dir = temp_dir("seq");
        let syncer = Syncer::load(dir.join("state"));
        let seq = syncer.change_seq();
        // 模拟网络期间界面又写了一条。
        syncer.touch();
        assert_ne!(seq, syncer.change_seq(), "改动代数必须前进");
        assert!(syncer.lock().pending.is_some(), "改动还在排队");
        let _ = fs::remove_dir_all(dir);
    }

    /// 304 也是一次成功的连通性检查：失败计数与暂停位都要清掉。
    #[test]
    fn a_304_clears_the_backoff_and_the_queue() {
        let dir = temp_dir("unchanged");
        let syncer = Syncer::load(dir.join("state"));
        {
            let mut sig = syncer.lock();
            sig.state.consecutive_failures = 2;
            sig.state.auto_paused = true;
            sig.pending = Some(Pending::Soon);
        }
        syncer.record_unchanged(0, clock::now().instant_ms);
        let sig = syncer.lock();
        assert_eq!(sig.state.consecutive_failures, 0);
        assert!(!sig.state.auto_paused);
        assert!(sig.pending.is_none());
        assert!(sig.last_error.is_none());
        drop(sig);
        let _ = fs::remove_dir_all(dir);
    }

    /// 学习记录的基线单独落盘；读坏了按「没有基线」继续，不打不开应用。
    #[test]
    fn the_study_sync_state_survives_a_disk_round_trip() {
        let dir = temp_dir("study-state");
        let state = StudySyncState {
            etag: Some("\"V9\"".to_string()),
            fingerprint: Some("fp".to_string()),
            last_synced_at: Some("2026-12-06T12:00:00.000+08:00".to_string()),
            last_error: None,
            paused: false,
            consecutive_failures: 0,
        };
        persist_study_state(&dir, &state);
        assert_eq!(read_study_state(&dir), state);

        fs::write(dir.join(STUDY_STATE_FILE), "{ 坏了").unwrap();
        assert_eq!(read_study_state(&dir), StudySyncState::default());
        let _ = fs::remove_dir_all(dir);
    }

    /// 远端读不懂时只暂停学习记录这一路，文案要指 study.json 而不是 perch.json。
    #[test]
    fn an_unreadable_study_remote_pauses_only_the_study_path() {
        let dir = temp_dir("study-paused");
        let syncer = Syncer::load(dir.join("state"));
        syncer.record_study_failure(&SyncError::RemoteUnreadable);
        let sig = syncer.lock();
        assert!(sig.study.paused, "读不懂就停，不反复敲门");
        assert!(!sig.state.auto_paused, "习惯与碎碎念不该被连累");
        let message = sig.study.last_error.clone().unwrap();
        assert!(
            message.contains("study.json"),
            "文案要说清是哪一份：{message}"
        );
        assert!(!message.contains("perch.json"), "别把错误指向另一份文件");
        drop(sig);
        let _ = fs::remove_dir_all(dir);
    }

    /// 空学习记录不往云上建文件；有一条会话或规则才算内容。
    #[test]
    fn an_empty_study_snapshot_has_no_content_to_publish() {
        let mut data = StudyData::empty("pc");
        assert!(!study_has_content(&data));
        data.rules.push(perch_core::study::Rule::new(
            perch_core::study::MatchKind::Process,
            "momo",
            perch_core::study::Category::Cards,
            "墨墨",
            "2026-12-06T08:00:00+08:00",
            "pc",
        ));
        assert!(study_has_content(&data));
    }
}

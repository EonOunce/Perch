package com.perch.app.data

import android.content.Context
import com.perch.app.sync.Credentials
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.io.File
import java.time.Instant

data class SyncUi(
    val running: Boolean = false,
    val configured: Boolean = false,
    val lastAt: String? = null,
    val error: String? = null,
    val note: String? = null,
)

/** 某一份远端文件的同步基线：上次看到的 ETag、上次对齐的内容摘要、是否因远端问题暂停。 */
data class RemoteState(
    val etag: String? = null,
    val fingerprint: String? = null,
    val paused: Boolean = false,
)

/** 全进程唯一的数据入口：界面与采集服务都从这里读写，避免两份内存状态打架。 */
object Repo {
    private lateinit var store: JsonStore
    private lateinit var prefs: android.content.SharedPreferences
    private lateinit var appContext: Context

    private val lock = Any()
    private val _perch = MutableStateFlow(PerchData())
    private val _study = MutableStateFlow(StudyData())
    private val _tracker = MutableStateFlow(TrackerState())
    private val _sync = MutableStateFlow(SyncUi())
    private val labels = mutableMapOf<String, String>()

    val perch: StateFlow<PerchData> get() = _perch
    val study: StateFlow<StudyData> get() = _study
    val tracker: StateFlow<TrackerState> get() = _tracker
    val sync: StateFlow<SyncUi> get() = _sync

    lateinit var deviceId: String
        private set

    var dataSchemaTooNew = false
        private set
    var studySchemaTooNew = false
        private set

    fun init(context: Context) {
        if (::store.isInitialized) return
        appContext = context.applicationContext
        val root = File(appContext.filesDir, "perch")
        root.mkdirs()
        store = JsonStore(root)
        prefs = appContext.getSharedPreferences("perch-local", Context.MODE_PRIVATE)
        deviceId = prefs.getString("device_id", null) ?: Ids.device().also {
            prefs.edit().putString("device_id", it).apply()
        }
        val savedPerch = store.read("data.json", PerchData.serializer())
        if (savedPerch != null) {
            dataSchemaTooNew = savedPerch.schemaVersion > 1
            _perch.value = savedPerch.copy(deviceId = deviceId)
        } else {
            _perch.value = PerchData(deviceId = deviceId)
        }
        val savedStudy = store.read("study.json", StudyData.serializer())
        if (savedStudy != null) {
            studySchemaTooNew = savedStudy.schemaVersion > 1
            _study.value = savedStudy.copy(deviceId = deviceId)
        } else {
            _study.value = StudyData(deviceId = deviceId, goal = Goal(minutes = 180, updatedAt = Clock.nowText(), updatedBy = deviceId))
        }
        _tracker.value = store.read("tracker-state.json", TrackerState.serializer()) ?: TrackerState()
        _sync.value = SyncUi(
            configured = false,
            lastAt = prefs.getString("sync_last_at", null),
            error = prefs.getString("sync_last_error", null),
        )
    }

    fun labelFor(packageName: String): String {
        if (packageName == "paper") return "纸质学习"
        labels[packageName]?.let { return it }
        val label = runCatching {
            val info = appContext.packageManager.getApplicationInfo(packageName, 0)
            appContext.packageManager.getApplicationLabel(info).toString()
        }.getOrDefault(packageName)
        labels[packageName] = label
        return label
    }

    fun updatePerch(block: (PerchData) -> PerchData) {
        synchronized(lock) {
            val next = block(_perch.value).copy(deviceId = deviceId, generatedAt = Clock.nowText())
            _perch.value = next
            store.write("data.json", PerchData.serializer(), next)
        }
    }

    fun updateStudy(block: (StudyData) -> StudyData) {
        synchronized(lock) {
            val next = block(_study.value).copy(deviceId = deviceId, generatedAt = Clock.nowText())
            _study.value = next
            store.write("study.json", StudyData.serializer(), next)
        }
    }

    fun updateTracker(block: (TrackerState) -> TrackerState) {
        synchronized(lock) {
            val next = block(_tracker.value)
            _tracker.value = next
            store.write("tracker-state.json", TrackerState.serializer(), next, backup = false)
        }
    }

    fun note(text: String) {
        updatePerch { Records.addNote(it, Clock.localDateNow(), text) }
    }

    fun setMood(score: Int) {
        updatePerch { Records.setMood(it, Clock.localDateNow(), score) }
    }

    fun toggleCheckin(habitId: String, date: String, wanted: String, source: String = "manual") {
        updatePerch { Records.toggleCheckin(it, habitId, date, wanted, deviceId, source = source) }
    }

    fun setGoal(minutes: Int) {
        updateStudy { StudyOps.setGoal(it, minutes, deviceId) }
    }

    fun assignCategory(appKey: String, category: String) {
        val label = labelFor(appKey)
        updateStudy { StudyOps.addRule(it, appKey, category, label, deviceId) }
    }

    /** 关闭一段前台/纸质区间；跨 04:00 拆段，满 8 小时截断，忽略规则不落盘。 */
    fun recordInterval(
        appKey: String,
        startMs: Long,
        endMs: Long,
        source: String,
        paperCategory: String? = null,
    ) {
        if (endMs <= startMs) return
        val capped = minOf(endMs, startMs + MAX_SESSION_MS)
        val hit = if (paperCategory == null) StudyRules.classify(appKey, _study.value.rules) else null
        if (hit?.category == Cat.IGNORE) return
        val now = Instant.ofEpochMilli(System.currentTimeMillis()).atZone(Clock.zone).toOffsetDateTime().toString()
        val sessions = splitAtBoundary(startMs, capped).mapNotNull { segment ->
            val duration = segment.endMs - segment.startMs
            if (duration <= 0) return@mapNotNull null
            val category = paperCategory ?: hit?.category ?: Cat.OTHER
            val flags = buildList {
                if (duration >= LONG_SESSION_MS) add(Flag.LONG)
                if (paperCategory == null && hit == null) add(Flag.UNKNOWN)
            }
            Session(
                id = Ids.new("s"),
                deviceId = deviceId,
                appKey = StudyRules.normalizeAppKey(appKey),
                ruleId = hit?.ruleId,
                category = category,
                localDate = segment.localDate,
                startedAt = iso(segment.startMs),
                endedAt = iso(segment.endMs),
                source = source,
                status = Status.COUNTED,
                countedMinutes = null,
                flags = flags,
                endReason = if (capped < endMs) EndReason.CAP else if (paperCategory != null) EndReason.MANUAL else EndReason.APP_SWITCH,
                createdAt = now,
                updatedAt = now,
            )
        }
        if (sessions.isEmpty()) return
        updateStudy { data -> data.copy(sessions = data.sessions + sessions) }
    }

    fun togglePaper() {
        val now = System.currentTimeMillis()
        val tracker = _tracker.value
        if (tracker.paperStartMs > 0) {
            recordInterval("paper", tracker.paperStartMs, now, Source.TILE, tracker.paperCategory)
            updateTracker { it.copy(paperStartMs = 0) }
        } else {
            updateTracker { it.copy(paperStartMs = now) }
        }
    }

    fun setPaperCategory(category: String) {
        updateTracker { it.copy(paperCategory = category) }
    }

    fun setTracker(tracker: TrackerState) {
        updateTracker { tracker }
    }

    fun applySync(perch: PerchData?, study: StudyData?) {
        synchronized(lock) {
            if (perch != null && !dataSchemaTooNew) {
                val next = perch.copy(deviceId = deviceId)
                _perch.value = next
                store.write("data.json", PerchData.serializer(), next)
            }
            if (study != null && !studySchemaTooNew) {
                val next = study.copy(deviceId = deviceId)
                _study.value = next
                store.write("study.json", StudyData.serializer(), next)
            }
        }
    }

    fun setSync(ui: SyncUi) {
        _sync.value = ui
        prefs.edit()
            .putString("sync_last_at", ui.lastAt)
            .putString("sync_last_error", ui.error)
            .apply()
    }

    fun remoteState(key: String): RemoteState = RemoteState(
        etag = prefs.getString("sync_${key}_etag", null),
        fingerprint = prefs.getString("sync_${key}_fp", null),
        paused = prefs.getBoolean("sync_${key}_paused", false),
    )

    fun setRemoteState(key: String, etag: String?, fingerprint: String?, paused: Boolean) {
        prefs.edit()
            .putString("sync_${key}_etag", etag)
            .putString("sync_${key}_fp", fingerprint)
            .putBoolean("sync_${key}_paused", paused)
            .apply()
    }

    fun syncAccount(): String = prefs.getString("webdav_account", "") ?: ""
    fun setSyncAccount(account: String) {
        prefs.edit().putString("webdav_account", account.trim()).apply()
    }

    fun autoTrack(): Boolean = prefs.getBoolean("auto_track", true)
    fun setAutoTrack(on: Boolean) {
        prefs.edit().putBoolean("auto_track", on).apply()
    }

    fun autoSync(): Boolean = prefs.getBoolean("auto_sync", true)
    fun setAutoSync(on: Boolean) {
        prefs.edit().putBoolean("auto_sync", on).apply()
    }

    fun syncPassword(): String = Credentials.password(appContext)
    fun setSyncPassword(password: String) {
        if (password.isBlank()) Credentials.clear(appContext) else Credentials.save(appContext, password)
    }

    fun hasSyncPassword(): Boolean = Credentials.has(appContext)

    fun lastSyncAt(): String? = prefs.getString("sync_last_at", null)
    fun lastSyncError(): String? = prefs.getString("sync_last_error", null)

    private fun iso(ms: Long): String =
        Instant.ofEpochMilli(ms).atZone(Clock.zone).toOffsetDateTime().toString()
}